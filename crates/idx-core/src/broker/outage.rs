use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::cache::Cache;
use crate::client::CachePolicy;
use crate::error::IdxError;
use crate::runtime;

const BUCKET: &str = "ipot-outage-v2";
const KEY: &str = "state";
const BACKOFF_SECS: [u64; 4] = [60, 120, 300, 600];
const FORGOTTEN_AFTER_SECS: i64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    WithRetries,
    Once,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Outage {
    detail: String,
    strikes: u32,
    since: DateTime<Utc>,
}

impl Outage {
    fn cooldown_secs(&self) -> u64 {
        let level = usize::try_from(self.strikes.saturating_sub(1)).unwrap_or(usize::MAX);
        BACKOFF_SECS[level.min(BACKOFF_SECS.len() - 1)]
    }

    fn ends(&self) -> DateTime<Utc> {
        self.since + Duration::seconds(i64::try_from(self.cooldown_secs()).unwrap_or(i64::MAX))
    }
}

enum Breaker {
    Closed,
    Open(Outage),
    HalfOpen(Outage),
}

fn breaker(cache: &Cache, now: DateTime<Utc>) -> Breaker {
    let Some(outage) = cache
        .any::<Outage>(BUCKET, KEY)
        .ok()
        .flatten()
        .map(|hit| hit.data)
    else {
        return Breaker::Closed;
    };
    let ends = outage.ends();
    if now < ends {
        Breaker::Open(outage)
    } else if now < ends + Duration::seconds(FORGOTTEN_AFTER_SECS) {
        Breaker::HalfOpen(outage)
    } else {
        Breaker::Closed
    }
}

static PROBES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

struct Probe {
    root: PathBuf,
}

impl Probe {
    fn start(cache: &Cache) -> Option<Self> {
        let mut probes = PROBES.lock().unwrap_or_else(PoisonError::into_inner);
        let root = cache.root().to_path_buf();
        if probes.contains(&root) {
            return None;
        }
        probes.push(root.clone());
        Some(Self { root })
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        PROBES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|root| *root != self.root);
    }
}

pub(crate) fn through_cooldown<T>(
    cache: &Cache,
    policy: CachePolicy,
    ask_ipot: impl FnOnce(Ask) -> Result<T, IdxError>,
) -> Result<T, IdxError> {
    through_cooldown_on(cache, policy, Utc::now, ask_ipot)
}

fn through_cooldown_on<T>(
    cache: &Cache,
    policy: CachePolicy,
    clock: impl Fn() -> DateTime<Utc>,
    ask_ipot: impl FnOnce(Ask) -> Result<T, IdxError>,
) -> Result<T, IdxError> {
    if policy == CachePolicy::Offline {
        return ask_ipot(Ask::WithRetries);
    }
    let now = clock();
    let mut state = breaker(cache, now);
    let mut _probe = None;
    if policy == CachePolicy::Default {
        if let Breaker::HalfOpen(outage) = &state {
            let Some(probe) = Probe::start(cache) else {
                return Err(being_probed(outage, now));
            };
            _probe = Some(probe);
            state = breaker(cache, now);
        }
        if let Breaker::Open(outage) = &state {
            return Err(cooling(outage, now));
        }
    }
    let probing = policy == CachePolicy::Default && matches!(state, Breaker::HalfOpen(_));
    let answer = ask_ipot(if probing { Ask::Once } else { Ask::WithRetries });
    match &answer {
        Ok(_) => forget(cache),
        Err(err) if err.is_upstream_wide() => remember(cache, err, &state, clock()),
        Err(_) => {}
    }
    answer
}

fn cooling(outage: &Outage, now: DateTime<Utc>) -> IdxError {
    let ago = now.signed_duration_since(outage.since).num_seconds().max(0);
    let left = outage
        .ends()
        .signed_duration_since(now)
        .num_seconds()
        .max(1);
    let streak = match outage.strikes {
        0 | 1 => String::new(),
        n => format!(", down {n} times in a row"),
    };
    IdxError::ProviderUnavailable(Some(format!(
        "{} ({ago} s ago{streak}; idx waits {} s before asking IPOT again, {left} s left)",
        outage.detail,
        outage.cooldown_secs()
    )))
}

fn being_probed(outage: &Outage, now: DateTime<Utc>) -> IdxError {
    let ago = now.signed_duration_since(outage.since).num_seconds().max(0);
    IdxError::ProviderUnavailable(Some(format!(
        "{} ({ago} s ago; idx is asking IPOT now whether it is back)",
        outage.detail
    )))
}

