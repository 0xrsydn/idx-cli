//! The `Idx` entry point and the cache policy shared by live-data lookups.

use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::api::{
    BrokerSummaryProvider, HistoryProvider, SelectedProvider, StockbitApi, broker_provider,
    default_provider, history_provider, stockbit_provider,
};
use crate::cache::Cache;
use crate::config::{CoreConfig, ProviderKind};
use crate::error::IdxError;
use crate::runtime;
use crate::telemetry::{self, Lookup};

/// How a live-data lookup may use the on-disk cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CachePolicy {
    /// Serve unexpired cache, otherwise fetch and store; on a fetch failure
    /// other than an auth error, fall back to an expired entry young enough.
    #[default]
    Default,
    /// Never touch the network; serve any cached entry, expired or not.
    Offline,
    /// Always fetch; neither read nor write the cache.
    Refresh,
}

impl CachePolicy {
    /// Maps the CLI's `--offline` / `--no-cache` flags, which are exclusive.
    pub fn from_flags(offline: bool, no_cache: bool) -> Result<Self, IdxError> {
        match (offline, no_cache) {
            (true, true) => Err(IdxError::InvalidInput(
                "cannot combine --offline with --no-cache".to_string(),
            )),
            (true, false) => Ok(Self::Offline),
            (false, true) => Ok(Self::Refresh),
            (false, false) => Ok(Self::Default),
        }
    }
}

/// Live data with where it came from and how fresh it is.
#[derive(Debug, Clone, Serialize)]
pub struct Fetched<T> {
    pub data: T,
    /// Provider that produced the data (e.g. `msn`, `yahoo`, `ipot`, `stockbit`).
    pub source: &'static str,
    pub fetched_at: DateTime<Utc>,
    /// True when an expired cache entry was served (offline, or after a
    /// failed fetch).
    pub stale: bool,
}

impl<T> Fetched<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Fetched<U> {
        Fetched {
            data: f(self.data),
            source: self.source,
            fetched_at: self.fetched_at,
            stale: self.stale,
        }
    }
}

/// Entry point for market, financial, and analysis data.
pub struct Idx {
    pub(crate) config: CoreConfig,
    pub(crate) provider: SelectedProvider,
    pub(crate) cache: Cache,
    pub(crate) clients: Clients,
}

#[derive(Default)]
pub(crate) struct Clients {
    broker: OnceLock<Box<dyn BrokerSummaryProvider + Send + Sync>>,
    stockbit: OnceLock<Box<dyn StockbitApi>>,
    yahoo_quotes: OnceLock<SelectedProvider>,
    yahoo_history: OnceLock<Box<dyn HistoryProvider + Send + Sync>>,
    msn_history: OnceLock<Box<dyn HistoryProvider + Send + Sync>>,
    stockbit_history: OnceLock<Box<dyn HistoryProvider + Send + Sync>>,
}

impl Idx {
    pub fn new(config: CoreConfig) -> Result<Self, IdxError> {
        let cache = Cache::at(config.cache_dir()?);
        Ok(Self::with_cache(config, cache))
    }

    pub(crate) fn with_cache(config: CoreConfig, cache: Cache) -> Self {
        let provider = default_provider(config.provider, config.verbose);
        Self {
            config,
            provider,
            cache,
            clients: Clients::default(),
        }
    }

    pub(crate) fn broker_client(&self) -> &dyn BrokerSummaryProvider {
        self.clients.broker.get_or_init(broker_provider).as_ref()
    }

    pub(crate) fn stockbit_client(&self) -> &dyn StockbitApi {
        self.clients
            .stockbit
            .get_or_init(stockbit_provider)
            .as_ref()
    }

    pub(crate) fn yahoo_quotes(&self) -> &SelectedProvider {
        self.clients
            .yahoo_quotes
            .get_or_init(|| default_provider(ProviderKind::Yahoo, self.config.verbose))
    }

    pub(crate) fn history_client(&self, source: ProviderKind) -> &dyn HistoryProvider {
        let slot = match source {
            ProviderKind::Yahoo => &self.clients.yahoo_history,
            ProviderKind::Msn => &self.clients.msn_history,
            ProviderKind::Stockbit => &self.clients.stockbit_history,
        };
        slot.get_or_init(|| history_provider(source, self.config.verbose))
            .as_ref()
    }

