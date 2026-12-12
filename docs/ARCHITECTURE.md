# Architecture

What each upstream was found to do that the code and fixtures do not show,
with the date it was seen, and the choices that follow from it. The rules the
code keeps are its tests.

## MSN

- `financialstatements` states no unit beyond each section's `currency` and
  mixes scales in one statement: most amounts are whole units, some are in
  millions (`netInterestIncome`, `netSales`, `incomeTaxTotal`), and some
  counts and per-share values carry a million they never had
  (`fullTimeEmployees`, `tangibleBookValuePerShareCommonEq`). The income
  statement's `minorityInterest` holds diluted EPS.
- The scale depends only on the field name: a December 2026 survey of 128
  tickers (1,278 statements, 243 fields; banks, insurers and industrials, IDR
  and USD) found no field whose scale varied, and the million-scaled fields
  reconcile exactly with their whole-unit siblings (`netSales` with
  `totalRevenue`). So the unit is declared per field, and a field nobody has
  classified is withheld rather than guessed.
- IDX charts are price-only: no OHLC, no volume.
- Quotes can lag the close by hours.
- Screener lists: `st_list_largecap`, `st_list_highvol` and
  `st_list_mostactive` return no rows, and `st_list_52wkhi`/`_52wklow` hold
  stocks far from either end of their range while missing ones at it. Those
  screens rank the whole IDX universe (887 stocks) locally instead.
- `pageIndex` is ignored; one request returns at most 5000 rows (5500 returns
  none).
- `marketCapCurrency` (December 2026): every IDX row was IDR, other exchanges
  mixed currencies and some rows stated none (`""`). MSN sends no exchange
  rate (`marketCapSort` is always 0), so `large-cap` ranks rupiah caps only.

## Yahoo

- Yahoo can answer `429` to datacenter IPs. Requests retry with backoff and
  can still fail. A hosted idx-mcp sends every user's requests from one IP;
  `idx_mcp_upstream_rate_limited_total{source="yahoo"}` shows when it starts.
- The daily history of a stock that did not trade (suspension, halt, a quiet
  day) is padded with `0`-volume bars whose open, high, low and close equal
  the previous close.

## IPOT (Indo Premier)

- The broker summary is parsed with html5ever: a hand-written reader kept
  disagreeing with browsers on crafted markup in the 0.4.0 review.
- Figures of a million and more arrive abbreviated (`1.6 M`). `F. NVal`
  ignores the investor and board filters. With `fd=F` or `fd=D` the footer is
  only that side's buying (BBCA 2026-10-16: foreign 1.7 T, domestic 4.9 T of
  6.6 T); on all boards a side's selling is its buying less the foreign net
  (foreign) or plus it (domestic): foreign 1.7 + 2.3 = 4.0 T against IDX's
  3.95 T regular.
- IPOT rounds each broker row and the footer separately, so the top 10
  sellers can sum past the side's selling (BBCA foreign 2026-10-16: 4,004.2 B
  against 4.0 T). Bandar shares are capped at 10000 bps for this; the cap kept
  the name `top_concentration_v1` because it changes only readings past 100%.
- An unknown code is HTTP 200 with `Invalid stock code!`. The server answers
  spurious nginx 404s for seconds at a time, and answered 502 on 2026-10-31.
- On 2026-12-08 the homepage answered 200 in about 11 ms while the whole
  `/module/` tree, `data-brokersummary.php` included, answered nginx `502 Bad
  Gateway` after 2.5 to 3 s, even to Camoufox (Firefox) with the homepage's
  cookies and `X-Requested-With: XMLHttpRequest`. There was no WAF challenge
  or 403: the PHP backend behind nginx was down. A 5xx is therefore tried
  twice and then read as `PROVIDERUNAVAILABLE`, as is a timeout, and a
  bandar screen or flow stops at the first such error instead of asking for
  every remaining ticker or session.
- Each such call still cost 5.5 to 9 s (two 502s) or the full timeout, so
  four IPOT-backed MCP calls in a row ran past a client's 120 s limit. The
  timeout is 10 s (a healthy answer takes under 1 s), and an upstream-wide
  IPOT error is recorded in the cache (`ipot-outage-v2/state.json`).
  While its cooldown runs, `Broker::summary` answers `PROVIDERUNAVAILABLE`
  with the recorded detail without a request; the cache makes it hold for
  idx-mcp's later tool calls and for the next CLI command alike.
  `CachePolicy::Refresh` (`--no-cache`) asks anyway, and a summary deletes
  the record.
