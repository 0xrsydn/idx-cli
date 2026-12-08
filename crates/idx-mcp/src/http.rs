use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::NaiveDate;
use idx_core::config::CoreConfig;
use idx_core::investor::Investor;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::hot::Hot;
use crate::server::IdxServer;

const CF_CONNECTING_IP: &str = "cf-connecting-ip";
const MAX_TRACKED_CLIENTS: usize = 10_000;
const HEALTH_TTL: Duration = Duration::from_secs(5);
const DRAIN_LIMIT: Duration = Duration::from_secs(30);

pub struct HttpOptions {
    pub listen: SocketAddr,
    pub metrics_listen: Option<SocketAddr>,
    pub rate_limit_per_min: u32,
    pub trust_cf_ip: bool,
    pub allowed_hosts: AllowedHosts,
}

pub enum AllowedHosts {
    Loopback,
    Any,
    Only(Vec<String>),
}

pub async fn serve(
    server: IdxServer,
    config: CoreConfig,
    hot: Arc<Hot>,
    options: HttpOptions,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let transport = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None);
    let transport = match options.allowed_hosts {
        AllowedHosts::Loopback => transport,
        AllowedHosts::Any => transport.disable_allowed_hosts(),
        AllowedHosts::Only(hosts) => transport.with_allowed_hosts(hosts),
    };
    let stop = transport.cancellation_token.clone();
    let mcp = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        transport,
    );

    let mut mcp_routes = Router::new().route_service("/mcp", mcp);
    if options.rate_limit_per_min > 0 {
        let gate = Arc::new(Gate {
            limiter: Limiter::new(options.rate_limit_per_min),
            trust_cf_ip: options.trust_cf_ip,
            hot: Arc::clone(&hot),
        });
        mcp_routes = mcp_routes.route_layer(middleware::from_fn_with_state(gate, rate_limit));
    }
    let health = Arc::new(Health::new(HEALTH_TTL, move || ownership_health(&config)));
    let app = mcp_routes.route(
        "/healthz",
        get(move || {
            let health = Arc::clone(&health);
            async move { healthz(&health).await }
        }),
    );

    let listener = TcpListener::bind(options.listen).await?;
    eprintln!("idx-mcp: MCP on http://{}/mcp", listener.local_addr()?);

    let metrics_server = match options.metrics_listen {
        Some(address) => {
            let listener = TcpListener::bind(address).await?;
            eprintln!(
                "idx-mcp: metrics on http://{}/metrics",
                listener.local_addr()?
            );
            let metrics = Router::new().route(
                "/metrics",
                get(move || {
                    let text = hot.metrics.render();
                    async move { ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], text) }
                }),
            );
            let stopped = stop.clone().cancelled_owned();
            Some(tokio::spawn(async move {
                axum::serve(listener, metrics)
                    .with_graceful_shutdown(stopped)
                    .await
            }))
        }
        None => None,
    };

    let drain = stop.child_token();
    let draining = drain.clone();
    let deadline = stop.clone();
    tokio::spawn(async move {
        shutdown.await;
        draining.cancel();
        tokio::time::sleep(DRAIN_LIMIT).await;
        deadline.cancel();
    });
    let served = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(drain.cancelled_owned())
    .await;
    stop.cancel();
    if let Some(metrics_server) = metrics_server {
        metrics_server.await.map_err(std::io::Error::other)??;
    }
    served
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnershipHealth {
    populated: bool,
    latest_release: Option<NaiveDate>,
}

fn ownership_health(config: &CoreConfig) -> OwnershipHealth {
    let status = Investor::new(config).status().ok();
    OwnershipHealth {
        populated: status.as_ref().is_some_and(|status| status.populated),
        latest_release: status.and_then(|status| status.latest_as_of_date),
    }
}

type ReadHealth = dyn Fn() -> OwnershipHealth + Send + Sync;

struct Health {
    ttl: Duration,
    read: Arc<ReadHealth>,
    last: tokio::sync::Mutex<Option<(Instant, OwnershipHealth)>>,
}

impl Health {
    fn new(ttl: Duration, read: impl Fn() -> OwnershipHealth + Send + Sync + 'static) -> Self {
        Self {
            ttl,
            read: Arc::new(read),
            last: tokio::sync::Mutex::new(None),
        }
    }

