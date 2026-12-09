---
title: Troubleshooting
description: What each error code means and what to do about the common failures.
sidebar:
  label: Troubleshooting
---

Most failures answer with one error object on stderr and an exit code:

```json
{"error":true,"code":"CLOUDFLARECHALLENGE","message":"cloudflare challenge: IDX stock summary: ..."}
```

Start with `-v` (`-vv` for more) to see which request failed and which cache was
used. The [output page](/cli/output/) has the exit codes; this page has what to do.

## By error code

| Code | Exit | What to do |
| --- | --- | --- |
| `INVALIDINPUT` | 2 | The message names the argument, ticker or date range. Fix the command; date ranges need `--from` before `--to`. |
| `CONFIGERROR` | 2 | `idx config path` names the file; `idx config` prints the effective values. `IDX_*` environment variables override it. |
| `SYMBOLNOTFOUND` | 3 | The ticker is not listed, or ownership data has not been downloaded. Run `idx ownership releases`; an empty list means `idx ownership sync`. |
| `NOMARKETDATA` | 3 | The source has no rows for that session, often a holiday or a suspended stock. `stocks quote` says when a quote is `behind_session`. |
| `CACHEMISS` | 3 | `--offline` was set and the answer is not cached. Drop `--offline` or warm the cache. |
| `HTTP` | 4 | An upstream answered with an error. Retry; with `-v` the message names the URL and status. |
| `RATELIMITED` | 4 | Back off and retry. Over HTTP, `idx-mcp` sends `Retry-After`; the hosted server allows 60 requests a minute per IP. |
| `PROVIDERUNAVAILABLE` | 4 | The provider is down. Broker, bandar and flow data come from Indo Premier (IPOT); a 502 usually clears in minutes. idx waits 60 seconds before asking IPOT again, and longer each time it is still down, up to 10 minutes. |
| `UPSTREAMBLOCKED` | 4 | A CDN refused the request. Wait, or change network; a Stockbit sign-in blocked by its CDN reads as this, not `AUTHERROR`. |
| `OFFLINE` | 4 | `--offline` was set and the network was needed. |
| `AUTHERROR` | 4 | The Stockbit session ended. Run `idx stockbit login`, or call `stockbit_login` from an agent. Retrying does not help. |
| `UNSUPPORTED` | 5 | That source does not carry this data: indices have no fundamentals, MSN has no intraday. Try another provider or command. |
| `CLOUDFLARECHALLENGE` | 6 | idx.co.id answered with a challenge that `curl` cannot solve. |
| `IO`, `PARSEERROR`, `DATABASEERROR`, `PDFPARSEERROR` | 1 | A local file, a parser or the database. Re-run with `-v`; a repeated parse error is worth an issue with the command and the message. |

## IDX refuses idx (`CLOUDFLARECHALLENGE`, exit 6)

IDX puts a Cloudflare challenge in front of `idx.co.id` for datacenter and
VPN addresses. Index quotes, history and screens do not touch it; these
commands do: `ownership discover`, `ownership import --url`,
`stocks flow --source idx`.

- Retry from another network. Residential egress works; a VPS often does not.
- `idx ownership sync` downloads a maintained snapshot instead of fetching
  IDX, and needs no challenge solved.
- In a browser, open
  [Data Kepemilikan Saham](https://www.idx.co.id/id/perusahaan-tercatat/data-kepemilikan-saham/),
  download the XLSX, then `idx ownership import --file <path>`.

## Ownership data looks empty

A fresh install has no ownership database. `idx ownership releases` answers
`[]` until `idx ownership sync` runs once. Until then every ownership command
answers as if the ticker did not exist (`SYMBOLNOTFOUND`).

`idx ownership sync` keeps the last three months and never replaces a local
database that holds more history than the snapshot. `--force` replaces it
anyway.

## Quotes look stale

`quotes`, `intraday` and screen rows carry `behind_session`: true when the last
trade predates the latest IDX session. Sources can lag, so a quote read before
the close can still show the previous day. The table says so under the quote.

## MCP: the agent shows no tools

- **Restart the client.** It keeps the old process until it restarts.
- **Check the registration:** `claude mcp list` for Claude Code, `hermes mcp
  test idx` for Hermes, the client's own MCP panel elsewhere.
- **Claude Code scope:** `claude mcp add --scope user idx -- npx -y idx-mcp`
  registers idx for every project; without `--scope user` it applies to the
  current directory only.
- **`npx` needs Node 16 or later.** A first run downloads the binary, which can
  take longer than a client's start timeout.
- **Tools are missing, not the server:** `idx-mcp --public` withholds
  `ownership_sync` and the Stockbit tools by design. Start it without
  `--public` for those.
- **Ownership tools answer `ownership_status` with an empty database:** run
  `npx -y idx-cli ownership sync`, or start the server with `--allow-sync`.

## The hosted server answers 429

`https://idx.rasyidanaf.com/mcp` allows 60 requests a minute per IP and bodies
up to 1 MiB. The answer carries `Retry-After`. Heavy loops should call
`get_quotes` with up to 20 tickers at once instead of one call per ticker.

## Helper tools are missing

`ownership import --url` and `ownership discover` need `curl-impersonate`
(`curl_chrome116` or `IDX_CURL_IMPERSONATE_BIN`), and PDF imports need `mutool`
from MuPDF. The Nix install bundles both; on other platforms install them, or
use the XLSX register, which needs neither. The
[install page](/start/install/#helper-tools) lists the details.

Still stuck? Open an issue with the command, the full error object and
`idx version`: <https://github.com/0xrsydn/idx-cli/issues>.