- With IPOT down for hours (from 2026-12-08), a flat 60 s cooldown still
  cost a 5 to 30 s stall every minute. The cooldown is 60, 120, 300 and then
  600 s for each check in a row that finds IPOT down. When a cooldown ends,
  one call per cache checks with a single request (no retry on a 5xx); calls
  meanwhile answer at once. An outage whose cooldown ended over 10 minutes
  ago is forgotten.
- Data is end of day: IDX hides broker codes during trading.
- IPOT's foreign net matched IDX's estimate within 0.3 B on BBCA 2026-10-12
  to 16.

## IDX (idx.co.id)

- `GetStockSummary`'s `Volume`, `Value` and foreign figures are the regular
  board only: IPOT's regular-board total for BBCA on 2026-10-16 matches
  `Value`, and in a week of every stock no foreign figure exceeded regular
  volume. A non-regular share is therefore taken over regular plus
  non-regular value.
- Cloudflare accepts some curl-impersonate TLS profiles and rejects others,
  varying by path and over time (October 2026: only `curl_safari184` passed
  `GetStockSummary`). At times every profile gets `cf-mitigated: challenge`
  (seen 2026-11-05), which only a browser solves.
- The KSEI register was a PDF announcement through May 2026; from the
  2026-05-29 report it is an XLSX on the "Data Kepemilikan Saham" page.
- That page loads a JSON file list. Without a `year` parameter one response
  covers every year. Each item is `{Description, Prospectus, ListingDate}`;
  the as-of date is only in the description (`Pemegang Saham di Atas 1% per
  31 Agustus 2026`), which IDX pads with spaces and a newline.

## Stockbit

- The public symbol page needs no login. The JSON API
  (`exodus.stockbit.com`) answers 401 without a user's bearer token, so idx
  uses it only with the user's own session: see `docs/STOCKBIT.md`.
- `market_hour.status` seen 2026-10-23: `open` during trading, `break` from
  11:30 on a Friday, `close` after hours. In session the chart gained a point
  each minute and the last trade was within a minute of the clock.
- Order-book sizes on the page are shares (BBCA's best bid on 2026-10-23:
  1,357,500 on the page, 13,575 lots in the session API's book).
- CloudFront answers a static 403 to some user agents (`curl/`, `axios/`,
  `Go-http-client/`, empty) and does not fingerprint TLS.
- The terms call the data delayed at least 10 minutes and for personal,
  non-commercial use.
- A refused session never falls back to cache at any age: masking it made a
  tool's answer depend on which of its cache keys existed (one stale, the
  next `AUTHERROR`).
- Suspended and delisted listings (e.g. MABA, MYRX) return an empty chart and
  no last-trade time; both Stockbit parsers set typed `halt` (`suspended` or
  `delisted`) from Stockbit's listing status so `behind_session` never relies
  on the wording of `session_note`.
- Intraday charts include IDX's `08:58 WIB` pre-opening point before `09:00`
  regular trading; points are served verbatim.
- Index order books (`^JKSE`, `^JKLQ45`) carry fractional index levels and empty
  bid/offer ladders; `OrderBook` keeps two decimals for `^JK*` indices and whole
  rupiah for stocks.

## Verification and Nix layout

- Property-based testing runs in two tiers:
  - **Tier 1 (`proptest`, inside `nix flake check -L`):** fast deterministic
    suites in `crates/` with committed regression seeds under
    `crates/*/proptest-regressions/`. Guards parsers, normalization, ownership
    migrations, analysis math, and CLI formatting on every PR.
  - **Tier 2 (`ephyra`, opt-in via `nix develop .#verify`):** isolated crate
    under `verify/` (excluded from root `Cargo.toml` so `ephyra 0.0.1` never
    enters root `Cargo.lock` or `cargo package`). Run `ephyra test` and
    `ephyra check` inside `verify/` for coverage-guided generator verification;
    promote any bug uncovered there into a permanent Tier 1 regression test.
- `flake.nix` uses `flake-parts` (`nix/{packages,checks,devshells}.nix`) with
  `partitions.dev.extraInputsFlake = ./dev`, so dev-only flake inputs (such as
  `ephyra` in `dev/flake.nix`) stay in `dev/flake.lock` and never bloat
  downstream consumers' `flake.lock`.
