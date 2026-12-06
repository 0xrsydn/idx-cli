# Roadmap

Open work only. Shipped behavior is described in `README.md` and `docs/`;
history lives in git.

## Stocks
- `market summary`: market breadth and an index overview (index levels alone
  are already `stocks intraday ^JKSE` and `--provider stockbit stocks quote IHSG`)
- `market movers`: top gainers, losers, and volume
- `market sectors`: sector performance overview
- `screen query "<EXPR>"`: filter stocks by expression
- `screen presets` / `screen run <PRESET>`: built-in screener presets
  (graduate `screen` out of `stocks` only if these grow into a richer workflow)
- Multi-period financial statements (today `financials` is single-period)
- Order book depth without a login: no free source exists (IDX sells delayed
  depth to vendors); `stocks orderbook` needs the user's Stockbit login.
- Shareholder movement follow-ups: `ownership movements
  --summary`, a per-symbol score (net value, distinct buyers, share-plan
  flag), then an event study before calling any of it a signal; joining
  holders to ownership entities by name. Corporate-action follow-ups:
  ex-dates of splits, bonuses and rights noted in `stocks history`, and the
  `stock_dividend` / `reversesplit` row shapes once Stockbit lists one.
- Stockbit login follow-ups: hourly OHLCV from the session's `1w` chart (the
  `1d` chart is per-minute closes only); confirming session 1 is
  `STATE_NAME_SESSION_1` (session 2, `BREAK` and `MARKET_CLOSED` were
  recorded on 2026-11-03), and when `has_foreign_bs` turns on with the day's
  foreign figures; an
  opt-in daily refresh so a session outlives the refresh token's week, once
  it is known whether Stockbit caps a session's total life; confirming live
  the cookie-only token cookies (`sb_social_access_token`,
  `sb_social_refresh_token`) and that their JWTs work on `exodus.stockbit.com`;
  and moving to Stockbit's official OAuth 2.1 + PKCE sign-in
  (`stockbit.com/oauth/authorize`, `market:read`) once a client can register
  (`docs/STOCKBIT.md`, "Signing in").
- Google sign-in in idx's browser window: refused on 2026-10-31, most likely
  over `--remote-debugging-port`.
- Show the Stockbit public page's best bid/offer sizes (shares, equal to the
  session API's book on 2026-10-23).
- Observe Stockbit's `market_hour.status` in the pre-open (08:45-09:00) and
  the closing auction (15:50-16:00) before `--watch` or alerts build on it;
  `open`, `break` and `close` are known, and the bid/offer gate hides the book
  for anything but `open`.
- Bandarmology follow-ups: a daily series (per-session readings and the
  cumulative top-N net) and a price-move phase (quiet accumulation, markup),
  calibration of the `top_concentration_v1` thresholds across more sessions,
  and a market-wide foreign flow screen from one IDX trading summary
- News beyond MSN in `news` / `get_company` (`docs/IDX_NEWS.md`): Google News
  RSS per ticker, and IDX disclosures and exchange news through a
  maintainer-published feed

## Ownership
- Store the register's `CONTROLLER_OR_AFFILIATE` flag (from the 30 Oct 2026
  report; about 1,200 controller and 950 affiliate rows) and show it in
  `ticker`, `entity` and `changes`, so a controller's moves stand apart.
  Needs a DB column, the snapshot format, and blank for older reports.

## Workflow
- `watchlist`: named symbol sets usable by other commands
- `alerts`: price alerts with a daemon
- CSV/TSV output
- Additional providers (Alpha Vantage, Twelve Data); IDX's own site serves
  only `stocks flow --source idx` today

## Agent integration
- JSON Schema export for command output

## Frontends
- `idx-api`, an HTTP frontend over idx-core. Decide first whether it is
  self-hosted only: re-serving MSN, Yahoo or IDX data publicly raises
  terms-of-use and rate-limit questions a local CLI does not. Map errors to
  status by class (`INVALIDINPUT` 400, `SYMBOLNOTFOUND` 404, `RATELIMITED` 429,
  upstream failures 502) with the same `{code, message}` body.
- Bundling: an `idx mcp` subcommand behind a Cargo feature, or one npm
  package that installs both binaries.

## Upstream sources not used yet
- Stockbit holder composition by period
  (`/insider/shareholding/composition/companies/{SYM}`) as a source for
  `ownership changes`.
- Stockbit market detector as `--source stockbit` for `stocks broker` and
  `bandar`.
- Analyst consensus and ratings from Stockbit `/analyst-ratings/{SYM}`.
- Stockbit trade tape (running trade, trade book), alongside `--watch`.
- Whether Stockbit `/corpaction/{type}` takes a date range.
- An IDX news publisher: a scheduled stealth browser writing static JSON (90
  days of disclosures plus exchange news, hourly on trading days), merged with
  MSN as `source: idx|msn`. Decide IDX's terms and hosting first. Also test
  publisher RSS feeds (Kontan, Bisnis, CNBC Indonesia, Katadata).
- A versioned JSON result envelope that can carry staleness in CLI output.

## Known limits
- `stocks flow --source idx` depends on IDX's Cloudflare passing a
  curl-impersonate profile (only `curl_safari184` in October 2026) and on the
  network; the default IPOT source rounds to one decimal.
- Yahoo can return `429` from datacenter IPs; requests retry with backoff but
  can still fail.
- MSN history for IDX is price-only (`1mo`, `3mo`, `1y`); Yahoo stays the
  default OHLCV source.
