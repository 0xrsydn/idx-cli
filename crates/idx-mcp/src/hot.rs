use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rmcp::ErrorData;
use rmcp::model::{CallToolResponse, JsonObject};
use serde_json::Value;
use tokio::sync::watch;

use crate::metrics::{CallStatus, Metrics};

pub type ToolOutcome = Result<CallToolResponse, ErrorData>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Ran,
    Joined,
    Cached,
}

pub struct Hot {
    pub metrics: Metrics,
    pub flights: Flights<ToolOutcome>,
}

impl Hot {
    pub fn new(ttl: Duration) -> Self {
        Self {
            metrics: Metrics::default(),
            flights: Flights::new(ttl, succeeded),
        }
    }

    pub fn record(&self, tool: &str, outcome: &ToolOutcome, origin: Origin, elapsed: Duration) {
        let status = match succeeded(outcome) {
            true => CallStatus::Ok,
            false => CallStatus::Error,
        };
        self.metrics.count_call(tool, status);
        match origin {
            Origin::Ran => self.metrics.observe_run(tool, elapsed),
            Origin::Joined | Origin::Cached => self.metrics.count_coalesced(),
        }
    }
}

pub fn succeeded(outcome: &ToolOutcome) -> bool {
    matches!(outcome, Ok(CallToolResponse::Complete(result)) if result.is_error != Some(true))
}

pub fn call_key(tool: &str, arguments: Option<&JsonObject>) -> String {
    let mut key = String::from(tool);
    key.push('\u{0}');
    match arguments {
        Some(arguments) => canonical_object(arguments, &mut key),
        None => key.push_str("{}"),
    }
    key
}

fn canonical_object(object: &JsonObject, out: &mut String) {
    let mut entries: Vec<(&String, &Value)> = object.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    out.push('{');
    for (n, (name, value)) in entries.into_iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&Value::String(name.clone()).to_string());
        out.push(':');
        canonical(value, out);
    }
    out.push('}');
}

fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(object) => canonical_object(object, out),
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

struct Board<V> {
    flying: HashMap<String, watch::Receiver<Option<V>>>,
    landed: HashMap<String, (Instant, V)>,
}

pub struct Flights<V> {
    ttl: Duration,
    keep: fn(&V) -> bool,
    board: Arc<Mutex<Board<V>>>,
}

impl<V: Clone + Send + Sync + 'static> Flights<V> {
    pub fn new(ttl: Duration, keep: fn(&V) -> bool) -> Self {
        Self {
            ttl,
            keep,
            board: Arc::new(Mutex::new(Board {
                flying: HashMap::new(),
                landed: HashMap::new(),
            })),
        }
    }

    pub async fn run<F, Fut>(&self, key: String, work: F) -> Option<(V, Origin)>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = V> + Send + 'static,
    {
        let (mut receiver, origin) = {
            let mut board = lock(&self.board);
            let now = Instant::now();
            let ttl = self.ttl;
            board
                .landed
                .retain(|_, (at, _)| now.saturating_duration_since(*at) < ttl);
            if let Some((_, value)) = board.landed.get(&key) {
                return Some((value.clone(), Origin::Cached));
            }
            match board.flying.get(&key) {
                Some(receiver) => (receiver.clone(), Origin::Joined),
                None => {
                    let (sender, receiver) = watch::channel(None);
                    board.flying.insert(key.clone(), receiver.clone());
                    let landing = Landing {
                        board: Arc::clone(&self.board),
                        key,
                        ttl,
                        keep: self.keep,
                        sender: Some(sender),
                    };
                    let flight = work();
                    tokio::spawn(async move { landing.land(flight.await) });
                    (receiver, Origin::Ran)
                }
            }
        };
        let value = receiver
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|seen| seen.clone())?;
        Some((value, origin))
    }
}

struct Landing<V> {
    board: Arc<Mutex<Board<V>>>,
    key: String,
    ttl: Duration,
    keep: fn(&V) -> bool,
    sender: Option<watch::Sender<Option<V>>>,
}

