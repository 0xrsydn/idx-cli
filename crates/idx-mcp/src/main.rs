//! `idx-mcp`: an MCP server (stdio or Streamable HTTP) over idx-core. See docs/DESIGN.md.

mod hot;
mod http;
mod metrics;
mod params;
mod server;

use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{CommandFactory, Parser, ValueEnum};
use idx_core::api::stockbit::signin;
use idx_core::config::{CoreConfig, HistoryProviderKind, ProviderKind};
use idx_core::error::IdxError;
use rmcp::ServiceExt;

use crate::http::{AllowedHosts, HttpOptions};
use crate::server::{Exposure, IdxServer};

const STDIO_CONCURRENCY: usize = 4;
const HTTP_CONCURRENCY: usize = 16;
const HOT_CACHE_SECS: u64 = 5;

#[derive(Debug, Parser)]
#[command(
    name = "idx-mcp",
    version,
    about = "MCP server (stdio or Streamable HTTP) for Indonesian stock market (IDX) data"
)]
struct Args {
    /// Expose the ownership_sync tool, which downloads the KSEI ownership
    /// snapshot (several MB) into the local database.
    #[arg(long, conflicts_with = "public")]
    allow_sync: bool,

    /// How clients reach the server.
    #[arg(long, value_enum, default_value_t = Transport::Stdio)]
    transport: Transport,

    /// Address the HTTP transport listens on; MCP is served at /mcp and a
    /// health check at /healthz [default: 127.0.0.1:8787].
    #[arg(long, value_name = "ADDR")]
    listen: Option<SocketAddr>,

    /// Serve Prometheus metrics at /metrics on this separate address, kept
    /// off the public listener (HTTP only).
    #[arg(long, value_name = "ADDR")]
    metrics_listen: Option<SocketAddr>,

    /// Hosted mode for a shared server: withhold ownership_sync and every
    /// Stockbit tool, refuse the stockbit provider, and serve foreign flow
    /// from IPOT only.
    #[arg(long)]
    public: bool,

    /// Tool calls that run at once; the rest wait their turn [default: 4
    /// over stdio, 16 over HTTP].
    #[arg(long, value_name = "N")]
    max_concurrent: Option<NonZeroUsize>,

    /// Requests per minute each client IP may send to /mcp before it gets
    /// 429 Too Many Requests; 0 turns the limit off (HTTP only).
    #[arg(long, value_name = "N", default_value_t = 0)]
    rate_limit_per_min: u32,

    /// Take the client IP from Cloudflare's CF-Connecting-IP header, falling
    /// back to the peer address; only behind Cloudflare (HTTP only).
    #[arg(long)]
    trust_cf_ip: bool,

    /// A Host header the HTTP transport accepts, such as mcp.example.com;
    /// repeat for more [default: loopback names, or any host with --public].
    #[arg(long = "allowed-host", value_name = "HOST")]
    allowed_hosts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Transport {
    /// One client over stdin and stdout.
    Stdio,
    /// Streamable HTTP (stateless) for any number of clients.
    Http,
}

impl Args {
    fn http_only_flag(&self) -> Option<&'static str> {
        [
            (self.listen.is_some(), "--listen"),
            (self.metrics_listen.is_some(), "--metrics-listen"),
            (self.rate_limit_per_min != 0, "--rate-limit-per-min"),
            (self.trust_cf_ip, "--trust-cf-ip"),
            (!self.allowed_hosts.is_empty(), "--allowed-host"),
        ]
        .into_iter()
        .find_map(|(given, flag)| given.then_some(flag))
    }

    fn listen_address(&self) -> SocketAddr {
        self.listen
            .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 8787)))
    }

    fn network_exposure_warning(&self) -> Option<String> {
        let listen = self.listen_address();
        if self.public || listen.ip().is_loopback() {
            return None;
        }
        let sync = match self.allow_sync {
            true => " and ownership_sync",
            false => "",
        };
        Some(format!(
            "idx-mcp: warning: listening on {listen}, which other machines can reach, without \
             --public: anyone who can connect gets the Stockbit session tools (stockbit_login, \
             get_orderbook, ...){sync}. Listen on 127.0.0.1, or add --public for a shared server."
        ))
    }

    fn exposure(&self) -> Exposure {
        match self.public {
            true => Exposure::Public,
            false => Exposure::Local {
                allow_sync: self.allow_sync,
            },
        }
    }
}