    async fn ownership(&self) -> Option<OwnershipHealth> {
        let mut last = self.last.lock().await;
        if let Some((at, health)) = *last
            && at.elapsed() < self.ttl
        {
            return Some(health);
        }
        let read = Arc::clone(&self.read);
        let health = tokio::task::spawn_blocking(move || read()).await.ok()?;
        *last = Some((Instant::now(), health));
        Some(health)
    }
}

async fn healthz(health: &Health) -> axum::Json<Value> {
    let ownership = health.ownership().await;
    axum::Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "ownership_populated": ownership.is_some_and(|ownership| ownership.populated),
        "latest_release": ownership.and_then(|ownership| ownership.latest_release),
    }))
}

struct Gate {
    limiter: Limiter,
    trust_cf_ip: bool,
    hot: Arc<Hot>,
}

impl Gate {
    fn client(&self, headers: &HeaderMap, peer: IpAddr) -> IpAddr {
        self.trust_cf_ip
            .then(|| headers.get(CF_CONNECTING_IP))
            .flatten()
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(peer)
    }
}

async fn rate_limit(
    State(gate): State<Arc<Gate>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let client = gate.client(request.headers(), peer.ip());
    match gate.limiter.admit(client, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(wait) => {
            gate.hot.metrics.count_rate_limited();
            let seconds = wait.as_secs().max(1);
            let body = axum::Json(json!({
                "error": true,
                "code": "RATELIMITED",
                "message": format!("too many requests from {client}; retry in {seconds} s"),
            }));
            let mut response = (StatusCode::TOO_MANY_REQUESTS, body).into_response();
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
            response
        }
    }
}

fn bucket_key(client: IpAddr) -> IpAddr {
    match client.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v6) & (u128::MAX << 64))),
    }
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

pub struct Limiter {
    capacity: f64,
    per_second: f64,
    buckets: Mutex<HashMap<IpAddr, Bucket>>,
}

