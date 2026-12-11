use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const BUCKETS: [f64; 10] = [0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallStatus {
    Ok,
    Error,
}

impl CallStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
        }
    }
}

#[derive(Default)]
struct Histogram {
    buckets: [u64; BUCKETS.len()],
    sum: f64,
    count: u64,
}

#[derive(Default)]
pub struct Metrics {
    calls: Mutex<BTreeMap<(String, CallStatus), u64>>,
    durations: Mutex<BTreeMap<String, Histogram>>,
    coalesced: AtomicU64,
    rate_limited: AtomicU64,
    active: AtomicU64,
}

pub struct ActiveCall<'a>(&'a AtomicU64);

impl Drop for ActiveCall<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Metrics {
    pub fn active_call(&self) -> ActiveCall<'_> {
        self.active.fetch_add(1, Ordering::Relaxed);
        ActiveCall(&self.active)
    }

    pub fn count_call(&self, tool: &str, status: CallStatus) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        *calls.entry((tool.to_string(), status)).or_default() += 1;
    }

    pub fn observe_run(&self, tool: &str, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        let mut durations = self
            .durations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let histogram = durations.entry(tool.to_string()).or_default();
        for (count, bound) in histogram.buckets.iter_mut().zip(BUCKETS) {
            if seconds <= bound {
                *count += 1;
            }
        }
        histogram.sum += seconds;
        histogram.count += 1;
    }

    pub fn count_coalesced(&self) {
        self.coalesced.fetch_add(1, Ordering::Relaxed);
    }

    pub fn count_rate_limited(&self) {
        self.rate_limited.fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(
            "# HELP idx_mcp_tool_calls_total Tool calls answered, by tool and status.\n\
             # TYPE idx_mcp_tool_calls_total counter\n",
        );
        for ((tool, status), count) in self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            let _ = writeln!(
                out,
                "idx_mcp_tool_calls_total{{tool=\"{tool}\",status=\"{}\"}} {count}",
                status.as_str()
            );
        }
        out.push_str(
            "# HELP idx_mcp_tool_duration_seconds Time a tool call ran, for calls not served \
             by another caller's run or the response cache.\n\
             # TYPE idx_mcp_tool_duration_seconds histogram\n",
        );
        for (tool, histogram) in self
            .durations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            for (bound, count) in BUCKETS.iter().zip(histogram.buckets) {
                let _ = writeln!(
                    out,
                    "idx_mcp_tool_duration_seconds_bucket{{tool=\"{tool}\",le=\"{bound}\"}} {count}"
                );
            }
            let _ = writeln!(
                out,
                "idx_mcp_tool_duration_seconds_bucket{{tool=\"{tool}\",le=\"+Inf\"}} {}\n\
                 idx_mcp_tool_duration_seconds_sum{{tool=\"{tool}\"}} {}\n\
                 idx_mcp_tool_duration_seconds_count{{tool=\"{tool}\"}} {}",
                histogram.count, histogram.sum, histogram.count
            );
        }
        let _ = write!(
            out,
            "# HELP idx_mcp_coalesced_total Tool calls answered by an identical call in flight \
             or from the response cache.\n\
             # TYPE idx_mcp_coalesced_total counter\n\
             idx_mcp_coalesced_total {}\n\
             # HELP idx_mcp_rate_limited_total Requests refused with 429 Too Many Requests.\n\
             # TYPE idx_mcp_rate_limited_total counter\n\
             idx_mcp_rate_limited_total {}\n\
             # HELP idx_mcp_active_calls Tool calls in progress.\n\
             # TYPE idx_mcp_active_calls gauge\n\
             idx_mcp_active_calls {}\n",
            self.coalesced.load(Ordering::Relaxed),
            self.rate_limited.load(Ordering::Relaxed),
            self.active.load(Ordering::Relaxed),
        );
        render_upstream(&mut out, &idx_core::telemetry::snapshot());
        out
    }
}

