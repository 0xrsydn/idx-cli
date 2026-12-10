---
title: Configuration
description: Config file, environment variables and their precedence.
---

idx works without configuration. To change defaults, use the config file,
environment variables or flags. When they disagree, the first one wins:

1. command-line flags
2. environment variables
3. the config file
4. built-in defaults

## Config file

`~/.config/idx/config.toml` (or `$XDG_CONFIG_HOME/idx/config.toml`):

```bash
idx config init                        # write the defaults below
idx config set general.output json
idx config get cache.quote_ttl
idx config path
```

`idx config` prints plain text, even when piped, so `$(idx config path)` works
in scripts. Ask for JSON with `-o json`, `IDX_OUTPUT=json`, or
`output = "json"`.

```toml
[general]
provider = "msn"           # msn | yahoo | stockbit
history_provider = "auto"  # auto | yahoo | msn | stockbit
exchange = "JK"
# output = "json"          # json (default) | table | jsonl | auto
color = true

[cache]
quote_ttl = 300            # seconds
fundamental_ttl = 3600

[ownership]
# db_path = "/path/to/ownership.db"
# snapshot_manifest = "https://..."

[stockbit]
# login_listen = "127.0.0.1:7878"            # where the sign-in page listens
# login_url = "https://idx.example.ts.net"   # the address you publish it at
```

## Environment variables

| Variable | Overrides |
| --- | --- |
| `IDX_PROVIDER` | `general.provider` |
| `IDX_HISTORY_PROVIDER` | `general.history_provider` |
| `IDX_EXCHANGE` | `general.exchange` |
| `IDX_OUTPUT` | `general.output` |
| `IDX_NO_COLOR` | `general.color` (`1` or `true` disables colour) |
| `IDX_CACHE_QUOTE_TTL` | `cache.quote_ttl` |
| `IDX_CACHE_FUNDAMENTAL_TTL` | `cache.fundamental_ttl` |
| `IDX_OWNERSHIP_SNAPSHOT_MANIFEST` | `ownership.snapshot_manifest` |
| `IDX_CURL_IMPERSONATE_BIN` | path to a `curl_chrome*` binary |
| `IDX_STOCKBIT_LOGIN_LISTEN` | `stockbit.login_listen`: where the [sign-in page](/cli/stockbit/#give-the-page-your-own-address) listens |
| `IDX_STOCKBIT_LOGIN_URL` | `stockbit.login_url`: the address you publish that page at |
| `IDX_STOCKBIT_REFRESH_TOKEN` | seeds a [Stockbit session](/cli/stockbit/#with-your-stockbit-login) when none is stored |
| `IDX_STOCKBIT_ACCESS_TOKEN` | seeds the session's access token |

## Files idx keeps

| What | Where |
| --- | --- |
| Config | `~/.config/idx/config.toml` |
| Cache | `~/.cache/idx/` (`idx cache info`, `idx cache clear`) |
| Ownership database | `~/.local/share/idx/ownership.db` |
| Stockbit session (after `idx stockbit login`) | `~/.config/idx/stockbit-session.json`, owner-only |

The MCP server reads the same config, cache and database.

## Offline and caching

Quotes are cached for `quote_ttl` seconds and fundamentals for
`fundamental_ttl`. `--offline` makes no network requests and serves cached
data, even when stale; `--no-cache` always fetches.

When a fetch fails, an expired cache entry is served in its place (with a
warning) only while it is young enough: 15 minutes for quotes, order books and
intraday data, 3 days for price history, 7 days for corporate actions and
shareholder movements. Past that the error is reported. A refused Stockbit
session is always an `AUTHERROR`; run `idx stockbit login` again.

:::note
A config created by `idx config init` before v0.7 pins `output = "auto"`
(tables in a terminal), and one created before v0.3 pins `output = "table"`.
Run `idx config set general.output json` for the JSON default, or keep
`auto` for tables in a terminal and JSON when piped.
:::