    pub fn config(&self) -> &CoreConfig {
        &self.config
    }

    pub fn market(&self) -> crate::market::Market<'_> {
        crate::market::Market { idx: self }
    }

    pub fn broker(&self) -> crate::broker::Broker<'_> {
        crate::broker::Broker { idx: self }
    }

    pub fn flow(&self) -> crate::flow::Flow<'_> {
        crate::flow::Flow { idx: self }
    }

    pub fn corporate(&self) -> crate::corporate::Corporate<'_> {
        crate::corporate::Corporate { idx: self }
    }

    pub fn movements(&self) -> crate::movements::Movements<'_> {
        crate::movements::Movements { idx: self }
    }

    pub fn financial(&self) -> crate::financial::Financial<'_> {
        crate::financial::Financial { idx: self }
    }

    pub fn analysis(&self) -> crate::analysis::Analysis<'_> {
        crate::analysis::Analysis { idx: self }
    }

    #[cfg(feature = "ownership")]
    pub fn investor(&self) -> crate::investor::Investor {
        crate::investor::Investor::new(&self.config)
    }

    pub(crate) fn resolve(&self, symbol: &str) -> Result<String, IdxError> {
        crate::api::resolve_symbol(symbol, &self.config.exchange)
    }

    pub(crate) fn resolve_company(&self, symbol: &str, what: &str) -> Result<String, IdxError> {
        let resolved = self.resolve(symbol)?;
        if crate::api::is_index_symbol(&resolved) {
            return Err(IdxError::Unsupported(format!(
                "{resolved}: indices do not have {what}"
            )));
        }
        Ok(resolved)
    }

    /// The resolved symbol and its bare IDX code, for sources that cover
    /// IDX (`.JK`) stocks only; `what` names the data in the error.
    pub(crate) fn idx_code(&self, symbol: &str, what: &str) -> Result<(String, String), IdxError> {
        let resolved = self.resolve(symbol)?;
        match resolved.strip_suffix(".JK") {
            Some(code) if !code.is_empty() => Ok((resolved.clone(), code.to_string())),
            _ => Err(IdxError::Unsupported(format!(
                "{resolved}: {what} covers IDX (.JK) stocks only"
            ))),
        }
    }

    pub(crate) fn bucket(&self, key: &str) -> String {
        format!("{}-{key}", self.provider.kind().as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaleFallback {
    UpToSecs(u64),
    AnyAge,
}

impl StaleFallback {
    pub(crate) const LIVE_SESSION: Self = Self::UpToSecs(15 * 60);
    pub(crate) const PRICE_HISTORY: Self = Self::UpToSecs(3 * 24 * 3600);
    pub(crate) const ANNOUNCEMENTS: Self = Self::UpToSecs(7 * 24 * 3600);

    fn admits(self, fetched_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        match self {
            Self::AnyAge => true,
            Self::UpToSecs(limit) => {
                now.signed_duration_since(fetched_at).num_seconds()
                    <= i64::try_from(limit).unwrap_or(i64::MAX)
            }
        }
    }
}

fn cache_may_stand_in_for(err: &IdxError) -> bool {
    !matches!(err, IdxError::AuthError(_))
}

pub(crate) struct CacheSpec<'a> {
    pub bucket: &'a str,
    pub key: &'a str,
    pub ttl_secs: u64,
    pub stale_fallback: StaleFallback,
    /// Named in the stale-fallback warning.
    pub subject: &'a str,
    pub source: &'static str,
}

/// Fetches through the cache. `finish` turns the raw fetch into the cached
/// value; its errors propagate without a stale-cache fallback.
pub(crate) fn cached_fetch<R, T>(
    cache: &Cache,
    spec: CacheSpec<'_>,
    policy: CachePolicy,
    fetch: impl FnOnce() -> Result<R, IdxError>,
    finish: impl FnOnce(R) -> Result<T, IdxError>,
) -> Result<Fetched<T>, IdxError>
where
    T: Serialize + DeserializeOwned,
{
    let hit = |hit: crate::cache::Cached<T>, stale: bool| Fetched {
        data: hit.data,
        source: spec.source,
        fetched_at: hit.fetched_at,
        stale,
    };

    match policy {
        CachePolicy::Default => {
            if let Some(fresh) = cache.fresh::<T>(spec.bucket, spec.key)? {
                telemetry::lookup(spec.source, spec.bucket, Lookup::Hit);
                return Ok(hit(fresh, false));
            }
        }
        CachePolicy::Offline => {
            return cache
                .offline::<T>(spec.bucket, spec.key)?
                .map(|cached| {
                    let stale = cached.expired;
                    hit(cached, stale)
                })
                .ok_or_else(|| IdxError::CacheMiss(format!("{}/{}", spec.bucket, spec.key)));
        }
        CachePolicy::Refresh => {}
    }

    let use_cache = policy == CachePolicy::Default;
    match fetch() {
        Ok(raw) => {
            let data = finish(raw).inspect_err(|err| {
                telemetry::failure(spec.source, err);
                telemetry::lookup(spec.source, spec.bucket, Lookup::Failed);
            })?;
            telemetry::lookup(spec.source, spec.bucket, Lookup::Fetched);
            if use_cache {
                cache.put(spec.bucket, spec.key, &data, spec.ttl_secs)?;
            }
            Ok(Fetched {
                data,
                source: spec.source,
                fetched_at: Utc::now(),
                stale: false,
            })
        }
        Err(err) => {
            telemetry::failure(spec.source, &err);
            if use_cache
                && cache_may_stand_in_for(&err)
                && let Some(stale) = cache.any::<T>(spec.bucket, spec.key)?
                && spec.stale_fallback.admits(stale.fetched_at, Utc::now())
            {
                runtime::warn(format!(
                    "network failed ({err}), serving stale cache for {} fetched {}",
                    spec.subject,
                    stale.fetched_at.to_rfc3339()
                ));
                telemetry::lookup(spec.source, spec.bucket, Lookup::Stale);
                return Ok(hit(stale, true));
            }
            telemetry::lookup(spec.source, spec.bucket, Lookup::Failed);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::{DateTime, Duration, Utc};

    use super::{CachePolicy, CacheSpec, StaleFallback, cached_fetch};
    use crate::cache::Cache;
    use crate::error::IdxError;

    fn cache_with_entry(name: &str, fetched_at: DateTime<Utc>) -> Cache {
        let root = std::env::temp_dir().join(format!(
            "idx-client-{name}-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(root.join("bucket")).unwrap();
        let entry = serde_json::json!({
            "fetched_at": fetched_at,
            "ttl_secs": 5,
            "schema_version": 1,
            "idx_version": env!("CARGO_PKG_VERSION"),
            "data": 5500,
        });
        std::fs::write(root.join("bucket/BBCA.JK.json"), entry.to_string()).unwrap();
        Cache::at(root)
    }

    fn spec(stale_fallback: StaleFallback) -> CacheSpec<'static> {
        CacheSpec {
            bucket: "bucket",
            key: "BBCA.JK",
            ttl_secs: 5,
            stale_fallback,
            subject: "BBCA.JK",
            source: "test",
        }
    }

    fn fetch_failing_with(
        cache: &Cache,
        stale_fallback: StaleFallback,
        err: IdxError,
    ) -> Result<(i64, bool), IdxError> {
        cached_fetch(
            cache,
            spec(stale_fallback),
            CachePolicy::Default,
            || Err(err),
            Ok::<i64, _>,
        )
        .map(|fetched| (fetched.data, fetched.stale))
    }

    #[test]
    fn every_cached_fetch_counts_its_outcome_and_upstream_failure() {
        use crate::telemetry::{Lookup, snapshot};

        let bucket: &'static str =
            Box::leak(format!("telemetry-{}", fastrand::u64(..)).into_boxed_str());
        let root = std::env::temp_dir().join(format!("idx-client-{bucket}"));
        let cache = Cache::at(root);
        let spec = |ttl_secs| CacheSpec {
            bucket,
            key: "BBCA.JK",
            ttl_secs,
            stale_fallback: StaleFallback::AnyAge,
            subject: "BBCA.JK",
            source: "cached-fetch-test",
        };
        let fetch = |ttl_secs, answer: Result<i64, IdxError>| {
            cached_fetch(&cache, spec(ttl_secs), CachePolicy::Default, || answer, Ok)
        };

        let failed = fetch(0, Err(IdxError::RateLimited));
        assert!(matches!(failed, Err(IdxError::RateLimited)), "{failed:?}");
        assert!(!fetch(0, Ok(1)).unwrap().stale);
        assert!(fetch(0, Err(IdxError::Http("reset".into()))).unwrap().stale);
        fetch(3600, Ok(2)).unwrap();
        assert_eq!(fetch(3600, Err(IdxError::RateLimited)).unwrap().data, 2);

        let seen = snapshot();
        let lookups = |outcome| {
            seen.lookups
                .get(&("cached-fetch-test", bucket.to_string(), outcome))
                .copied()
                .unwrap_or(0)
        };
        assert_eq!(
            [Lookup::Hit, Lookup::Fetched, Lookup::Stale, Lookup::Failed].map(lookups),
            [1, 2, 1, 1]
        );
        let failures = |code: &str| {
            seen.failures
                .get(&("cached-fetch-test", code.to_string()))
                .copied()
        };
        assert_eq!(failures("RATELIMITED"), Some(1));
        assert_eq!(failures("HTTP"), Some(1));
    }

    #[test]
    fn live_session_data_older_than_its_bound_surfaces_the_fetch_error() {
        let twenty_days_old = cache_with_entry("live-old", Utc::now() - Duration::days(20));
        let failed = fetch_failing_with(
            &twenty_days_old,
            StaleFallback::LIVE_SESSION,
            IdxError::ProviderUnavailable(None),
        );
        assert!(
            matches!(failed, Err(IdxError::ProviderUnavailable(_))),
            "a 20-day-old order book must not stand in for today's: {failed:?}"
        );
    }

    #[test]
    fn live_session_data_within_its_bound_is_served_stale() {
        let minutes_old = cache_with_entry("live-young", Utc::now() - Duration::minutes(5));
        assert_eq!(
            fetch_failing_with(
                &minutes_old,
                StaleFallback::LIVE_SESSION,
                IdxError::ProviderUnavailable(None)
            )
            .unwrap(),
            (5500, true)
        );
    }

    #[test]
    fn slow_moving_data_is_served_stale_at_any_age() {
        let a_year_old = cache_with_entry("any-age", Utc::now() - Duration::days(365));
        assert_eq!(
            fetch_failing_with(
                &a_year_old,
                StaleFallback::AnyAge,
                IdxError::Http("timeout".into())
            )
            .unwrap(),
            (5500, true)
        );
    }

    #[test]
    fn a_refused_session_is_never_masked_by_cache_of_any_age() {
        for (bucket_rule, age) in [
            (StaleFallback::LIVE_SESSION, Duration::seconds(10)),
            (StaleFallback::ANNOUNCEMENTS, Duration::hours(1)),
            (StaleFallback::AnyAge, Duration::days(20)),
        ] {
            let cache = cache_with_entry("auth", Utc::now() - age);
            let failed = fetch_failing_with(
                &cache,
                bucket_rule,
                IdxError::AuthError("Stockbit rejected the refresh token".into()),
            );
            assert!(
                matches!(failed, Err(IdxError::AuthError(_))),
                "{bucket_rule:?} at {age}: only signing in again fixes a refused session, so \
                 the answer must not depend on what is cached: {failed:?}"
            );
        }
    }

    #[test]
    fn offline_serves_cache_of_any_age_whatever_the_bound() {
        let twenty_days_old = cache_with_entry("offline", Utc::now() - Duration::days(20));
        let fetched = Cell::new(false);
        let served = cached_fetch(
            &twenty_days_old,
            spec(StaleFallback::LIVE_SESSION),
            CachePolicy::Offline,
            || {
                fetched.set(true);
                Ok(0)
            },
            Ok::<i64, _>,
        )
        .unwrap();
        assert!(!fetched.get(), "offline never fetches");
        assert_eq!((served.data, served.stale), (5500, true));
    }

    #[test]
    fn stale_bounds_admit_up_to_their_limit_inclusive() {
        let now = Utc::now();
        let limit = StaleFallback::LIVE_SESSION;
        assert!(limit.admits(now - Duration::minutes(15), now));
        assert!(!limit.admits(now - Duration::minutes(15) - Duration::seconds(1), now));
        assert!(
            limit.admits(now + Duration::minutes(1), now),
            "an entry from a clock slightly ahead is young, not old"
        );
        assert!(StaleFallback::AnyAge.admits(now - Duration::days(10_000), now));
    }

    fn offline_idx() -> super::Idx {
        super::Idx::with_cache(
            crate::config::CoreConfig::default(),
            Cache::at(std::env::temp_dir().join(format!(
                "idx-client-index-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ))),
        )
    }

    #[test]
    fn one_idx_serves_calls_on_many_threads_with_the_clients_it_built_once() {
        fn shared_across_threads<T: Send + Sync>() {}
        shared_across_threads::<super::Idx>();

        let idx = offline_idx();
        let address = |client: &dyn crate::api::BrokerSummaryProvider| {
            std::ptr::from_ref(client).cast::<()>() as usize
        };
        let first = address(idx.broker_client());
        let from_threads: Vec<usize> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| address(idx.broker_client())))
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        assert!(from_threads.iter().all(|&address| address == first));
        assert!(std::ptr::addr_eq(
            idx.history_client(crate::config::ProviderKind::Yahoo),
            idx.history_client(crate::config::ProviderKind::Yahoo)
        ));
        assert!(std::ptr::addr_eq(
            idx.stockbit_client(),
            idx.stockbit_client()
        ));
    }

    fn unsupported_message<T>(result: Result<super::Fetched<T>, IdxError>) -> String {
        match result {
            Err(IdxError::Unsupported(message)) => message,
            Err(err) => panic!("expected UNSUPPORTED, got {err:?}"),
            Ok(_) => panic!("expected UNSUPPORTED, got data"),
        }
    }

    #[test]
    fn an_index_is_unsupported_for_company_data_before_any_cache_or_fetch() {
        let idx = offline_idx();
        let analysis = idx.analysis();
        let financial = idx.financial();
        let offline = CachePolicy::Offline;
        let fundamentals = "^JKSE: indices do not have fundamentals";
        for symbol in ["IHSG", "^JKSE"] {
            assert_eq!(
                unsupported_message(analysis.fundamental(symbol, offline)),
                fundamentals
            );
            assert_eq!(
                unsupported_message(analysis.growth(symbol, offline)),
                fundamentals
            );
            assert_eq!(
                unsupported_message(analysis.valuation(symbol, offline)),
                fundamentals
            );
            assert_eq!(
                unsupported_message(analysis.risk(symbol, offline)),
                fundamentals
            );
        }
        assert!(matches!(
            analysis.compare(&["IHSG"], offline),
            Err(IdxError::Unsupported(_))
        ));
        assert_eq!(
            unsupported_message(financial.profile("IHSG", offline)),
            "^JKSE: indices do not have profiles"
        );
        assert_eq!(
            unsupported_message(financial.statements(
                "IHSG",
                &crate::financial::StatementFilter::all(),
                offline
            )),
            "^JKSE: indices do not have financial statements"
        );
        assert_eq!(
            unsupported_message(financial.earnings(
                "IHSG",
                crate::financial::EarningsFilter::default(),
                offline
            )),
            "^JKSE: indices do not have earnings"
        );
        assert_eq!(
            unsupported_message(financial.sentiment("LQ45", offline)),
            "^JKLQ45: indices do not have sentiment"
        );
        assert_eq!(
            unsupported_message(financial.insights("^JKSE", offline)),
            "^JKSE: indices do not have insights"
        );
        for (symbol, resolved) in [("IHSG", "^JKSE"), ("^JKSE", "^JKSE"), ("LQ45", "^JKLQ45")] {
            assert_eq!(
                unsupported_message(financial.news(symbol, 10, offline)),
                format!("{resolved}: indices do not have news"),
                "{symbol}"
            );
        }

        assert!(
            matches!(
                analysis.fundamental("BBCA", offline),
                Err(IdxError::CacheMiss(_))
            ),
            "a stock still reaches the cache"
        );
        assert!(
            matches!(
                financial.news("BBCA", 10, offline),
                Err(IdxError::CacheMiss(_))
            ),
            "a stock's news still reaches the cache"
        );
    }
}