impl<V: Clone> Landing<V> {
    fn land(mut self, value: V) {
        {
            let mut board = lock(&self.board);
            board.flying.remove(&self.key);
            if !self.ttl.is_zero() && (self.keep)(&value) {
                board
                    .landed
                    .insert(self.key.clone(), (Instant::now(), value.clone()));
            }
        }
        if let Some(sender) = self.sender.take() {
            sender.send_replace(Some(value));
        }
    }
}

impl<V> Drop for Landing<V> {
    fn drop(&mut self) {
        if self.sender.is_some() {
            lock(&self.board).flying.remove(&self.key);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    fn object(value: Value) -> JsonObject {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn keys_ignore_argument_order_but_not_values() {
        let a = object(json!({"symbols": ["BBCA"], "limit": 2, "nested": {"b": 1, "a": 2}}));
        let b = object(json!({"nested": {"a": 2, "b": 1}, "limit": 2, "symbols": ["BBCA"]}));
        assert_eq!(
            call_key("get_quotes", Some(&a)),
            call_key("get_quotes", Some(&b))
        );
        let c = object(json!({"symbols": ["BBRI"], "limit": 2, "nested": {"b": 1, "a": 2}}));
        assert_ne!(
            call_key("get_quotes", Some(&a)),
            call_key("get_quotes", Some(&c))
        );
        assert_ne!(
            call_key("get_quotes", None),
            call_key("screen_stocks", None)
        );
        assert_eq!(
            call_key("get_quotes", None),
            call_key("get_quotes", Some(&JsonObject::new()))
        );
    }

    #[tokio::test]
    async fn concurrent_callers_share_one_run_and_later_ones_hit_the_cache() {
        let flights = Arc::new(Flights::<u32>::new(Duration::from_secs(60), |_| true));
        let runs = Arc::new(AtomicUsize::new(0));
        let (release, gate) = watch::channel(false);
        let mut callers = Vec::new();
        for _ in 0..8 {
            let flights = Arc::clone(&flights);
            let runs = Arc::clone(&runs);
            let mut gate = gate.clone();
            callers.push(tokio::spawn(async move {
                flights
                    .run("k".to_string(), move || async move {
                        runs.fetch_add(1, Ordering::SeqCst);
                        let _ = gate.wait_for(|open| *open).await;
                        7
                    })
                    .await
            }));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        release.send_replace(true);
        let mut origins = Vec::new();
        for caller in callers {
            let (value, origin) = caller.await.unwrap().unwrap();
            assert_eq!(value, 7);
            origins.push(origin);
        }
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(origins.iter().filter(|o| **o == Origin::Ran).count(), 1);
        let (_, origin) = flights.run("k".to_string(), || async { 8 }).await.unwrap();
        assert_eq!(origin, Origin::Cached);
    }

    #[tokio::test]
    async fn rejected_and_expired_answers_run_again() {
        let flights = Flights::<u32>::new(Duration::from_secs(60), |value| *value != 0);
        let (_, first) = flights.run("k".into(), || async { 0 }).await.unwrap();
        let (value, again) = flights.run("k".into(), || async { 1 }).await.unwrap();
        assert_eq!((first, again, value), (Origin::Ran, Origin::Ran, 1));

        let uncached = Flights::<u32>::new(Duration::ZERO, |_| true);
        uncached.run("k".into(), || async { 1 }).await.unwrap();
        let (_, origin) = uncached.run("k".into(), || async { 2 }).await.unwrap();
        assert_eq!(origin, Origin::Ran);
    }

    #[tokio::test]
    async fn a_failed_flight_frees_its_key() {
        let flights = Flights::<u32>::new(Duration::from_secs(60), |_| true);
        let crashed = flights
            .run("k".into(), || async { panic!("the work failed") })
            .await;
        assert!(crashed.is_none());
        let (value, origin) = flights.run("k".into(), || async { 3 }).await.unwrap();
        assert_eq!((value, origin), (3, Origin::Ran));
    }
}
