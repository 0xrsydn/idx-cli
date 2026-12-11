---
title: Host idx-mcp
description: Run idx-mcp over Streamable HTTP for several clients, as a public server with --public, or behind a proxy.
sidebar:
  label: Hosting
---

`idx-mcp` speaks stdio by default: one client starts it and talks over the
pipes. To serve several clients from one machine, run the HTTP transport.
Known machines and limits are in [the overview](/mcp/#limits); setup per client
is in [Set up idx-mcp](/mcp/setup/).

## The HTTP transport

```bash
idx-mcp --transport http --listen 127.0.0.1:8787 --metrics-listen 127.0.0.1:9090
```

MCP is at `/mcp` (Streamable HTTP, stateless) and a health check at `/healthz`
on the `--listen` address. Prometheus metrics are at `/metrics` on
`--metrics-listen` only, so the two never share a port. `/healthz` reads the
ownership database at most every five seconds and answers:

```json
{"status":"ok","version":"0.6.0","ownership_populated":true,"latest_release":"2026-11-30"}
```

Identical read-only calls in flight together run once and share the answer,
reused for up to 5 seconds. SIGINT and SIGTERM stop new connections and let
calls in flight finish, up to 30 seconds.

## Run it for one team

Nothing secret is exposed as long as you listen on loopback:

```bash
idx-mcp --transport http --listen 127.0.0.1:8787
```

Clients on the same machine use `http://127.0.0.1:8787/mcp`. Remote clients
need a tunnel or a proxy; add `--allowed-host` for the host names they use, for
example `--allowed-host mcp.internal.example.com`. Without `--public`, anyone
who reaches the port gets the Stockbit tools and, with `--allow-sync`,
`ownership_sync` itself: treat the port like a logged-in session.

A systemd unit and a monthly sync timer are enough to keep it running:

```ini
[Service]
Environment=HOME=/var/lib/idx-mcp
Environment=XDG_DATA_HOME=/var/lib/idx-mcp/data
ExecStart=/usr/local/bin/idx-mcp --transport http --listen 127.0.0.1:8787
Restart=on-failure
DynamicUser=yes
StateDirectory=idx-mcp
```

```ini
[Timer]
OnCalendar=daily
Persistent=true
```

The timer runs `idx ownership sync` as the same user, so the server reads the
same `ownership.db`.

## Run it for the public

`--public` is hosted mode for a shared server:

- withholds `ownership_sync` and every Stockbit tool (`stockbit_login`,
  `stockbit_status`, `get_orderbook`, `get_intraday`, `get_corporate_actions`,
  `get_corporate_calendar`, `get_shareholder_movements`), because a Stockbit
  session is personal;
- refuses to start with the `stockbit` provider or the Stockbit history
  provider (`CONFIGERROR`);
- answers `get_foreign_flow` with `source: "idx"` with `UNSUPPORTED`;
- gives agents instructions that never mention Stockbit or the CLI.

It cannot be combined with `--allow-sync`. What remains is the 14 read-only
tools over market data, analysis and the KSEI register. Our hosted server,
`https://idx.rasyidanaf.com/mcp`, runs this way.

## Limits and flags

| Flag | Default | What it does |
| --- | --- | --- |
| `--transport http` | stdio | Serve Streamable HTTP instead of stdio |
| `--listen` | `127.0.0.1:8787` | Address for `/mcp` and `/healthz` |
| `--metrics-listen` | off | Separate address for Prometheus `/metrics` |
| `--max-concurrent` | 4 stdio, 16 HTTP | Tool calls that run at once; the rest wait |
| `--rate-limit-per-min` | off | Per-IP limit; the answer is `429` with `Retry-After` and `RATELIMITED` |
| `--trust-cf-ip` | off | Take the client IP from Cloudflare's `CF-Connecting-IP` |
| `--allowed-host` | loopback, any host with `--public` | Host header the server accepts; repeat for more |
| `--public` | off | Hosted mode, as above |

A public origin should sit behind something that terminates TLS, forwards only
`/mcp` and `/healthz`, and adds its own limit in front of the server's:

```text
# /etc/caddy/Caddyfile
mcp.example.com {
  @mcp path /mcp /healthz
  handle @mcp {
    reverse_proxy 127.0.0.1:8787 {
      flush_interval -1
    }
  }
  handle { respond 404 }
}
```

`flush_interval -1` keeps streaming responses unbuffered. If a CDN sits in
front, `--trust-cf-ip` makes the per-IP limit apply to the visitor rather than
the edge.

## Metrics

`idx_mcp_tool_calls_total{tool,status}`, `idx_mcp_tool_duration_seconds`,
`idx_mcp_coalesced_total`, `idx_mcp_rate_limited_total` and
`idx_mcp_active_calls`. A Prometheus scrape of `/metrics` plus the two counters
gives call rate, error ratio, p95 latency per tool, how much work was collapsed
by deduplication, and how often the limiter refused a client.

Three more families show what reaches the upstream providers, labelled by
`source` (`msn`, `yahoo`, `ipot`, ...):

- `idx_mcp_cache_lookups_total{source,bucket,outcome}` counts every cached
  fetch: `hit` (a fresh entry answered, no request), `fetched` (the provider
  answered), `stale` (the provider failed and an expired entry within its age
  bound answered, flagged `stale: true`), and `failed` (nothing could answer).
  `hit / (hit + fetched + stale + failed)` is the cache hit ratio, and
  `fetched + stale + failed` is the request rate the providers see.
- `idx_mcp_upstream_failures_total{source,code}` counts fetches that failed
  after the client's own retries, by error code such as `RATELIMITED`,
  `HTTP` or `PROVIDERUNAVAILABLE`.
- `idx_mcp_upstream_rate_limited_total{source}` counts every HTTP 429 a
  provider sent, including ones a retry got past. It is the earliest sign
  that a provider is limiting the server's IP.