fn check_public(config: &CoreConfig) -> Result<(), IdxError> {
    let stockbit = config.provider == ProviderKind::Stockbit
        || config.history_provider == HistoryProviderKind::Stockbit;
    match stockbit {
        true => Err(IdxError::ConfigError(
            "--public forbids the stockbit provider: Stockbit's terms allow personal use \
             only. Set the provider and history provider to msn or yahoo (IDX_PROVIDER, \
             IDX_HISTORY_PROVIDER or config.toml) for a hosted server."
                .to_string(),
        )),
        false => Ok(()),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    if args.transport == Transport::Stdio
        && let Some(flag) = args.http_only_flag()
    {
        Args::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                format!("{flag} needs --transport http"),
            )
            .exit();
    }
    let config = match CoreConfig::load().and_then(|config| match args.public {
        true => check_public(&config).map(|()| config),
        false => Ok(config),
    }) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(err.exit_code() as u8);
        }
    };

    match args.transport {
        Transport::Stdio => serve_stdio(args, config).await,
        Transport::Http => serve_http(args, config).await,
    }
}

async fn serve_http(args: Args, config: CoreConfig) -> ExitCode {
    if let Some(warning) = args.network_exposure_warning() {
        eprintln!("{warning}");
    }
    let ttl = Duration::from_secs(HOT_CACHE_SECS.min(config.quote_ttl));
    let hot = Arc::new(hot::Hot::new(ttl));
    let max_concurrent = args
        .max_concurrent
        .map_or(HTTP_CONCURRENCY, NonZeroUsize::get);
    let server = IdxServer::new(
        config.clone(),
        args.exposure(),
        max_concurrent,
        Some(Arc::clone(&hot)),
    );
    let listen = args.listen_address();
    let allowed_hosts = match (args.allowed_hosts.is_empty(), args.public) {
        (false, _) => AllowedHosts::Only(args.allowed_hosts),
        (true, true) => AllowedHosts::Any,
        (true, false) => AllowedHosts::Loopback,
    };
    let options = HttpOptions {
        listen,
        metrics_listen: args.metrics_listen,
        rate_limit_per_min: args.rate_limit_per_min,
        trust_cf_ip: args.trust_cf_ip,
        allowed_hosts,
    };
    let served = http::serve(server, config, hot, options, terminated()).await;
    let _ = tokio::task::spawn_blocking(signin::shutdown).await;
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn serve_stdio(args: Args, config: CoreConfig) -> ExitCode {
    let max_concurrent = args
        .max_concurrent
        .map_or(STDIO_CONCURRENCY, NonZeroUsize::get);
    let server = IdxServer::new(config, args.exposure(), max_concurrent, None);
    let running = match server.serve(rmcp::transport::stdio()).await {
        Ok(running) => running,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    tokio::select! {
        finished = running.waiting() => {
            let _ = tokio::task::spawn_blocking(signin::shutdown).await;
            match finished {
                Ok(_) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("error: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        () = terminated() => {
            let _ = tokio::task::spawn_blocking(signin::shutdown).await;
            // The stdin reader is a blocking thread the runtime would wait for.
            std::process::exit(0);
        }
    }
}

/// Resolves when the process is told to stop.
async fn terminated() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning(flags: &[&str]) -> Option<String> {
        Args::try_parse_from(["idx-mcp", "--transport", "http"].iter().chain(flags))
            .expect("valid flags")
            .network_exposure_warning()
    }

    #[test]
    fn a_reachable_listener_without_public_warns_about_the_session_tools() {
        for listen in ["0.0.0.0:8787", "192.168.1.5:8787", "[::]:8787"] {
            let said = warning(&["--listen", listen]).expect(listen);
            assert!(said.contains("without --public"), "{said}");
            assert!(said.contains("stockbit_login"), "{said}");
            assert!(!said.contains("ownership_sync"), "{said}");
        }
        let said = warning(&["--listen", "0.0.0.0:8787", "--allow-sync"]).expect("warned");
        assert!(said.contains("ownership_sync"), "{said}");
    }

    #[test]
    fn loopback_or_public_listeners_do_not_warn() {
        for flags in [
            &[][..],
            &["--listen", "127.0.0.1:9000"][..],
            &["--listen", "[::1]:9000"][..],
            &["--listen", "0.0.0.0:8787", "--public"][..],
        ] {
            assert_eq!(warning(flags), None, "{flags:?}");
        }
    }
}
