use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::cache::Cache;
use crate::client::CachePolicy;
use crate::error::IdxError;
use crate::runtime;

const BUCKET: &str = "ipot-outage";
const KEY: &str = "state";
pub(crate) const COOLDOWN_SECS: u64 = 60;

#[derive(Debug, Serialize, Deserialize)]
struct Outage {
    detail: String,
}

pub(crate) fn through_cooldown<T>(
    cache: &Cache,
    policy: CachePolicy,
    ask_ipot: impl FnOnce() -> Result<T, IdxError>,
) -> Result<T, IdxError> {
    if policy == CachePolicy::Default
        && let Some(err) = recent_outage(cache)
    {
        return Err(err);
    }
    let answer = ask_ipot();
    match &answer {
        Ok(_) => forget(cache),
        Err(err) if err.is_upstream_wide() && policy != CachePolicy::Offline => {
            remember(cache, err);
        }
        Err(_) => {}
    }
    answer
}

fn recent_outage(cache: &Cache) -> Option<IdxError> {
    let hit = cache.fresh::<Outage>(BUCKET, KEY).ok().flatten()?;
    let ago = Utc::now()
        .signed_duration_since(hit.fetched_at)
        .num_seconds()
        .max(0);
    Some(IdxError::ProviderUnavailable(Some(format!(
        "{} ({ago} s ago; idx waits {COOLDOWN_SECS} s before asking IPOT again)",
        hit.data.detail
    ))))
}

fn remember(cache: &Cache, err: &IdxError) {
    let detail = match err {
        IdxError::ProviderUnavailable(Some(detail)) => detail.clone(),
        IdxError::ProviderUnavailable(None) => "IPOT (indopremier.com) is unavailable".to_string(),
        other => format!("IPOT (indopremier.com): {other}"),
    };
    if let Err(write) = cache.put(BUCKET, KEY, &Outage { detail }, COOLDOWN_SECS) {
        runtime::verbose(format!("could not record the IPOT outage: {write}"));
    }
}

fn forget(cache: &Cache) {
    if let Err(remove) = cache.remove(BUCKET, KEY) {
        runtime::verbose(format!("could not clear the IPOT outage: {remove}"));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn cache() -> Cache {
        Cache::at(std::env::temp_dir().join(format!(
            "idx-ipot-outage-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        )))
    }

    fn asking(
        asked: &Cell<u32>,
        answer: Result<u32, IdxError>,
    ) -> impl FnOnce() -> Result<u32, IdxError> + '_ {
        move || {
            asked.set(asked.get() + 1);
            answer
        }
    }

    fn down() -> IdxError {
        IdxError::ProviderUnavailable(Some(
            "IPOT (indopremier.com) answered HTTP 502 on 2 tries; its server is down, try again \
             later"
                .to_string(),
        ))
    }

    #[test]
    fn an_outage_answers_every_call_for_a_minute_without_asking_ipot() {
        let cache = cache();
        let asked = Cell::new(0);
        let ask = |answer| asking(&asked, answer);

        let first = through_cooldown(&cache, CachePolicy::Default, ask(Err(down())));
        assert_eq!(first.unwrap_err().to_string(), down().to_string());
        assert_eq!(asked.get(), 1);

        for _ in 0..3 {
            let err = through_cooldown(&cache, CachePolicy::Default, ask(Ok(7))).unwrap_err();
            let IdxError::ProviderUnavailable(Some(message)) = &err else {
                panic!("expected PROVIDERUNAVAILABLE, got {err:?}");
            };
            assert!(
                message.starts_with("IPOT (indopremier.com) answered HTTP 502 on 2 tries"),
                "{message}"
            );
            assert!(
                message.contains("idx waits 60 s before asking IPOT again"),
                "{message}"
            );
            assert!(
                err.is_upstream_wide(),
                "a cooldown still reads as an outage"
            );
        }
        assert_eq!(asked.get(), 1, "the cooldown answers without a request");

        let offline = through_cooldown(&cache, CachePolicy::Offline, ask(Ok(7)));
        assert_eq!(
            offline.unwrap(),
            7,
            "offline reads cache only and never meets the cooldown"
        );
    }

    #[test]
    fn no_cache_asks_ipot_anyway_and_a_recovery_ends_the_cooldown() {
        let cache = cache();
        let asked = Cell::new(0);
        let ask = |answer| asking(&asked, answer);
        let _ = through_cooldown(&cache, CachePolicy::Default, ask(Err(down())));

        let still_down = through_cooldown(&cache, CachePolicy::Refresh, ask(Err(down())));
        assert_eq!(
            still_down.unwrap_err().to_string(),
            down().to_string(),
            "IPOT's own error, not the cooldown's"
        );
        assert_eq!(asked.get(), 2, "--no-cache probes IPOT live");
        assert!(through_cooldown(&cache, CachePolicy::Default, ask(Ok(7))).is_err());
        assert_eq!(asked.get(), 2);

        assert_eq!(
            through_cooldown(&cache, CachePolicy::Refresh, ask(Ok(7))).unwrap(),
            7
        );
        assert_eq!(
            through_cooldown(&cache, CachePolicy::Default, ask(Ok(8))).unwrap(),
            8,
            "a live answer clears the outage at once"
        );
        assert_eq!(asked.get(), 4);
    }

    #[test]
    fn the_cooldown_ends_after_a_minute() {
        let cache = cache();
        cache
            .put(
                BUCKET,
                KEY,
                &Outage {
                    detail: "down".to_string(),
                },
                0,
            )
            .unwrap();
        let asked = Cell::new(false);
        let answer = through_cooldown(&cache, CachePolicy::Default, || {
            asked.set(true);
            Ok(1)
        });
        assert_eq!(answer.unwrap(), 1);
        assert!(asked.get(), "an expired outage asks IPOT again");
    }

    #[test]
    fn only_an_outage_starts_a_cooldown() {
        let cache = cache();
        for one_request in [
            IdxError::SymbolNotFound("ZZZZ".to_string()),
            IdxError::Http("IPOT (indopremier.com) answered HTTP 404 on 5 tries".to_string()),
            IdxError::ParseError(String::new()),
        ] {
            let _ = through_cooldown(&cache, CachePolicy::Default, || {
                Err::<u32, _>(one_request.clone())
            });
            assert_eq!(
                through_cooldown(&cache, CachePolicy::Default, || Ok(1)).unwrap(),
                1,
                "{one_request:?}"
            );
        }

        let _ = through_cooldown(&cache, CachePolicy::Default, || {
            Err::<u32, _>(IdxError::RateLimited)
        });
        let err = through_cooldown(&cache, CachePolicy::Default, || Ok(1)).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("provider unavailable: IPOT (indopremier.com): provider rate limited"),
            "{err}"
        );
    }
}