fn render_upstream(out: &mut String, upstream: &idx_core::telemetry::Snapshot) {
    out.push_str(
        "# HELP idx_mcp_cache_lookups_total Cached fetches by source, cache bucket and outcome: \
         hit (fresh cache), fetched (upstream answered), stale (upstream failed, expired \
         entry served) or failed (upstream failed, nothing served).\n\
         # TYPE idx_mcp_cache_lookups_total counter\n",
    );
    for ((source, bucket, outcome), count) in &upstream.lookups {
        let _ = writeln!(
            out,
            "idx_mcp_cache_lookups_total{{source=\"{source}\",bucket=\"{bucket}\",outcome=\"{}\"}} {count}",
            outcome.as_str()
        );
    }
    out.push_str(
        "# HELP idx_mcp_upstream_failures_total Upstream fetches that failed after the \
         client's retries, by source and error code.\n\
         # TYPE idx_mcp_upstream_failures_total counter\n",
    );
    for ((source, code), count) in &upstream.failures {
        let _ = writeln!(
            out,
            "idx_mcp_upstream_failures_total{{source=\"{source}\",code=\"{code}\"}} {count}"
        );
    }
    out.push_str(
        "# HELP idx_mcp_upstream_rate_limited_total HTTP 429 responses from upstream \
         providers, retried ones included.\n\
         # TYPE idx_mcp_upstream_rate_limited_total counter\n",
    );
    for (source, count) in &upstream.rate_limited_responses {
        let _ = writeln!(
            out,
            "idx_mcp_upstream_rate_limited_total{{source=\"{source}\"}} {count}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_prometheus_text_with_cumulative_buckets() {
        let metrics = Metrics::default();
        metrics.count_call("get_quotes", CallStatus::Ok);
        metrics.count_call("get_quotes", CallStatus::Ok);
        metrics.count_call("get_quotes", CallStatus::Error);
        metrics.observe_run("get_quotes", Duration::from_millis(200));
        metrics.count_coalesced();
        metrics.count_rate_limited();
        let active = metrics.active_call();
        let text = metrics.render();
        drop(active);
        for line in [
            "idx_mcp_tool_calls_total{tool=\"get_quotes\",status=\"ok\"} 2",
            "idx_mcp_tool_calls_total{tool=\"get_quotes\",status=\"error\"} 1",
            "idx_mcp_tool_duration_seconds_bucket{tool=\"get_quotes\",le=\"0.1\"} 0",
            "idx_mcp_tool_duration_seconds_bucket{tool=\"get_quotes\",le=\"0.25\"} 1",
            "idx_mcp_tool_duration_seconds_bucket{tool=\"get_quotes\",le=\"+Inf\"} 1",
            "idx_mcp_tool_duration_seconds_count{tool=\"get_quotes\"} 1",
            "idx_mcp_coalesced_total 1",
            "idx_mcp_rate_limited_total 1",
            "idx_mcp_active_calls 1",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} missing:\n{text}");
        }
        assert!(metrics.render().contains("idx_mcp_active_calls 0"));
    }

    #[test]
    fn renders_upstream_counters_with_their_labels() {
        use idx_core::telemetry::{Lookup, Snapshot};

        let mut upstream = Snapshot::default();
        upstream
            .lookups
            .insert(("msn", "msn-quote".to_string(), Lookup::Hit), 3);
        upstream
            .lookups
            .insert(("msn", "msn-quote".to_string(), Lookup::Stale), 1);
        upstream
            .failures
            .insert(("yahoo", "RATELIMITED".to_string()), 2);
        upstream.rate_limited_responses.insert("yahoo", 6);
        let mut text = String::new();
        render_upstream(&mut text, &upstream);
        for line in [
            "# TYPE idx_mcp_cache_lookups_total counter",
            "idx_mcp_cache_lookups_total{source=\"msn\",bucket=\"msn-quote\",outcome=\"hit\"} 3",
            "idx_mcp_cache_lookups_total{source=\"msn\",bucket=\"msn-quote\",outcome=\"stale\"} 1",
            "# TYPE idx_mcp_upstream_failures_total counter",
            "idx_mcp_upstream_failures_total{source=\"yahoo\",code=\"RATELIMITED\"} 2",
            "# TYPE idx_mcp_upstream_rate_limited_total counter",
            "idx_mcp_upstream_rate_limited_total{source=\"yahoo\"} 6",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} missing:\n{text}");
        }
    }
}