fn remember(cache: &Cache, err: &IdxError, before: &Breaker, now: DateTime<Utc>) {
    let strikes = match before {
        Breaker::HalfOpen(outage) => outage.strikes.saturating_add(1),
        Breaker::Open(outage) => outage.strikes,
        Breaker::Closed if matches!(breaker(cache, now), Breaker::Open(_)) => return,
        Breaker::Closed => 1,
    };
    let detail = match err {
        IdxError::ProviderUnavailable(Some(detail)) => detail.clone(),
        IdxError::ProviderUnavailable(None) => "IPOT (indopremier.com) is unavailable".to_string(),
        other => format!("IPOT (indopremier.com): {other}"),
    };
    let outage = Outage {
        detail,
        strikes,
        since: now,
    };
    if let Err(write) = cache.put(BUCKET, KEY, &outage, outage.cooldown_secs()) {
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
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc::channel;

    use super::*;

    fn cache() -> Cache {
        Cache::at(std::env::temp_dir().join(format!(
            "idx-ipot-outage-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        )))
    }

    fn down() -> IdxError {
        IdxError::ProviderUnavailable(Some(
            "IPOT (indopremier.com) answered HTTP 502 on 2 tries; its server is down, try again \
             later"
                .to_string(),
        ))
    }

    struct Ipot {
        cache: Cache,
        clock: Cell<DateTime<Utc>>,
        asked: RefCell<Vec<Ask>>,
    }

    impl Ipot {
        fn new() -> Self {
            Self {
                cache: cache(),
                clock: Cell::new(Utc::now()),
                asked: RefCell::new(Vec::new()),
            }
        }

        fn later(&self, secs: i64) {
            self.clock.set(self.clock.get() + Duration::seconds(secs));
        }

        fn call(
            &self,
            policy: CachePolicy,
            answer: Result<u32, IdxError>,
        ) -> Result<u32, IdxError> {
            through_cooldown_on(
                &self.cache,
                policy,
                || self.clock.get(),
                |ask| {
                    self.asked.borrow_mut().push(ask);
                    answer
                },
            )
        }

        fn asked(&self) -> Vec<Ask> {
            self.asked.take()
        }
    }

    fn cooling_message(err: IdxError) -> String {
        assert!(
            err.is_upstream_wide(),
            "a cooldown still reads as an outage"
        );
        match err {
            IdxError::ProviderUnavailable(Some(message)) => message,
            other => panic!("expected PROVIDERUNAVAILABLE, got {other:?}"),
        }
    }

    #[test]
    fn an_outage_answers_every_call_for_a_minute_without_asking_ipot() {
        let ipot = Ipot::new();
        let first = ipot.call(CachePolicy::Default, Err(down()));
        assert_eq!(first.unwrap_err().to_string(), down().to_string());
        assert_eq!(ipot.asked(), [Ask::WithRetries]);

        for (after, left) in [(0, 60), (20, 40), (39, 1)] {
            ipot.later(after);
            let message = cooling_message(ipot.call(CachePolicy::Default, Ok(7)).unwrap_err());
            assert!(
                message.starts_with("IPOT (indopremier.com) answered HTTP 502 on 2 tries"),
                "{message}"
            );
            assert!(
                message.ends_with(&format!(
                    "s ago; idx waits 60 s before asking IPOT again, {left} s left)"
                )),
                "{message}"
            );
        }
        assert_eq!(ipot.asked(), [], "the cooldown answers without a request");

        assert_eq!(
            ipot.call(CachePolicy::Offline, Ok(7)).unwrap(),
            7,
            "offline reads cache only and never meets the cooldown"
        );
    }

    #[test]
    fn no_cache_asks_ipot_anyway_and_a_recovery_ends_the_cooldown() {
        let ipot = Ipot::new();
        let _ = ipot.call(CachePolicy::Default, Err(down()));

        let still_down = ipot.call(CachePolicy::Refresh, Err(down()));
        assert_eq!(
            still_down.unwrap_err().to_string(),
            down().to_string(),
            "IPOT's own error, not the cooldown's"
        );
        assert_eq!(
            ipot.asked(),
            [Ask::WithRetries, Ask::WithRetries],
            "--no-cache probes IPOT live"
        );
        assert!(ipot.call(CachePolicy::Default, Ok(7)).is_err());
        assert_eq!(ipot.asked(), []);

        assert_eq!(ipot.call(CachePolicy::Refresh, Ok(7)).unwrap(), 7);
        assert_eq!(
            ipot.call(CachePolicy::Default, Ok(8)).unwrap(),
            8,
            "a live answer clears the outage at once"
        );
        assert_eq!(ipot.asked(), [Ask::WithRetries, Ask::WithRetries]);
    }

    #[test]
    fn each_failed_probe_lengthens_the_wait_up_to_ten_minutes() {
        let ipot = Ipot::new();
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        assert_eq!(ipot.asked(), [Ask::WithRetries]);
        let mut wait = 60;
        for (strikes, next) in [(2, 120), (3, 300), (4, 600), (5, 600), (6, 600)] {
            ipot.later(wait - 1);
            assert!(ipot.call(CachePolicy::Default, Ok(1)).is_err());
            assert_eq!(ipot.asked(), [], "{wait} s have not passed");

            ipot.later(1);
            let probe = ipot.call(CachePolicy::Default, Err(down()));
            assert_eq!(probe.unwrap_err().to_string(), down().to_string());
            assert_eq!(
                ipot.asked(),
                [Ask::Once],
                "the check after a cooldown is one request, not IPOT's retries"
            );

            let message = cooling_message(ipot.call(CachePolicy::Default, Ok(1)).unwrap_err());
            assert!(
                message.ends_with(&format!(
                    "(0 s ago, down {strikes} times in a row; idx waits {next} s before asking \
                     IPOT again, {next} s left)"
                )),
                "{message}"
            );
            wait = next;
        }
    }

    #[test]
    fn a_recovery_resets_the_wait_to_a_minute() {
        let ipot = Ipot::new();
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        ipot.later(60);
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        ipot.later(120);
        assert_eq!(ipot.call(CachePolicy::Default, Ok(5)).unwrap(), 5);
        assert_eq!(ipot.asked(), [Ask::WithRetries, Ask::Once, Ask::Once]);

        assert_eq!(ipot.call(CachePolicy::Default, Ok(6)).unwrap(), 6);
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        assert_eq!(
            ipot.asked(),
            [Ask::WithRetries, Ask::WithRetries],
            "a recovered IPOT gets its retries again"
        );
        let message = cooling_message(ipot.call(CachePolicy::Default, Ok(1)).unwrap_err());
        assert!(
            message.contains("(0 s ago; idx waits 60 s before asking IPOT again"),
            "{message}"
        );
    }

    #[test]
    fn an_outage_long_over_is_forgotten_rather_than_escalated() {
        let ipot = Ipot::new();
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        ipot.later(60);
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        ipot.later(120 + FORGOTTEN_AFTER_SECS);
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        assert_eq!(
            ipot.asked(),
            [Ask::WithRetries, Ask::Once, Ask::WithRetries],
            "an hour-old outage says nothing about IPOT now"
        );
        let message = cooling_message(ipot.call(CachePolicy::Default, Ok(1)).unwrap_err());
        assert!(message.contains("idx waits 60 s"), "{message}");
    }

    #[test]
    fn one_caller_checks_whether_ipot_is_back_and_the_rest_do_not_wait_for_it() {
        let ipot = Ipot::new();
        let _ = ipot.call(CachePolicy::Default, Err(down()));
        let after_cooldown = ipot.clock.get() + Duration::seconds(60);
        let cache = &ipot.cache;
        let at = move || after_cooldown;
        let (probing, probe_started) = channel();
        let (answer, ipot_answers) = channel::<Result<u32, IdxError>>();

        std::thread::scope(|scope| {
            let probe = scope.spawn(move || {
                through_cooldown_on(cache, CachePolicy::Default, at, |ask| {
                    probing.send(ask).unwrap();
                    ipot_answers.recv().unwrap()
                })
            });
            assert_eq!(probe_started.recv().unwrap(), Ask::Once);

            let asked_meanwhile = Cell::new(false);
            let meanwhile = through_cooldown_on(cache, CachePolicy::Default, at, |_| {
                asked_meanwhile.set(true);
                Ok(1)
            });
            assert!(!asked_meanwhile.get(), "one probe at a time");
            let message = cooling_message(meanwhile.unwrap_err());
            assert!(
                message.ends_with("(60 s ago; idx is asking IPOT now whether it is back)"),
                "{message}"
            );

            let elsewhere = self::cache();
            let other = through_cooldown_on(&elsewhere, CachePolicy::Default, at, |_| Ok(2));
            assert_eq!(other.unwrap(), 2, "another cache has its own outage state");

            answer.send(Err(down())).unwrap();
            assert!(probe.join().unwrap().is_err());
        });

        let message = cooling_message(
            through_cooldown_on(cache, CachePolicy::Default, at, |_| Ok(1)).unwrap_err(),
        );
        assert!(
            message.contains("down 2 times in a row; idx waits 120 s"),
            "the finished probe opened the next, longer cooldown: {message}"
        );
    }

    #[test]
    fn only_an_outage_starts_a_cooldown() {
        let ipot = Ipot::new();
        for one_request in [
            IdxError::SymbolNotFound("ZZZZ".to_string()),
            IdxError::Http("IPOT (indopremier.com) answered HTTP 404 on 5 tries".to_string()),
            IdxError::ParseError(String::new()),
        ] {
            let _ = ipot.call(CachePolicy::Default, Err(one_request.clone()));
            assert_eq!(
                ipot.call(CachePolicy::Default, Ok(1)).unwrap(),
                1,
                "{one_request:?}"
            );
        }

        let _ = ipot.call(CachePolicy::Default, Err(IdxError::RateLimited));
        let err = ipot.call(CachePolicy::Default, Ok(1)).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("provider unavailable: IPOT (indopremier.com): provider rate limited"),
            "{err}"
        );
    }
}