impl Limiter {
    pub fn new(per_minute: u32) -> Self {
        let capacity = f64::from(per_minute.max(1));
        Self {
            capacity,
            per_second: capacity / 60.0,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    fn refilled(&self, bucket: &Bucket, now: Instant) -> f64 {
        let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
        (bucket.tokens + elapsed * self.per_second).min(self.capacity)
    }

    pub fn admit(&self, client: IpAddr, now: Instant) -> Result<(), Duration> {
        let client = bucket_key(client);
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if !buckets.contains_key(&client) && buckets.len() >= MAX_TRACKED_CLIENTS {
            buckets.retain(|_, bucket| self.refilled(bucket, now) < self.capacity);
            if buckets.len() >= MAX_TRACKED_CLIENTS {
                let mut by_age: Vec<(IpAddr, Instant)> = buckets
                    .iter()
                    .map(|(ip, bucket)| (*ip, bucket.at))
                    .collect();
                by_age.sort_unstable_by_key(|(_, at)| *at);
                let drop_count = buckets.len() - MAX_TRACKED_CLIENTS / 2;
                for (ip, _) in by_age.into_iter().take(drop_count) {
                    buckets.remove(&ip);
                }
            }
        }
        let bucket = buckets.entry(client).or_insert(Bucket {
            tokens: self.capacity,
            at: now,
        });
        bucket.tokens = self.refilled(bucket, now);
        bucket.at = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            let missing = 1.0 - bucket.tokens;
            Err(Duration::from_secs_f64(missing / self.per_second).max(Duration::from_secs(1)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn each_client_gets_its_own_minute_of_requests() {
        let limiter = Limiter::new(2);
        let start = Instant::now();
        assert!(limiter.admit(ip("10.0.0.1"), start).is_ok());
        assert!(limiter.admit(ip("10.0.0.1"), start).is_ok());
        let wait = limiter.admit(ip("10.0.0.1"), start).unwrap_err();
        assert_eq!(wait.as_secs(), 30);
        assert!(limiter.admit(ip("10.0.0.2"), start).is_ok());
        assert!(
            limiter
                .admit(ip("10.0.0.1"), start + Duration::from_secs(30))
                .is_ok()
        );
        assert!(
            limiter
                .admit(ip("10.0.0.1"), start + Duration::from_secs(31))
                .is_err()
        );
    }

    #[test]
    fn idle_clients_are_forgotten_once_the_table_is_full() {
        let limiter = Limiter::new(60);
        let start = Instant::now();
        for n in 0..MAX_TRACKED_CLIENTS {
            let client = IpAddr::from(std::net::Ipv4Addr::from(n as u32));
            assert!(limiter.admit(client, start).is_ok());
        }
        let later = start + Duration::from_secs(5);
        assert!(limiter.admit(ip("192.0.2.1"), later).is_ok());
        assert_eq!(limiter.buckets.lock().unwrap().len(), 1);
    }

    #[test]
    fn ipv6_clients_share_a_64_bucket() {
        let limiter = Limiter::new(2);
        let start = Instant::now();
        assert!(limiter.admit(ip("2001:db8:1:2::1"), start).is_ok());
        assert!(limiter.admit(ip("2001:db8:1:2::2"), start).is_ok());
        assert!(limiter.admit(ip("2001:db8:1:2::3"), start).is_err());
        assert!(limiter.admit(ip("2001:db8:1:3::1"), start).is_ok());
        assert_eq!(limiter.buckets.lock().unwrap().len(), 2);
    }

    #[test]
    fn ipv4_mapped_ipv6_clients_get_separate_ipv4_buckets() {
        let limiter = Limiter::new(1);
        let start = Instant::now();
        assert!(limiter.admit(ip("::ffff:10.0.0.1"), start).is_ok());
        assert!(limiter.admit(ip("::ffff:10.0.0.1"), start).is_err());
        assert!(limiter.admit(ip("10.0.0.1"), start).is_err());
        assert!(limiter.admit(ip("::ffff:10.0.0.2"), start).is_ok());
        assert_eq!(limiter.buckets.lock().unwrap().len(), 2);
    }

    #[test]
    fn client_table_stays_capped_under_address_flood() {
        let limiter = Limiter::new(1);
        let start = Instant::now();
        for index in 0..=(MAX_TRACKED_CLIENTS as u32 + 5) {
            let addr = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + index));
            assert!(
                limiter
                    .admit(addr, start + Duration::from_micros(u64::from(index)))
                    .is_ok()
            );
            assert!(limiter.buckets.lock().unwrap().len() <= MAX_TRACKED_CLIENTS);
        }
    }

    fn counting_health(ttl: Duration) -> (Arc<Health>, Arc<std::sync::atomic::AtomicUsize>) {
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let health = Health::new(ttl, move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
            OwnershipHealth {
                populated: true,
                latest_release: NaiveDate::from_ymd_opt(2026, 8, 31),
            }
        });
        (Arc::new(health), reads)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_flood_of_health_checks_reads_the_ownership_database_once() {
        let (health, reads) = counting_health(HEALTH_TTL);
        let checks: Vec<_> = (0..64)
            .map(|_| {
                let health = Arc::clone(&health);
                tokio::spawn(async move { health.ownership().await })
            })
            .collect();
        for check in checks {
            let ownership = check.await.unwrap().unwrap();
            assert!(ownership.populated);
            assert_eq!(
                ownership.latest_release,
                NaiveDate::from_ymd_opt(2026, 8, 31)
            );
        }
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_expired_health_check_reads_the_ownership_database_again() {
        let (health, reads) = counting_health(Duration::ZERO);
        health.ownership().await.unwrap();
        health.ownership().await.unwrap();
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn the_cloudflare_header_counts_only_when_trusted() {
        let mut headers = HeaderMap::new();
        headers.insert(CF_CONNECTING_IP, HeaderValue::from_static("203.0.113.9"));
        let gate = |trust_cf_ip| Gate {
            limiter: Limiter::new(1),
            trust_cf_ip,
            hot: Arc::new(Hot::new(Duration::ZERO)),
        };
        let peer = ip("127.0.0.1");
        assert_eq!(gate(true).client(&headers, peer), ip("203.0.113.9"));
        assert_eq!(gate(false).client(&headers, peer), peer);
        headers.insert(CF_CONNECTING_IP, HeaderValue::from_static("not an ip"));
        assert_eq!(gate(true).client(&headers, peer), peer);
    }
}
