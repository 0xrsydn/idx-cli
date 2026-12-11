use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::error::IdxError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lookup {
    Hit,
    Fetched,
    Stale,
    Failed,
}

impl Lookup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Fetched => "fetched",
            Self::Stale => "stale",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub lookups: BTreeMap<(&'static str, String, Lookup), u64>,
    pub failures: BTreeMap<(&'static str, String), u64>,
    pub rate_limited_responses: BTreeMap<&'static str, u64>,
}

static COUNTS: Mutex<Snapshot> = Mutex::new(Snapshot {
    lookups: BTreeMap::new(),
    failures: BTreeMap::new(),
    rate_limited_responses: BTreeMap::new(),
});

fn counts() -> MutexGuard<'static, Snapshot> {
    COUNTS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn snapshot() -> Snapshot {
    counts().clone()
}

pub(crate) fn lookup(source: &'static str, bucket: &str, outcome: Lookup) {
    *counts()
        .lookups
        .entry((source, bucket.to_string(), outcome))
        .or_default() += 1;
}

pub(crate) fn failure(source: &'static str, err: &IdxError) {
    *counts()
        .failures
        .entry((source, err.code().to_string()))
        .or_default() += 1;
}

pub(crate) fn rate_limited_response(source: &'static str) {
    *counts().rate_limited_responses.entry(source).or_default() += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_accumulate_under_their_labels() {
        let bucket = format!("telemetry-test-{}", fastrand::u64(..));
        lookup("msn", &bucket, Lookup::Hit);
        lookup("msn", &bucket, Lookup::Hit);
        lookup("msn", &bucket, Lookup::Stale);
        failure("telemetry-counts-test", &IdxError::RateLimited);
        rate_limited_response("telemetry-counts-test");
        rate_limited_response("telemetry-counts-test");

        let seen = snapshot();
        let count = |outcome| seen.lookups.get(&("msn", bucket.clone(), outcome)).copied();
        assert_eq!(count(Lookup::Hit), Some(2));
        assert_eq!(count(Lookup::Stale), Some(1));
        assert_eq!(count(Lookup::Fetched), None);
        assert_eq!(
            seen.failures
                .get(&("telemetry-counts-test", "RATELIMITED".to_string())),
            Some(&1)
        );
        assert_eq!(
            seen.rate_limited_responses.get("telemetry-counts-test"),
            Some(&2)
        );
    }
}
