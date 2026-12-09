---
title: MCP server
description: idx-mcp serves idx's stock and ownership data to AI agents over MCP.
---

`idx-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
server, over stdio or Streamable HTTP. It gives an agent the same data as the `idx` CLI, as
[21 tools](/mcp/tools/) (plus an opt-in `ownership_sync`): quotes, today's
session by the minute, the order book, corporate actions and insider movements (with a Stockbit
login), price history, screening, company data, analysis, comparison, broker summaries,
bandarmology, foreign flow, and the KSEI ownership queries.

It shares idx's [config, cache and ownership database](/start/config/#files-idx-keeps),
so `idx ownership sync` in a terminal also feeds the server.

[Set it up in your agent →](/mcp/setup/), or point your client at the
[hosted server](/mcp/setup/#use-the-hosted-server) with nothing installed.

## Results

Tools that fetch live data return:

```json
{
  "data": { "...": "the same shape as idx -o json" },
  "source": "msn",
  "fetched_at": "2026-10-15T03:20:11Z",
  "stale": false
}
```

`source` is the provider (`msn`, `yahoo`, `ipot`, `idx` or `stockbit`). Results are cached on disk;
`stale` is true when an expired cache entry was served because a fresh fetch
failed. A cached entry stands in only while it is young enough: 15 minutes for
quotes, order books, intraday data, the screener and today's broker and flow
summaries; 3 days for price history and technical analysis; 7 days for
corporate actions and shareholder movements; any age for profiles, financials
and past sessions. Older, the fetch's error comes back instead. A refused
Stockbit session is always `AUTHERROR`, whatever is cached, since only signing
in again fixes it. Ownership tools return their data directly, from the local
database.

What `idx` prints as a warning in a terminal comes back in `warnings`, on an
answer or an error, when there was any. For example, history that fell back to
Yahoo because Stockbit refused your session says so, and a stale answer names
the failure behind it:

```json
{
  "data": [{ "date": "2026-11-03", "close": 9875, "...": "..." }],
  "source": "yahoo",
  "fetched_at": "2026-11-04T03:20:11Z",
  "stale": false,
  "warnings": ["Stockbit rejected the session; run `idx stockbit login` again; history falls back to yahoo meanwhile"]
}
```

Errors come back as a tool result with `isError` set and the CLI's error
body, so the agent can decide whether to retry:

```json
{"error": true, "code": "PROVIDERUNAVAILABLE", "message": "..."}
```

## Limits

| Input | Limit |
| --- | --- |
| tickers per call (`get_quotes`, `compare_stocks`) | 20, duplicates removed |
| `get_intraday` `tail` | 400 minutes (default: the whole session) |
| `get_orderbook` `depth` | 50 levels per side (default 10) |
| `screen_stocks` `limit` | 200 |
| `search_investors` `limit` | 100 |
| `get_ownership_changes` `limit` | 300 per page (default 200); page with `offset` |
| concurrent tool calls | 4 over stdio, 16 over HTTP (`--max-concurrent`) |

Running the HTTP transport, behind a proxy or as a public server:
[Host idx-mcp](/mcp/hosting/).

## Ownership data

Ownership tools need a populated database. Either run `idx ownership sync`
once, or start the server with `--allow-sync`, which adds an
`ownership_sync` tool so the agent can download the snapshot itself (several
MB).

KSEI publishes a release a month. `ownership_status` says how old the latest
local one is (`latest_age_days`) and sets `newer_release_expected` once that
passes 35 days, with a `next` step: with `--allow-sync` the agent calls
`ownership_sync`, which reads a small manifest and downloads only when a newer
snapshot is published; without it the agent tells you to run
`idx ownership sync`. On a server, a monthly timer running that command keeps
the database current with no agent involved.
