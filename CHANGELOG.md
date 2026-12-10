# Changelog

Notable changes to `idx` (idx-cli), `idx-mcp` and the `idx-core` library, newest
first. Versions follow [Semantic Versioning](https://semver.org); before 1.0, a
minor version (0.4.0, 0.5.0) adds features and a patch version (0.3.3) fixes
them. Each version's section is also its GitHub release notes.

Changes that are merged but not yet released live in
[`changes/unreleased/`](changes/unreleased/), one file per pull request, and are
folded in here at release time.

## [0.6.1] - 2026-12-10

Faster MCP and quote fetches, intraday Yahoo quote catch-up, JSON-by-default CLI output with `--table`, and cleaner MCP schemas and errors. `idx-mcp` reuses persistent HTTP clients and fetches `get_company`, `analyze_stock`, `compare_stocks`, and multi-ticker quotes in parallel, while IPOT outages back off up to 10 minutes with a single serialized probe. When MSN lags a session behind during trading, `stocks quote` and `get_quotes` catch up from Yahoo while preserving MSN's market cap, average volume, dividend yield, and 52-week bounds. MCP parameter errors now return structured `INVALIDINPUT` responses without redundant prefixes or Rust type names, tool schemas drop invalid `"default": null` annotations and tighten numeric bounds, ownership tools normalize `.JK` tickers and match multi-word investor queries in any order with ambiguity warnings, and stale-news, stale-screen, and dropped-bar warnings are sharper. The CLI now defaults to JSON in a terminal as well as when piped (use `--table` or `-o table` for tables; existing `output = "auto"` configs keep their behavior), and the documentation site adopts "the Board" design with per-release changelog pages.

### Bug Fixes

- `stocks news` and MCP `get_company` for an index (`IHSG`/`^JKSE`, `LQ45`) now fail with `UNSUPPORTED` ("indices do not have news") instead of `SYMBOLNOTFOUND`, matching the other five company sections so default `get_company` calls on an index no longer report `SYMBOLNOTFOUND`. (#127)
- `ownership_status` now measures `latest_age_days` from the WIB date, so it no longer reads a day short between 00:00 and 07:00 WIB. (#135)
- While IPOT stays down, idx waits longer between checks: 60 s, then 120 s, 300 s and 600 s at most, back to normal on IPOT's first answer. A check after a cooldown is a single request with no retry on a 5xx, and while one call checks, others answer `PROVIDERUNAVAILABLE` at once instead of each stalling 5 to 30 s. (#138)
- Ownership lookups (`get_shareholders`, `ownership ticker`, and `ownership flow`) now strip a `.JK` suffix and normalize case/whitespace like `ownership changes` and market tools, so `BBCA.JK` no longer fails with `SYMBOLNOTFOUND`. (#139)
- Yahoo history parsing now emits a warning naming the count and dropped dates whenever bars with missing OHLC fields are skipped (such as an index bar returning a null close), instead of only warning in verbose mode. Today's not-yet-traded empty bar stays verbose-only. (#139)
- `idx-mcp` tool schemas no longer emit `"default": null` on optional fields whose JSON Schema `type` does not allow `null`, keeping strict MCP clients happy. (#139)
- `idx-mcp --public` now rewrites tool and parameter descriptions for `get_quotes`, `get_broker_summary`, `analyze_bandar`, and `get_foreign_flow` (and narrows `get_foreign_flow.source` to `["ipot"]`) so public callers are not told about unavailable local/Stockbit features. (#139)
- The stale-news warning on `stocks news` and MCP `get_company` news now judges the news about the company itself: fresh general market news no longer hides company news that is weeks old. (#140)
- `idx-mcp` tool schemas for `screen_stocks.limit`, `get_foreign_flow.days`, `search_investors.limit`, and `get_ownership_changes.limit` now declare `minimum: 1` and their exact runtime `maximum` (`200`, `60`, `100`, and `300`) instead of `minimum: 0` with no upper bound. (#142)
- `idx-mcp` parameter deserialization `INVALIDINPUT` messages no longer repeat their prefix (`"invalid input: invalid arguments: ..."` now reads `"invalid input: ..."`). (#142)

### Improvements

- idx-mcp keeps one set of HTTP clients for its whole life instead of building them for every tool call, so calls reuse open connections and skip repeated TLS handshakes. MSN data comes from one client instead of eight. (#138)
- `get_company` fetches its sections and `analyze_stock` its analyses at the same time, and `stocks compare` and `compare_stocks` fetch up to four tickers at once. Output order, partial `errors`/`failures` and `warnings` are unchanged. (#138)
- `idx ownership search` and MCP `search_investors` match every word of the query in any order, so `SALIM ANTHONI` finds `ANTHONI SALIM`. Exact names, exact aliases and name prefixes still rank first, then the whole query in order, then the words in any order. Search operators such as `OR`, `-` and `*` are plain text. (#140)
- `idx ownership entity` and MCP `get_investor_holdings` still show the best match, but when a name matches several investors and is not a single exact name or alias match (including when multiple investors share an exact match), a warning names up to five others (`"thohir" matches more than one investor; these are the holdings of "GARIBALDI THOHIR". Others that match: "TRINUGRAHA THOHIR"...`). (#140)
- `screen_stocks` and `stocks screen` warn when every returned stock last traded over a week ago, naming the newest quote's date, since MSN's list is then out of date. (#140)
- New global `--table` flag prints human-readable tables (the same as `-o table`); it beats `IDX_OUTPUT` and `general.output`, and passing it with `-o`/`--output` is an argument error. (#141)
- `idx config init` no longer writes `output = "auto"` into a new config, so a fresh config follows the built-in JSON default. (#141)
- When MSN returns a behind-session quote (`behind_session: true`) for an unhalted IDX stock outside `--offline` mode, `idx` and `idx-mcp` now check Yahoo's cached quote and serve it (`source: "yahoo"`) whenever Yahoo has a strictly newer trade in the current session. On exchange holidays, non-traded stocks, or Yahoo errors, MSN's quote is kept unchanged. (#142)
- `stocks quote` and MCP `get_quotes` now preserve `market_cap`, `market_cap_currency`, `avg_volume`, `dividend_yield_pct`, and 52-week range bounds from MSN when Yahoo catches up on a lagging quote (filling any `None` fields Yahoo's chart endpoint omits). (#143)
- `stocks quote` and MCP `get_quotes` fetch up to four symbols at once on MSN and Yahoo (instead of sequentially), cutting cold multi-ticker quote latency while keeping input order and block/rate-limit short-circuiting unchanged. (#143)

### Output Changes

- `stocks news` and default `get_company` calls for an index (`IHSG`/`^JKSE`, `LQ45`) now return `UNSUPPORTED` instead of `SYMBOLNOTFOUND`. (#127)
- `idx-mcp --public` now omits `db_path` from `ownership_status` responses so the server's local database path is not exposed to public callers; non-public MCP and CLI output are unchanged. (#127)
- `ownership_status.latest_age_days` can be one day higher than before during the first seven hours of the WIB day, and `newer_release_expected` flips at the same WIB boundary. (#135)
- The `PROVIDERUNAVAILABLE` message during an IPOT cooldown now gives the current wait and the seconds left (`idx waits 120 s before asking IPOT again, 95 s left`), with `down N times in a row` once the wait has grown. While another call is checking IPOT it reads `idx is asking IPOT now whether it is back`. A single-try failure reads `on 1 try`. (#138)
- `idx-mcp` parameter deserialization errors (wrong type, missing required field, or unknown field) now return a structured `{error: true, code: "INVALIDINPUT", message}` error instead of plain text without `structuredContent`. (#139)
- `idx-mcp` tool schemas drop `"default": null` from optional non-nullable fields; `required` lists and accepted arguments are unchanged. (#139)
- `idx-mcp` and `idx` history calls now surface a `warnings` entry when Yahoo returns incomplete historical bars and drops them. (#139)
- The stale-news warning reads `the newest item about the company from MSN is from ...`. When MSN returns only general market news for a stock, `stocks news` and `get_company` now warn `MSN has no news about BBCA.JK itself: every item is general market news, the newest from ...`, however fresh that news is. (#140)
- MCP `get_investor_holdings` and `screen_stocks` can return the new warnings above in `warnings`; the response shapes are unchanged. The `search_investors` `query` and `get_investor_holdings` `entity` descriptions now say how names match. (#140)
- The CLI prints JSON by default in a terminal as well as when piped (it used to print tables in a terminal). Errors on stderr follow: a default terminal run now prints one JSON error object instead of `Error: ...` text. Use `--table`, `-o table`, `IDX_OUTPUT=table`, or `general.output = "table"` for tables. (#141)
- `auto` is still accepted by `-o`, `IDX_OUTPUT` and `general.output` and still means tables in a terminal and JSON when piped, so configs that pin `output = "auto"` (including those written by `idx config init` before this change) keep their behavior. (#141)
- The `-o, --output` help now reads `Output format [default: json; auto = table on a terminal, json when piped]`, and every command's help and the bash/zsh/fish completions list `--table`. (#141)
- `stocks quote` and MCP `get_quotes` with the default MSN provider may return `source: "yahoo"` with `behind_session: false` during trading hours when MSN lags a session behind Yahoo. (#142)
- `idx-mcp` input schemas tighten `minimum` to `1` and add `maximum` on `screen_stocks.limit`, `get_foreign_flow.days`, `search_investors.limit`, and `get_ownership_changes.limit`. (#142)
- `idx-mcp` `INVALIDINPUT` parameter deserialization messages drop the redundant `invalid arguments: ` prefix. (#142)
- `idx-mcp` `INVALIDINPUT` messages for bad integer arguments now read `expected a non-negative whole number` instead of exposing Rust type names (`expected usize`, `expected u8`, etc.). (#143)

### Docs

- The website has a new design, "the Board": a monospace price-board look in dark and light themes, its own header, search and sidebar in the docs, and a landing page with a quote board, an ASCII price chart and a command line that asks the public idx-mcp server. (#136)
- The MCP setup page documents the hosted server at `https://idx.rasyidanaf.com/mcp`: its 14 tools, the 60 requests a minute limit per IP, and how to add it to a client. (#136)
- The Claude Code setup command registers idx for all projects with `--scope user`, where it registered only the current directory. (#136)
- The exit code table, the agents page and the skill file say that exit `4` with `AUTHERROR` needs `idx stockbit login`, not a retry. (#136)
- The `ownership changes` examples no longer use release dates that have left the three-month snapshot. (#136)
- The changelog has a page per release: `/changelog/` is an index with one line per version, each release lives at `/changelog/X.Y.Z/`, and its breaking changes sit in an `Upgrading` block at the top. Pull requests are linked, and `/changelog.xml` is a release feed. (#137)
- New pages: [Upgrade](/start/upgrading/), [Troubleshooting](/start/troubleshooting/) with every error code, and [Host idx-mcp](/mcp/hosting/) for the HTTP transport, public mode and metrics. The output page lists all 17 error codes. (#137)
- The 404 page follows the site's error contract and suggests where to go. (#137)

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.6.0...v0.6.1

## [0.6.0] - 2026-12-08

Hosted MCP over HTTP, cleaner market data, and resilient fallbacks during upstream outages. `idx-mcp --transport http` serves stateless Streamable HTTP with `/healthz`, `/metrics`, per-IP rate limiting, in-flight deduplication, and `--public` hosted mode. Stockbit sign-in supports cookie-only accounts (both in-browser and via DevTools paste), `high-dividend` screens rank by trailing yield, KSEI ownership resolution merges punctuation/apostrophe/space name variants (schema v4) and adds `ownership changes --ticker`, and local `stocks flow` / `get_foreign_flow` falls back automatically to IDX with a shared 60-second IPOT outage cooldown. Two-tier property-based verification (`proptest` in `nix flake check` plus an isolated `ephyra` suite in `nix develop .#verify`) now guards parsers, ownership migrations, analysis, and CLI formatting. Agents and scripts should read **Output Changes** carefully: `--region` is removed from screens, financial statement scales and `debt_to_equity` units are normalized, earnings year-ago quarter fields are renamed, and refused Stockbit sessions no longer serve stale cache as success.

### New Features

- `high-dividend` screens carry each stock's trailing 12-month dividend yield, rank by it, and show it in a `DIV YIELD` table column. (#100)
- `idx-mcp --transport http` serves MCP over Streamable HTTP (stateless) at `/mcp`, with `/healthz` (`status`, `version`, `ownership_populated`, `latest_release`) on the same `--listen` address (default `127.0.0.1:8787`) and Prometheus `/metrics` only on a separate `--metrics-listen` address. Identical read-only calls in flight together run once and share the answer, which is reused for up to 5 seconds; `--max-concurrent` caps calls running at once (default 4 over stdio, 16 over HTTP), and SIGINT or SIGTERM drains it gracefully. (#114)
- `idx-mcp --public` is hosted mode for a shared server: it withholds `ownership_sync` and every Stockbit tool (`stockbit_login`, `stockbit_status`, `get_orderbook`, `get_intraday`, `get_corporate_actions`, `get_corporate_calendar`, `get_shareholder_movements`), refuses to start with the `stockbit` provider or history provider (`CONFIGERROR`), answers `get_foreign_flow` with `source: "idx"` with `UNSUPPORTED`, and gives agents instructions that never mention Stockbit or the CLI. It cannot be combined with `--allow-sync`. (#114)
- Over HTTP, `--rate-limit-per-min` caps each client IP and answers `429 Too Many Requests` with `Retry-After`; `--trust-cf-ip` takes the client IP from Cloudflare's `CF-Connecting-IP`, and `--allowed-host` names the public host names the server accepts. (#114)

### Bug Fixes

- Screens no longer return other exchanges' stocks relabelled as IDX tickers with `.JK`: the `us`, `sg`, `hk` and `jp` regions are removed, since idx-cli takes IDX tickers. (#97)
- `large-cap` and `high-volume` screens rank every IDX-listed stock, so `large-cap` on IDX starts at BBCA, BBRI and BREN instead of the largest names among recent top performers. (#98)
- A screen MSN answers with no stocks, such as `low-pe` on IDX, returns an empty result instead of failing with `PARSEERROR`, and the table says `No stocks matched this screen.` (#100)
- `52w-high` and `52w-low` return only stocks in the top or bottom 5% of their 52-week range, drawn from every listed stock, instead of MSN's list, where most rows were far from either end. (#100)
- A failed fetch no longer answers with a cached order book, quote, intraday chart or screener result older than 15 minutes, so `get_orderbook` and `stocks orderbook` can no longer pass off a book from weeks ago as today's; price history and technical reports fall back to cache up to 3 days old, corporate actions and shareholder movements up to 7 days, and profiles and financials at any age. (#99)
- Stockbit tools give the same answer to a refused session whatever happens to be cached: `get_orderbook`, `get_corporate_actions`, `get_corporate_calendar` and `get_shareholder_movements` (and their CLI commands) always fail with `AUTHERROR` instead of sometimes serving stale cache, which also ends the stale `data: []` calendar. (#99)
- `stocks financials` and the MCP `get_company` financials section no longer mix scales inside one statement: amounts MSN sends in millions (such as `netInterestIncome`, `netSales` and `incomeTaxTotal`) are now whole currency units like the rest, and statements cached by an earlier version are fetched again rather than served, even with `--offline`. (#101)
- `fullTimeEmployees` and `numberOfCommonShareholders` are plain counts and `tangibleBookValuePerShareCommonEq` is currency per share, instead of a million times too large. (#101)
- `stocks financials` and the MCP `get_company` financials section show the most recent period MSN has, such as 2026 Q3, instead of the first one it lists, which was often two quarters old; when a fourth quarter and a full year end the same day, the quarter is shown. (#101)
- `ownership entity` and `get_investor_holdings` report an unknown investor as not found instead of a parse error, and so do `ownership graph` for an unknown root and `ownership resolve merge` for an unknown entity id. (#102)
- An index such as `^JKSE` keeps its own name in quotes, intraday, technical reports and errors instead of gaining an exchange suffix (`^JKSE.JK`); `^JKSE.JK` typed by hand still names the index. (#102)
- Weekly and monthly history no longer ends with a stray bar dated today that holds only today's session: Yahoo's live row is folded into its week or month, so every bar is dated by its Monday or the 1st and the last one counts the whole period so far. (#102)
- `stocks technical` and `analyze_stock` no longer count the zero-volume bars Yahoo adds for days a stock did not trade as sessions, so a suspended stock such as TRUK reads as of its last trade instead of the latest session, and its RSI, moving averages and MACD stop flattening toward the stale close; `--history-provider msn`, whose candles carry no volume, is unaffected. (#103)
- `stocks earnings` and `get_company` no longer fail with a parse error for stocks MSN has no earnings coverage for, such as FUTR or SAGE; they show an empty earnings report, and the table prints "No earnings data available for this stock." (#104)
- Ownership HHI (`ownership ticker`, `ownership concentration`, `get_shareholders`) sums the holders' squared shares before scaling, where it truncated each holder's term and understated concentration by up to a point per holder; GOTO reads 222, not 214. (#105)
- `stocks bandar` and `analyze_bandar` no longer report a tier's share of one investor side's buying or selling above 100%: on a rounded summary the top brokers' rounded values can sum past the side's rounded total (BBCA foreign on 2026-10-16, top 10 sellers: 100.10%), and the share is now capped at 100%. (#106)
- After an upgrade, idx no longer serves answers cached by the previous version, offline or as a stale fallback. The older parser could have read the same response differently: shareholder movements cached as `other` before `stock_option` existed, for example. (#108)
- Every HTTP request now has an overall timeout. Ownership report downloads from non-IDX hosts (`ownership import --fetch`, investor PDF/XLSX) had none and could hang forever; they now give up after 10 minutes. Bing discovery requests give up after 30 seconds. (#108)
- Quotes, `stocks technical` and history for non-IDX indices such as `^GSPC` or `^N225` no longer run on the IDX clock: only `.JK` stocks and `^JK` indices get `behind_session` and partial-bar marks from IDX trading days. (#108)
- `stocks intraday` and a Stockbit `stocks quote` set `behind_session` for a suspended or delisted listing, `stocks intraday` also sets it when the chart has no trades and no last-trade time, and the table notes such a quote under it. A suspended stock such as MABA no longer reads as the current session. (#109)
- `stocks orderbook` and `get_orderbook` for IDX indices (`IHSG`/`^JKSE`, `LQ45`/`^JKLQ45`) keep two decimals on `price`, `change`, `prev_close`, `open`, `high` and `low` instead of rounding them to whole integers. (#112)
- `behind_session` on quotes, intraday and screener rows now advances at IDX market open (`09:00 WIB` on weekdays) instead of waiting for `16:15 WIB` close, so Friday's close served by a lagging provider during Monday's live session is flagged `behind_session: true`. (#112)
- `stocks quote`, `get_quotes`, `compare_stocks` and `analyze_bandar` deduplicate symbols after resolution, so aliases such as `["IHSG", "^JKSE"]` or `["BBCA", "BBCA.JK"]` return one entry instead of duplicates. (#112)
- `stocks technical` and `analyze_stock` leave out today's unfinished IDX bar until the `16:15 WIB` close (cache bucket `technical-v3`), so intraday partial volume no longer skews `volume.ratio20`, RSI, or MACD during trading hours. (#117)
- Yahoo quotes for index symbols (`^JKSE`, `^JKLQ45`) report `null` instead of `0` when Yahoo omits index volume or average volume. (#117)
- Ranked stock screens place quotes last traded over seven days ago after recent behind-session rows, so dormant/suspended stocks such as TRUK no longer outrank yesterday's active movers. (#117)
- The `stocks financials` table shows each line item in its own unit, in a new `UNIT` column: amounts in the statement's currency (IDR, or USD for reporters such as ADRO), EPS, DPS and book value per share with their decimals (`127.6555 IDR/share`, `0.0072 USD/share`), headcount and share counts as plain counts, margins and tax rate as percents (`59.5%`), and current, quick and debt-to-equity ratios with their decimals (`0.8097`), instead of truncating every value to a whole number under `VALUE (IDR)`; JSON and MCP output are unchanged.
- Stockbit's index codes `IHSG` and `LQ45` name the index everywhere a symbol is taken: `stocks quote IHSG`, `stocks history IHSG` and the `get_quotes` and `get_price_history` tools answer for `^JKSE` instead of failing with `SYMBOLNOTFOUND` for `IHSG.JK`, and `stocks intraday IHSG` labels its quote `^JKSE`.
- Index levels keep their decimals: `^JKSE` quotes and history read `5387.24` instead of rounding to whole rupiah, as does the index quote from Stockbit's page in `stocks intraday` and `get_intraday`.
- Yahoo quotes report Yahoo's own day change percentage, such as `-0.528`, instead of a float worked back through the previous close (`-0.5279999999999896`).
- Prices outside IDX keep their decimals: Yahoo quotes, history and technical reports for symbols such as `D05.SI` show `66.65` SGD instead of rounding to whole units, which turned sub-dollar stocks into a price of `0`.
- `large-cap` screens rank rupiah market caps only; a stock whose market cap MSN states in another currency is left out of that ranking, with a warning saying how many and which currencies.
- `stocks quote` and `get_quotes` return the quotes they could fetch when some tickers fail, as `stocks compare` and `compare_stocks` do, instead of failing the whole call on the first unknown ticker; the call fails only when every ticker fails or the provider refuses this client.
- An earnings report that MSN sends without a year-ago figure shows `null` for it instead of `0`.
- Earnings `eps_last_year` and `revenue_last_year` read as full-year figures but were the actuals of the same quarter a year before the next quarter to report (Q4 2025's while Q4 2026 is next). They are renamed for what they are, and the `get_company` description points to the `history` rows whose `period_type` is a year for full-year actuals.
- `idx stockbit login` and the MCP `stockbit_login` tool sign in again with Stockbit accounts that keep their session in HttpOnly cookies (Stockbit's "cookie-only" mode, now the default for every sign-in), where `credentialStorage` holds no tokens and every way in failed: idx's browser window reads the `sb_social_access_token` and `sb_social_refresh_token` cookies from its own profile, still takes the tokens from `credentialStorage` for accounts that keep them there, and deletes exactly the cookies it took once the session is stored.
- A Stockbit refresh that the CDN blocks with an HTML 403 is `UPSTREAMBLOCKED` and keeps the stored session, where it was `AUTHERROR` ("rejected the refresh token") and a pasted session was discarded as refused.
- `get_orderbook` and `get_intraday` declare the limits they enforce: `depth` is 1 to 50 and `tail` 1 to 400 in the input schema, where it said `minimum: 0` with no maximum, so clients that validate against the schema sent values the tool then refused.
- Shareholder movements read Stockbit's management and employee option exercises (`MESOP_OPTION`, seen on GOTO and ERAA) as `stock_option`, part of the `corporate-action` filter, where they showed as `other` (cache bucket `stockbit-movements-v2`, so rows cached before the upgrade are read again).
- `idx stockbit status` and the MCP `stockbit_status` tool no longer report a Stockbit session whose access and refresh tokens have both expired as logged in; the table says `no (session expired)` and tells you to run `idx stockbit login` again. A session with an expired access token but a live refresh token still counts as logged in.
- idx-mcp tells agents to call the `stockbit_login` tool, rather than to run `idx stockbit login`, when a Stockbit session is missing, expired or refused.
- `ownership import` of an XLSX register no longer rejects a sole holder whose `PERCENTAGE` cell Excel stores as `100.00000000000001`; percentages are rounded to basis points before the 0–100% check.
- After an upgrade, a cache entry written by another idx version, such as one from before 0.6.0 that records none, is a quiet miss: the `... was cached by idx "" (schema 1), treating as miss` line no longer prints at default verbosity, and with `-v` it says `an older version of idx` instead of `idx ""`. `--offline` still leaves such entries untouched, and the next online fetch replaces them. (#115)
- `idx-mcp --transport http` lets tool calls in flight finish, for up to 30 seconds, when it gets SIGINT or SIGTERM, where it answered them with HTTP 500. (#115)
- `stocks bandar` and `analyze_bandar` over several tickers fail fast when IPOT is down: the first ticker that gets `PROVIDERUNAVAILABLE`, `RATELIMITED`, `UPSTREAMBLOCKED` or `CLOUDFLARECHALLENGE` stops the screen, and the remaining tickers are listed as failures with that error without being requested, where six tickers could each wait out retries and run past 5 minutes. IPOT HTTP 5xx answers are tried twice instead of five times; spurious nginx 404s are still tried five times. (#116)
- IPOT errors from `stocks flow` and `get_foreign_flow` no longer say `ipot broker summary: timeout: global`: they name `IPOT (indopremier.com)` and say `request timed out` or which HTTP status the server answered. (#116)
- Ownership investors whose KSEI name varies only in punctuation or a trailing `PT`/`TBK`/`PERSERO`/`PTE`/`LTD` suffix (such as `DRS. LO KHENG HONG` vs `DRS LO KHENG HONG`, `AGUNG ALAM ANUGRAH, PT`, or `INTRACO PENTA .`) now resolve to one entity, and existing databases merge split entities on next open so `ownership changes` and `get_ownership_changes` no longer report false exits and re-entries. (#118)
- `ownership search`, `ownership entity`, `search_investors` and `get_investor_holdings` ignore punctuation differences and prefer entities with holdings in the latest release when matches tie. (#118)
- Weekly and monthly history from Yahoo starts on a whole week (Monday 00:00 WIB) or month (1st 00:00 WIB) instead of clipping the leading bar to the range start (`--period 5d --interval 1wk` now gives the full week's open and volume rather than a partial week, and `1y` monthly no longer drops its first month). (#119)
- `ownership changes` and `get_ownership_changes` no longer report false exit/re-entry pairs when two KSEI releases differ only by an apostrophe (`MOHAMAD AS'AD`) or an inner space (`AJB BUMI PUTERA 1912`, `SUMBER ARUS MULIA`, `BUDIMAN TJAHYADI KARTA`): apostrophes are stripped in canonical names (schema v3, migrated automatically on open) and unambiguous per-ticker space-variant exits/entries are paired into one change (or dropped when unchanged). (#121)
- Investors that KSEI respells only by an inner space on the same ticker between releases (such as `AJB BUMI PUTERA 1912` → `AJB BUMIPUTERA 1912`) are now merged into one entity in the ownership database (schema v4, migrated on write-access open and on future imports), so `ownership search`, `ownership entity`, `search_investors` and `get_investor_holdings` resolve either spelling to the investor's current holdings. (#123)
- Investor names with an apostrophe after a web address (`FOO.COM'S`) or nested empty parentheses now normalize idempotently across repeated passes, so they no longer split into separate holders. (#125)
- Fundamental reports treat non-finite or overflowing provider ratios as missing (`no data`) instead of `contracting` growth or `highly leveraged` debt. (#125)
- IPOT broker summaries treat negative broker lots, values, averages, and totals as missing, and IDX foreign flow treats negative or overflowing figures as missing instead of saturating to `i64::MAX`. (#125)
- CLI tables print counts above `i64::MAX` cleanly instead of wrapping to `-1`, print very large financial-statement values without capping, and print `-` instead of `0` for `NaN` amounts. (#125)

### Improvements

- `stocks screen --help` and the `screen_stocks` description say what each filter ranks, and that `low-pe` carries no P/E figures. (#100)
- A pasted Stockbit session can be a request to `exodus.api.stockbit.com` copied from DevTools as cURL (bash or cmd) or PowerShell, its `Cookie` header, a `name=value; ...` cookie list, or the `sb_social_refresh_token` value, as well as `credentialStorage` or a refresh token; idx keeps only the two tokens and drops every other cookie. This works on the sign-in page, in the terminal (a multi-line paste is read as one) and on stdin.
- For a cookie-only account the sign-in page's bookmarklet returns to the page, which shows how to copy the session from DevTools; the page, `idx stockbit login --help` and the docs say to sign in from a separate browser profile or private window and to close it without logging out, since idx's first refresh retires the session that browser holds.
- A paste that is not a session says what was expected without repeating it: a cookie-only `credentialStorage`, or cookies without Stockbit's session cookies, each get their own message.
- `idx-mcp --transport http` warns on stderr when `--listen` is not a loopback address and `--public` is not given: anyone who can reach it gets the Stockbit session tools, and `ownership_sync` with `--allow-sync`. (#115)
- idx-mcp's `/healthz` reads the ownership database at most every 5 seconds, so a flood of health checks cannot tie up its blocking threads. (#115)
- `idx ownership changes --ticker <SYMBOL>` filters the diff to a single ticker, matching MCP `get_ownership_changes`. (#121)
- `idx stocks flow` without `--source` now falls back automatically to IDX's trading summary when IPOT is down (warning on stderr and reporting `source: idx`); `--source ipot` and `--offline` never fall back. `stocks broker` and `stocks bandar` help now notes that IPOT is their only source while `stocks flow` and `stocks orderbook` keep working during an IPOT outage. (#122)
- After IPOT fails with an upstream-wide outage (5xx, timeout or rate limit), `stocks broker`, `stocks bandar` and `stocks flow` remember the outage in the cache for 60 seconds (across commands too), failing fast or falling back to IDX without re-probing IPOT; `--no-cache` bypasses the pause and clears it on recovery, and IPOT's HTTP timeout drops from 20 s to 10 s. (#124)
- `idx --offline stocks flow` without `--source` serves cached IDX trading summary sessions (with a warning and `source: idx`) when no IPOT sessions are cached; `--offline --source ipot` still fails with `CACHEMISS`. (#124)

### Output Changes

- **Breaking:** `stocks screen` no longer takes `--region` and `screen_stocks` no longer takes `region`; screens cover IDX only, `--region` is an `INVALIDINPUT` error, and `screen_stocks` answers an unknown argument such as `region` with an error result instead of ignoring it. (#97)
- Ranked screens list rows with `behind_session: true` after every current row. (#98)
- `high-dividend` rows add `dividend_yield_pct` (percent, e.g. `6.6076`), absent from every other screen and from quotes. (#100)
- An empty screen is `[]` in JSON and `{"data": []}` in `screen_stocks`, where it was a `PARSEERROR`. (#100)
- **Breaking:** With a refused Stockbit session, Stockbit-backed results that used to come back as `stale: true` successes are now `AUTHERROR` errors (exit 4, an MCP error result), and a fetch failure with only an over-age cache entry is now the fetch's own error (for example `HTTP` or `PROVIDERUNAVAILABLE`). (#99)
- The stale-cache warning names when the served entry was fetched: `network failed (...), serving stale cache for BBCA.JK fetched <RFC 3339 time>`. (#99)
- **Breaking:** in financial statement `values`, the fields MSN sends in millions (`netInterestIncome`, `totalInterestExpense`, `netIncomeAfterTaxes`, `normalizedIncomeBeforeTaxes`, `normalizedIncomeAfterTaxes`, `normalizedEBIT`, `netSales`, `netPremiumsEarned`, `incomeInclExtraBeforeDistributions`, `incomeTaxTotal`, `currentTaxTotal`, receivable and inventory sub-lines, and the other income statement supplementals) are a million times larger, and `fullTimeEmployees`, `numberOfCommonShareholders` and `tangibleBookValuePerShareCommonEq` are a million times smaller. (#101)
- **Breaking:** the income statement no longer carries `minorityInterest`, which MSN fills with diluted EPS; the balance sheet's `minorityInterest` is unchanged, and fields MSN adds later are withheld until their scale is declared. (#101)
- An unknown investor (`ownership entity`, `get_investor_holdings`), graph root or merge id now fails with `SYMBOLNOTFOUND` and exit code 3 instead of `PARSEERROR` and exit code 1; a known ticker with no holders (for the chosen `--source`) fails with `NOMARKETDATA` and exit code 3 instead of `PARSEERROR`. (#102)
- The `symbol` of an index in JSON and MCP results (`quote.symbol` from `get_intraday`, `symbol` in technical reports and `compare_stocks` failures) is `^JKSE`, not `^JKSE.JK`; a broker summary or foreign flow asked of an index fails at once with `UNSUPPORTED` instead of timing out upstream. (#102)
- History bars of IDX stocks and indices whose day, week or month has not closed yet carry `"partial": true` in JSON, `get_price_history` and JSONL, and `(partial)` beside the date in the table; closed bars have no `partial` field. (#102)
- The technical report's `as_of`, `current_price`, `volume.current` and every indicator (`stocks technical -o json`, the `technical` section of `analyze_stock`) are computed over traded sessions only: for a stock that did not trade on the latest sessions, `as_of` is its last trade date and `volume.current` that day's volume, where they were the latest padded date and `0`. `stocks history` and `get_price_history` still return Yahoo's bars as served. (#103)
- The technical report adds `behind_session` (`stocks technical -o json`, `analyze_stock`), true when `as_of` is before the latest IDX session, as quotes and screener rows define it; the table notes such a report. (#103)
- `stocks earnings -o json` for a stock without MSN earnings coverage exits 0 with `{"symbol", "eps_year_ago_quarter": null, "revenue_year_ago_quarter": null, "forecast": [], "history": []}` where it exited 1 with a `PARSEERROR`; `get_company` returns that report under `earnings` instead of listing the section under `errors`, and fails no longer when `earnings` is the only section requested. (#104)
- Ownership `concentration.hhi` is up to one point per holder higher than before for the same release, so HHI-sorted `ownership concentration` results can reorder. (#105)
- `buy_share_bps` and `sell_share_bps` in `stocks bandar -o json` and `analyze_bandar` tiers are at most `10000`, and a tier's `imbalance_bps` (and the headline `imbalance_bps` and `signal` drawn from it) weighs the capped shares, so it moves toward zero where a share was capped (BBCA foreign, 2026-10-16, top 10: `-189` becomes `-179`); `buy_value`, `sell_value` and `imbalance_value` keep the brokers' own sums, and `method` stays `top_concentration_v1`. (#106)
- `behind_session` is now `false`, and the last bar is no longer marked `partial` by IDX trading days, for non-IDX `^` indices. (#108)
- `stocks intraday -o json`, `get_intraday`, and a Stockbit `stocks quote` / `get_quotes`: `behind_session` is true for a suspended or delisted listing, and for an intraday whose `points` are empty and whose `as_of` is null. It stays false for a trading listing that has not traded yet this session. (#109)
- Stockbit quotes (`stocks quote`, `stocks intraday`, `get_quotes`, `get_intraday`) and order books (`stocks orderbook`, `get_orderbook`) carry `halt`, `suspended` or `delisted`, when Stockbit lists the stock so; it is absent otherwise. (#109)
- `stocks orderbook -o json` and `get_orderbook` return two-decimal JSON numbers for `price`, `change`, `prev_close`, `open`, `high` and `low` on IDX indices (`^JKSE`, `^JKLQ45`); stock prices remain integers. (#112)
- `behind_session` on IDX quotes, intraday and screener rows is now `true` during trading hours (`09:00–16:15 WIB`) when `as_of` is from a prior trading day. (#112)
- `stocks technical -o json` and `analyze_stock` exclude today's unclosed IDX session bar before `16:15 WIB` (when completed bars exist), so `as_of` and indicators reflect completed sessions. (#117)
- Yahoo index quotes (`stocks quote`, `get_quotes`) serialize `volume` and `avg_volume` as `null` instead of `0` when Yahoo reports `0`. (#117)
- `stocks screen` and `screen_stocks` rank rows in three tiers: current session, recent behind-session (within 7 days), and stale (over 7 days old). (#117)
- `price`, `change`, `prev_close`, `week52_high`, `week52_low` and OHLC `open`/`high`/`low`/`close` for an index (`^JKSE`, `^JKLQ45`) are JSON numbers with two decimals, from Yahoo and from Stockbit's public page (`stocks intraday`, `get_intraday`); stock prices in rupiah stay integers.
- `IHSG` and `LQ45` (also with `.JK`) resolve to `^JKSE` and `^JKLQ45`, so results carry `"symbol": "^JKSE"` where `get_intraday` and `stocks intraday` said `IHSG.JK`, and quotes and history for them succeed where they returned `SYMBOLNOTFOUND`.
- Yahoo quotes' `change_pct` is Yahoo's `regularMarketChangePercent` when Yahoo sends one, so it can differ from the percentage of `change` over `prev_close` in the last decimals.
- `price`, `change`, `prev_close`, `week52_high`, `week52_low`, `bid`, `offer`, OHLC `open`/`high`/`low`/`close` and the technical report's `current_price` are JSON numbers with up to four decimals for non-IDR symbols; IDR values stay integers, so IDX output is unchanged.
- Quotes for non-IDR symbols add `currency` (ISO 4217, such as `SGD` or `USD`); it is absent for IDR.
- Screen rows add `market_cap_currency` when MSN states the market cap in another currency than the price, such as `USD`; a market cap MSN states in no currency is `null` instead of a number of unknown unit.
- `large-cap` rows no longer include stocks whose market cap is in a currency other than rupiah, and the screen warns about them (`warnings` in `screen_stocks`, stderr in the CLI).
- `get_quotes` adds `failures`, the tickers that failed as `{error, code, message, symbol}` in input order (`[]` when none), the shape `compare_stocks` and `analyze_bandar` use; a call with some unknown tickers now succeeds where it was a `SYMBOLNOTFOUND` error.
- `stocks quote` with some unknown tickers exits 0 with the other quotes on stdout and a `failed to quote <symbol>` warning per failed ticker on stderr, where it exited non-zero with nothing on stdout.
- **Breaking:** earnings `eps_last_year` and `revenue_last_year` (`stocks earnings -o json`, `get_company`) are renamed `eps_year_ago_quarter` and `revenue_year_ago_quarter`, and are `null` when MSN has no value, where they were `0.0`.
- `stockbit_login`'s `next` for a sign-in page says to paste what the page asks for into the page, never into the chat, and never to ask for the cookie or a copied request; its tool description says the page takes the session from a bookmarklet or a copied request or cookie.
- `INVALIDINPUT` messages for a refused paste (`stockbit login` on stdin or in the terminal, the sign-in page) are new; the code is unchanged.
- A refresh blocked by Stockbit's CDN is `UPSTREAMBLOCKED` (exit `4`) where it was `AUTHERROR`; for idx-mcp that also means a blocked refresh no longer reads as a refused session.
- `get_shareholder_movements` / `ownership movements`: `action` can be `stock_option`; rows that read `other` before now read `stock_option`.
- The `get_orderbook` `depth` and `get_intraday` `tail` input schemas are `integer` with `minimum: 1` and a `maximum` (50, 400) instead of a nullable `uint` from 0.
- `stockbit status` JSON and `stockbit_status` now set `logged_in` only while a token is unexpired, and add `expired: true` when a stored or seeded session has no unexpired token; `expired` is absent otherwise.
- `stockbit_status` adds `next` when there is no usable session and no sign-in is waiting, saying to call `stockbit_login`.
- idx-mcp `AUTHERROR` messages and `warnings` about the Stockbit session say `call stockbit_login` where the CLI says ``run `idx stockbit login` ``; the CLI's messages and error codes are unchanged.
- With `idx-mcp --public`, `get_foreign_flow` with `source: "idx"` is an `UNSUPPORTED` error result; over HTTP with `--rate-limit-per-min`, a client over its limit gets HTTP `429` with `Retry-After` and a `{"error": true, "code": "RATELIMITED", "message"}` body instead of a JSON-RPC reply. (#114)
- The `get_quotes` description says a quote read with a Stockbit login has `as_of: null`, since Stockbit's order book carries no trade time, and that only `halt` sets its `behind_session`. (#115)
- An IPOT timeout or HTTP 5xx (`stocks broker`, `stocks bandar`, `stocks flow`, `get_broker_summary`, `analyze_bandar`, `get_foreign_flow`) is `PROVIDERUNAVAILABLE` where it was `HTTP`; the exit code stays `4`. The message adds the detail after `provider unavailable`, for example `provider unavailable: IPOT (indopremier.com) answered HTTP 502 on 2 tries; its server is down, try again later`, and `provider unavailable` without a detail is unchanged. (#116)
- `ownership flow -o json` with no Bing institutional flow data prints an empty flow object (`{"period":null,"top_buyers":[],"top_sellers":[],"new_positions":[],"exited":[]}`) instead of bare `null`; canonical investor names drop trailing `PT`/`TBK` and replace periods with spaces (`IR T PERMADI RACHMAT`), except in web addresses such as `BUKALAPAK.COM`. (#118)
- Stockbit quotes with a login report `market_status: "break"` during IDX's midday break (matching Stockbit's public page and `intraday`, where they reported `"close"`), while still hiding bid/offer outside trading sessions; `OrderBook.market_status` keeps Stockbit's state verbatim. (#119)
- `stocks news` and `get_company` (`news`) warn when MSN's newest article is more than 14 days old, and an empty `low-pe` screen warns that MSN's list currently has no IDX entries. (#119)
- **Breaking:** `stocks risk`, `stocks fundamental`, `stocks compare`, `analyze_stock` and `compare_stocks` now report `risk.debt_to_equity` as a decimal ratio like `roa` and `roe` (e.g. BBCA `0.005967` instead of `0.5967`, cache buckets `risk-v2` and `fundamental-v2`), with the percentage in a new `debt_to_equity_pct` field (`0.6`); the risk table prints Debt/Equity as a percentage (`0.60%`) instead of a bare number. (#120)
- Fundamentals and company sections for an index (`IHSG`/`^JKSE`, `LQ45`) fail immediately with `UNSUPPORTED` ("indices do not have fundamentals", "…profiles", "…financial statements", "…earnings", "…sentiment", "…insights") instead of `SYMBOLNOTFOUND`; `analyze_stock` still returns the index's technical report. (#120)
- `idx-core` and MCP error messages no longer name CLI flags: inverted date ranges say `from date X is after to date Y`, bandar scope says `needs board all`, and provider hints name `IDX_PROVIDER` / `IDX_HISTORY_PROVIDER` instead of `--provider` / `--history-provider`. (#120)
- `get_ownership_changes` accepts tickers with a `.JK` suffix (e.g. `bbca.jk`), and `ownership changes` / `get_ownership_changes` fold exit/entry pairs whose names differ only by an apostrophe or inner space. (#121)
- MCP `get_foreign_flow` with `source` omitted falls back to `idx` on a local server when IPOT is down (reporting `source: "idx"` and a `warnings` entry); `--public` servers and explicit `source: "ipot"` still return `PROVIDERUNAVAILABLE`. `get_foreign_flow`, `get_broker_summary` and `analyze_bandar` descriptions note this fallback and what still works during an IPOT outage. (#122)
- Inverted date ranges now return the same `INVALIDINPUT` wording (`from date X is after to date Y`) across `broker`, `bandar`, `flow`, `calendar`, `movements`, and `ownership changes` (CLI and MCP). (#122)
- `idx ownership changes --ticker <SYMBOL>` and MCP `get_ownership_changes` now fail with `SYMBOLNOTFOUND` (exit `3`) when `ticker` is unknown, while a known ticker with no changes still returns `[]`. (#123)
- MCP `get_foreign_flow`, `get_broker_summary` and `analyze_bandar` skip re-probing IPOT for 60 seconds after an outage, answering `PROVIDERUNAVAILABLE` immediately with `(N s ago; idx waits 60 s before asking IPOT again)` (or falling back to `idx` immediately for `get_foreign_flow` on a local server). (#124)
- IDX `GetStockSummary` figures that are negative or overflow `i64` now serialize as `null` in flow JSON and MCP results instead of negative values or `i64::MAX`. (#125)
- Negative IPOT broker lots, values, averages, and footer totals now serialize as `null` in broker summary and bandar JSON/MCP results (while `foreign_net_value` stays signed). (#125)
- Fundamental ratios whose percentage is non-finite now serialize as `null` (together with their `*_pct` twins) instead of producing `inf` or misclassified growth/debt labels. (#125)

### Docs

- The Stockbit page covers cookie-only accounts: copying the session from DevTools, the separate-window advice, and Stockbit's coming official OAuth sign-in.
- `get_shareholder_movements` lists every `action` and says `price` is as disclosed: option exercises and employee-plan transfers can read the exercise or par price (GOTO's 2). The Stockbit page says a logged-in `--provider stockbit` quote has no `as_of`.
- The website has a [changelog page](https://idx.rasyidanaf.com/changelog/), generated from `CHANGELOG.md`. (#113)
- `docs/ARCHITECTURE.md` documents the two-tier property-testing setup (`proptest` + `verify/` `ephyra` crate) and the modular `flake-parts` + `dev/flake.nix` partition layout. (#126)

### Testing

- Property tests (`proptest`) now cover investor-name normalization idempotence/equivalence, Indonesian number and percentage round-trips, KSEI ownership change conservation and v1→v4 migration equivalence, fundamental/technical/bandar analysis invariants, IPOT HTML and IDX JSON fixture mutation, and CLI formatting (`table`, `text`, JSONL). (#125)
- Added an isolated Tier 2 property-based verification crate (`verify/`) using `ephyra` (`nix develop .#verify`), with 23 property tests and 14 metric-instrumented generators across investor names, ownership DB migrations, analysis, and upstream parsers. (#126)

### Notes

- Lints now forbid building an HTTP agent outside `idx-core`'s `http` module and `unwrap()` outside tests. (#108)
- idx-mcp stays a stdio server unless started with `--transport http`; stdio tool definitions and instructions are unchanged, and the HTTP-only flags are refused without it. (#114)
- **Breaking** for `idx-core` library users: `IdxError::ProviderUnavailable` carries an optional detail, `ProviderUnavailable(Option<String>)`, and `IdxError::is_upstream_wide()` names the errors that stop a multi-ticker screen. (#116)
- Modularized the Nix flake with `flake-parts` (replacing `flake-utils` in `flake.nix`, split across `nix/{packages,checks,devshells}.nix`) and a `partitions.dev` flake (`dev/flake.nix`), keeping dev-only inputs (`ephyra`) out of the root `flake.lock` for downstream consumers. (#126)

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.5.2...v0.6.0

## [0.5.2] - 2026-12-03

Running idx on a server you reach from a phone or another machine. The Stockbit sign-in page can be published at your own address (Tailscale Serve, a Cloudflare Tunnel, any reverse proxy) with `stockbit.login_url`, or you can paste the session cookie in the terminal, so a remote sign-in needs no `ssh -L` forward. Over MCP, `ownership_status` says when the KSEI data is a release behind and what to do about it. Warrants, rights and index tickers (`^JKSE`) now work in more commands, and several ownership imports that stored wrong rows now fail or read them correctly. Agents and scripts should read **Output Changes**: `forward` can be absent from a page sign-in, and `ownership movements` answers `SYMBOLNOTFOUND` for an unknown symbol.

### Security

- The Stockbit sign-in page takes its per-run secret from the operating system's random source and refuses a session posted from another website, so a page another site opened in your browser cannot push its own Stockbit account into idx. (#94)

### New Features

- `stockbit.login_url` (`IDX_STOCKBIT_LOGIN_URL`) names the address you publish the Stockbit sign-in page at (Tailscale Serve, a Cloudflare Tunnel, any reverse proxy), and `idx stockbit login` and `stockbit_login` then hand out a link under it, so a sign-in on a server no longer needs an `ssh -L` forward. (#94)
- `stockbit.login_listen` (`IDX_STOCKBIT_LOGIN_LISTEN`) sets where that page listens, 127.0.0.1:7878 by default; idx warns when it listens beyond the machine. (#94)
- `ownership_status` says how old the latest KSEI release is and whether a newer one is expected, with the step to take, so an agent knows when to call `ownership_sync` or to tell you to run `idx ownership sync`. (#94)
- `idx stockbit login` takes the `credentialStorage` cookie pasted in the terminal while its local page waits, so signing in from a remote terminal needs no port forward.

### Bug Fixes

- `ownership import` of a KSEI archive (`.txt` or `.zip`) fails on a row that has no `Code` or a holding larger than its `Sec. Num`, naming the row, where it imported a holding with a blank ticker, an ownership above 100%, or 0% when the share count was too large to compute. (#93)
- `ownership import` of a KSEI holder-register PDF with spaced headers (the layout of the last PDF registers, before IDX moved to XLSX) reads the investor classification (`Corporate`, `Individual`, ...) as the investor type, where it left the type empty and stored the classification as the nationality or appended it to the investor's name (`GARIBALDI THOHIR Individual`). Re-import such a release to correct it. (#93)
- With `--provider stockbit`, a price Stockbit reports outside 0 to 1e12 IDR (a quote, order book level, candle or intraday point) is treated as missing, as it already was from MSN and Yahoo, where it was stored as a huge or negative number and could crash a debug build working out the day's change. (#93)
- `idx stockbit login` on a machine with no display now says how to reach its page from another machine (the `ssh -L` forward, or the paste), which it only did over SSH.
- The `ssh -L` forward that `idx stockbit login` and `stockbit_login` suggest names this host when `HOSTNAME` is not exported, where it said `<this host>`.
- `stocks actions SYM --kind ipo` and `get_corporate_actions` with `ipo` list only that stock's IPO, where they listed the market's recent IPOs under its name.
- `ownership movements` and `get_shareholder_movements` refuse a `from`..`to` range over 365 days with `INVALIDINPUT`, where Stockbit's `HTTP 400: INVALID_PARAMETER` came through.
- `ownership movements --to` with a date before Stockbit's feed begins returns no rows, where it returned one row from years after that date.
- `ownership movements` says `symbol not found` for a code Stockbit does not know, where it printed an empty list.
- Warrants and rights (`INET-W`, `BMAS-R`) work in `stocks orderbook`, `stocks intraday` and Stockbit quotes and history, where they answered `UNSUPPORTED: Stockbit covers IDX (.JK) symbols only`.
- Index tickers work on Yahoo: `--provider yahoo stocks quote ^JKSE`, `stocks history ^JKSE` and `stocks technical ^JKSE` answered `symbol not found: ^JKSE.JK`.
- A Yahoo quote takes the day's change from Yahoo's own percentage when its previous close is stale, as it was for `^JKSE` (+4.48% shown on a +1.78% day).

### Improvements

- The Stockbit sign-in page waits 15 minutes, where it waited 5, which was short for a link that reaches you through a chat. (#94)
- The sign-in page works through any proxy or forwarded port: its bookmarklet and its form use the address your browser opened it at, where they were fixed to 127.0.0.1 and the page's own port. (#94)
- With a listen address or public address set, the sign-in page fails when its port is taken, where it would move to a port your proxy does not forward. (#94)
- idx-mcp's server instructions say when to refresh ownership data (naming `ownership_sync` only when the server runs with `--allow-sync`) and how to start a Stockbit sign-in, and every tool carries a title and the MCP read-only, idempotent and open-world hints. (#94)
- `stocks calendar` and `get_corporate_calendar` warn when the range starts before Stockbit's market-wide lists do, naming each kind and the date its list begins, where a past range silently came back short.
- A Stockbit session file that other users can read is set back to owner-only, and a damaged one is named in a warning, where it read as "not logged in" with no reason.
- `stocks orderbook` and `get_orderbook` warn when the market is not in a trading session (closed, the break, an auction, the negotiated market), since the book they return then looks like a live one.
- `stocks quote ^JKSE` works on the default provider: MSN has no indices, so an index ticker asked of it is quoted by Yahoo (`source` says `yahoo`), where it answered `symbol not found`.

### Output Changes

- `stockbit_login` and `stockbit_status` add `listen` (the address the page listens on) to a page sign-in, and leave `forward` out when the page has a public address or listens beyond 127.0.0.1. (#94)
- `ownership_status` (MCP) adds `latest_age_days`, `newer_release_expected` and, when there is something to do, `next`. (#94)
- Tool definitions gain `title` and `annotations`; names and input schemas are unchanged. (#94)
- `ownership_sync` is marked destructive (`destructiveHint: true`), since `force` replaces a local database the sync would leave alone; a client may now ask before calling it. (#94)
- `stockbit_login` and `stockbit_status` answer `"remote": true` for a page sign-in on a machine with no display, as they did over SSH.
- `ownership movements` and `get_shareholder_movements` answer `SYMBOLNOTFOUND` (exit 3) for an unknown symbol, where they answered an empty list.
- `stocks orderbook` prints a `warning` line on stderr outside a trading session (a JSON line with `-o json`), and `get_orderbook` carries it in `warnings`; stdout and the exit code are unchanged.

### Docs

- The Stockbit page shows how to publish the sign-in page with Tailscale Serve or a Cloudflare Tunnel and what protects it there. (#94)
- The ownership and Stockbit pages state the 365-day limit of `ownership movements` and show a warrant ticker.

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.5.1...v0.5.2

## [0.5.1] - 2026-11-12

Getting ownership reports from IDX when its Cloudflare challenges curl. idx no longer sends a fixed browser User-Agent over curl-impersonate's own, which drew most of the challenges. When a challenge still blocks curl, `ownership discover --list-file` finds a report in IDX's list saved from a browser, and `import --file --source-url` imports the downloaded file with its address. Scripts that read `query_url` from `ownership discover` JSON should note it is now IDX's list request.

### New Features

- `ownership import --file` takes `--source-url`, the address a report was downloaded from, and records it as the release's `source_url` as an import by `--url` would, so a report fetched in a browser when IDX refuses curl keeps its provenance. (#85)
- `ownership discover --list-file <json>` reads IDX's report list saved from a browser, contacting nothing, so when IDX refuses curl you can still find a report and import it with `import --file --source-url`. (#86)

### Bug Fixes

- `ownership discover`, `ownership import --url` and `stocks flow --source idx` no longer send a fixed browser User-Agent over every curl-impersonate profile, which did not match the profile's fingerprint and drew Cloudflare challenges from IDX; each profile now sends its own. (#87)

### Improvements

- `ownership discover` reads IDX's report list from the JSON its data page loads, one small request covering every year, instead of picking it out of the page's HTML, which breaks when IDX changes the page. (#86)

### Output Changes

- When `ownership import` skips a release that is already imported, its `source_url` is the one stored with that release, no longer the `--url` or `--source-url` just passed; `--force` re-imports it to record a new one. (#85)
- In `ownership discover` JSON, a data page report's `query_url` is now the list request (`https://www.idx.co.id/primary/list/id/perusahaan-tercatat/data-kepemilikan-saham?lang=id&start=0&length=9999`) instead of the page address; `listing_page_url` is still the page. A snapshot published from it records the same in `source.query_url`. (#86)

### Docs

- The website's home page, About page and Stockbit page now cover 0.5's Stockbit features (order book, corporate actions, insider trades, live quotes and daily history), list Stockbit and Indo Premier among the data sources, and count idx-mcp's 21 tools. (#88)

### Notes

- The test override `IDX_OWNERSHIP_DATA_PAGE_URL` is replaced by `IDX_OWNERSHIP_DATA_LIST_URL`, the address of the list. (#86)

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.5.0...v0.5.1

## [0.5.0] - 2026-11-09

Stockbit data: intraday and quotes without a login, and with your own Stockbit session the order book, daily history, corporate actions and shareholder movements. **Upgrade from 0.4.0** to import IDX's ownership register from October 2026 on. Scripts that retry on exit 4 for idx.co.id should also handle the new exit 6, a Cloudflare challenge.

### New Features

- `idx stocks intraday` and the MCP tool `get_intraday` show today's session by the minute from Stockbit's public page, for stocks and the `IHSG` and `LQ45` indices: the quote, the best bid and offer while the market is open, and a sparkline. No login is needed. (#73)
- `--provider stockbit` (or `IDX_PROVIDER=stockbit`, or `general.provider`) serves quotes from Stockbit, with bid, offer and market status. History stays on Yahoo, and the MSN-only commands answer `UNSUPPORTED`. (#73)
- `idx stockbit login`, `status` and `logout` sign in with your own Stockbit account. On a desktop, idx opens a browser window on Stockbit's sign-in page; over SSH or with `--no-browser`, a page on 127.0.0.1 takes the session from your own browser. idx never sees your password, stores the session with mode 0600, and refreshes it under a lock so concurrent processes never spend it twice. (#74)
- `idx stocks orderbook` and `get_orderbook` show a stock's order book: the depth ladder, OHLC, value, trades and foreign flow, and whether the book is live. (#74)
- With a session, `--provider stockbit` quotes come from Stockbit's session API, and price history from 5 days to 1 year uses Stockbit's daily charts (`--history-provider stockbit`, or `auto` under the stockbit provider). If Stockbit refuses the session, `auto` falls back to Yahoo with a warning. (#74)
- MCP: `stockbit_login` starts a sign-in and answers at once, and `stockbit_status` reports it: `sign_in.state` (waiting, signed_in or failed), plus `sign_in.warning` while it waits, for example when Stockbit refuses the session. (#74)
- `idx stocks actions` and `get_corporate_actions` list one stock's corporate actions from your Stockbit session, newest first: cash and stock dividends, bonus shares, rights issues, warrants, splits and reverse splits, shareholders' meetings, public exposes and tender offers. `--kind` picks kinds, and `--kind ipo` adds the stock's IPO. (#78)
- `idx stocks calendar` and `get_corporate_calendar` list the market's actions dated in a range, oldest first: by default today and the next 30 days, at most 366 days. Rights trading, tender offers and IPO offers still open in the range are listed too, so an offer that began earlier shows while you can act on it. (#78)
- An action's `date` is its cum date where there is an entitlement (dividends, bonuses, rights, splits), else the event's first day. Where Stockbit gives only an ex date, the table marks it `(ex)`. Dividends paid in another currency carry `currency`. (#78)
- `idx ownership movements` and `get_shareholder_movements` list reported changes in insiders' and major holders' stakes from your Stockbit session, newest first. `IDX` rows are insider disclosures with the trade price; `KSEI` rows are holders at 5% and above, with a price Stockbit estimates. Stockbit filters by date, holder, action and source, and `--pages` reads up to 10 pages of 50 rows. If a later page fails, you get the rows read before it, with `incomplete` saying why. (#80)
- `ownership discover --require-data-page` fails when the IDX data page can't be read, instead of warning and listing older announcements. The ownership publisher uses it. (#84)

### Bug Fixes

- `ownership import` reads IDX's above-1% register from October 2026 on, which adds a `CONTROLLER_OR_AFFILIATE` column; 0.4.0 rejects these files with `PARSEERROR`. Any other unknown column is still rejected. (#79)
- The ownership publisher no longer reports `RESULT: up-to-date` when only the IDX data page failed and the newest report was missing; it rebuilds and fails loudly instead. (#84)

### Improvements

- CI and the release build macOS binaries on `macos-15` runners, since GitHub retired `macos-14`. (#75)
- idx reads Stockbit's session API only on the endpoints it uses. The same API places orders and withdraws cash; any other path fails inside idx before a request leaves your machine. (#78)
- The `ownership` commands honour `--offline` and `--no-cache`; only `movements` uses them. (#80)
- The stale-cache warning names the failure that caused it, for example `network failed (provider unavailable), serving stale cache for BBCA.JK`. (#81)
- A Cloudflare challenge from idx.co.id ends after one round of browser profiles instead of two, since no profile can solve it, and `-v` logs which profile fetched each IDX URL. (#84)

### Output Changes

- New error code `UPSTREAMBLOCKED` (exit 4): a site's CDN refused idx, so the request is not retried. (#73)
- Under the stockbit provider, quotes carry `market_status` (`open` or `close`), `bid` and `offer` (while the market is open) and `session_note`. MSN and Yahoo output is unchanged. (#73, #74)
- `stocks intraday` marks a chart from before the latest session with `behind_session`, as quotes do. (#73)
- MCP answers and errors carry `warnings` when idx worked around something the CLI warns about on stderr: history that fell back to Yahoo, a stale cache entry and the failure behind it, or a shareholder movements query cut short. (#81)
- **Breaking:** a Cloudflare challenge from idx.co.id now fails with the new error code `CLOUDFLARECHALLENGE` and exit status 6, instead of `HTTP` and exit 4. This affects `ownership discover`, `ownership import --url` and `stocks flow --source idx`; a script that checks for exactly 4 needs updating. (#84)
- The ownership publisher ends a challenged run with `RESULT: blocked stage=<stage>` and exit 6; every other failure stays `RESULT: FAILED`. (#84)

### Docs

- `CHANGELOG.md` records every release since 0.2.0, and each release's GitHub notes come from it. (#82)

### Notes

- Stockbit's terms allow personal, non-commercial use, and its data is delayed at least 10 minutes. idx sends at most one request a second across all its processes. See the [Stockbit page](https://idx.rasyidanaf.com/cli/stockbit/). (#73)
- New dependency in idx-core: `base64` 0.22. (#74)
- Google sign-in does not work in idx's browser window; sign in with your password there, or use the local page (`idx stockbit login --no-browser`). (#74)

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.4.0...v0.5.0

## [0.4.0] - 2026-10-19

Broker summaries, bandarmology and foreign flow, from public data with no login or key.

### New Features
- `idx stocks broker` and the MCP tool `get_broker_summary` show a stock's top 10 buying and selling brokers over a day or a date range, with totals. You can filter by investor side and board. The data comes from Indo Premier (IPOT). (#62, #63)
- `idx stocks bandar` and `analyze_bandar` read broker concentration as buy minus sell value for the top 1, 3, 5 and 10 brokers, and give a signal from big accumulation to big distribution. Several symbols make a ranked screen that `stocks screen` can pipe into. The thresholds are heuristics. (#64)
- `idx stocks flow` and `get_foreign_flow` show foreign buying, selling and net value session by session. The data comes from IPOT by default; `--source idx` uses IDX's trading summary for exact share counts. (#65, #68)
- `--investor foreign|domestic` now reads one investor side in `broker` and `bandar`, with that side's buy and sell totals. (#67)

### Bug Fixes
- Quotes and IDX screen rows now carry `behind_session`: true when the last trade is from before the latest IDX session. The quote table adds a note for these quotes, so a provider still showing the previous close after the session is no longer passed off as the latest price. (#71, #50)

### Improvements
- IPOT broker pages are parsed with html5ever and accepted only in IPOT's exact markup. A page that differs is rejected with an error and never misread. (#70)
- IPOT pages for dates other than those requested are rejected before caching, and so are IDX trading summaries with no rows for the requested session. (#70)
- Bandar readings use checked arithmetic, and the table says "No trades." only when no broker traded. (#70)
- Flow and broker data share caches. Past sessions are cached for days and today for 5 minutes, and offline `latest` lookups skip uncached days. (#62, #65, #68)
- The `analyze_bandar` `top` parameter lists its allowed values (1, 3, 5, 10) in the MCP schema. (#70)

### Notes
- `stocks flow --source idx` needs curl-impersonate. The default IPOT source does not.
- New dependency: `scraper` 0.27 (html5ever). Servo's `selectors`, `cssparser` and `dtoa-short` are MPL-2.0 and used unmodified.
- JSON output for quotes and screens adds the `behind_session` field; no existing field changed.

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.3.3...v0.4.0

## [0.3.3] - 2026-10-18

**Upgrade from 0.3.2**: ownership `changes` could report the wrong direction for investors with several accounts, and invalid dates were answered instead of rejected.

### Bug Fixes

- `ownership changes` and the `get_ownership_changes` tool compare an investor's total stake per ticker: KREN's KRESNA PRIMA INVEST, which added a second account, was reported as a decrease (944 → 401 bps) instead of an increase (944 → 1345). A corrected KSEI file for a month now replaces the original instead of mixing with it, and a file carrying several report dates compares each date on its own rows. (#53)
- `get_ownership_changes` rejects dates that are not imported releases, are reversed, or are malformed; an empty `from` used to report every holder as new. (#53)
- Investor search finds aliases, the raw names KSEI prints: `PT ASTRA INTERNATIONAL TBK` now finds ASTRA INTERNATIONAL. An empty investor name is an error instead of an arbitrary match. (#53)
- `ownership graph` reaches every connected holder (holders whose id was a prefix of another's were dropped) and no longer slows down exponentially with depth. (#53)
- `ownership sync` replaces the database in a single step, so an interrupted sync can no longer leave it missing; a snapshot whose holdings are missing is rejected before it replaces good data. A backup left by an interrupted older sync is restored, not overwritten. (#54)
- Requests to MSN and Yahoo give up after 30 seconds instead of hanging, and ownership commands wait at most 30 seconds for another process's lock, so a stalled call cannot block every MCP tool. Downloads stop at 256 MiB as they arrive, including compressed ones. (#55)
- Escape sequences in provider text (news titles, insights, errors, names) are neutralized before reaching the terminal. Descriptions and URLs with non-ASCII characters no longer crash table output. (#56)
- In JSON mode, argument errors and warnings are JSON, so stderr stays parseable. `idx config` honors `-o json`; piped output stays plain text. (#56)
- A "healthy" fundamental rating needs valuation and risk data; negative equity counts as high risk. (#57)
- `install.sh` installs the newest release even when the releases API answers on one line. (#58)
- `cache clear` removes symlinks without following them out of the cache. (#56)

### Improvements

- `zip` moves off a yanked release, to 9.0.4. (#52, #51)
- Price data outside any plausible range is treated as missing instead of overflowing. (#55)
- The snapshot publisher handles report titles with line breaks, checks its manifest before upload, and copies its database safely. (#58)
- Release workflow actions are pinned to commit SHAs, and only the publishing job can write to releases. (#58)
- Help text covers config keys and output, `ownership changes` date rules, and alias search. (#56)

### Testing

- Every fix has a regression test that fails on 0.3.2. The agent smoke test passes in Claude Code, Codex, pi, Hermes Agent, and opencode 1 and 2 through `npx -y idx-mcp`, ten cases each. Found by a full-repo audit with Codex (gpt-6.1-sol, xhigh) and re-reviewed until clean; Pullfrog's PR review found four more, fixed here.

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.3.2...v0.3.3

## [0.3.2] - 2026-10-16

**Upgrade from 0.3.1** if you run idx-mcp through `npx`, Hermes Agent, pnpm, or bun: 0.3.1 does not start there on npm 12.

### New Features

- News items carry `relevance`: `company` items about this ticker come first, newest first, then `market` items with general market news. The `stocks news` table gains an `ABOUT` column, and the `get_company` news section returns the same labels. (#47)
- `get_ownership_changes` pages through large diffs with `offset` / `next_offset` and returns a `summary` over every row (counts by change type and the tickers with the most changes), so agents can answer overview questions without fetching every row. Rows are ordered by largest change first. (#48)

### Bug Fixes

- `npx -y idx-mcp` and `npx idx-cli` work on npm 12, pnpm 10+, and bun, which skip install scripts: the launcher now downloads the binary on first run instead of exiting with `installed binary not found`, which MCP clients reported as "Connection closed". This affected every Hermes Agent user. (#41, #42)
- A first run with a read-only package directory, such as a root-owned `sudo npm install -g` on npm 12, installs the binary to a per-user cache instead of failing with `EACCES`. (#46)
- Stopping the launcher during the first-run download (`SIGTERM`, `SIGHUP`, or `SIGINT` sent to its PID) stops the installer, removes the partial file, and exits by the same signal. (#46)
- A local `IDX_BINARY_URL` binary is verified against `IDX_BINARY_SHA256` after it is copied, so the installed bytes are the verified ones. (#46)
- The user-cache fallback runs only from an absolute cache root, so an invalid `XDG_CACHE_HOME` or an empty `HOME` can never make the launcher run a binary from the current directory. (#46)
- News is ordered by publish time rather than by timestamp text, so fractional seconds and time-zone offsets no longer move older items ahead. (#47)

### Improvements

- `get_ownership_changes` returns at most 300 rows per page (previously 2000, about 200 KB), which no longer overflows agents' tool output. The over-limit error points to `offset` and `summary`. (#48)
- News is fetched wider (at least 50 items), so this company's articles further down MSN's feed are found. MSN's stock tags are combined with the ticker and company name to find them. (#47)

### Testing

- The agent smoke test runs Claude Code, Codex, pi, Hermes Agent, and opencode 1 and 2 against `npx -y idx-mcp`, each from a cold npm cache in an empty directory. Each agent must install the binary itself, and ten cases call every MCP tool except `ownership_sync`, which needs `--allow-sync`. All six harnesses pass on this release. (#44)
- The npm smoke test covers installs without postinstall, read-only installs, and a planted binary that must never run. (#46)

**Full Changelog**: https://github.com/0xrsydn/idx-cli/compare/v0.3.1...v0.3.2

## [0.3.1] - 2026-10-15

Security and data-safety fixes for 0.3.0. **Upgrade from 0.3.0**; 0.3.0 is yanked on crates.io and deprecated on npm.

### Security
- **Path traversal via ticker symbols.** A ticker such as `../../x` was used directly in cache file names, so idx could read or delete `.json` files outside its cache directory. Through `idx-mcp`, a single tool call from a prompt-injected agent was enough. Tickers are now validated (`invalid ticker symbol`, exit 2) and cache file names are encoded.

### Ownership database
- A cross-process lock (`<db>.lock`) now guards the ownership database: sync installs, imports and entity edits take it exclusively, reads take it shared. Before, a sync could replace the database under an active import or reader and lose data.
- Sync downloads without holding the lock, and downloads now time out (15 s connect, 10 min total) instead of hanging.
- A symlinked `ownership.db_path` keeps its symlink: sync updates the real file and shares its lock.
- A rebuilt snapshot never replaces a local database that holds more releases than it does.

### MCP
- Input limits: at most 20 symbols per call (duplicates collapsed), caps on `limit`, at most 4 concurrent tool calls. The tool schemas state the limits.

### Robustness
- Atomic cache writes; per-client Yahoo cookie files.
- Size caps on ZIP entries and XLSX workbooks; two parser inputs that could crash or overflow now return errors.

### Other
- Minimum supported Rust version is now 1.89 (for std file locks).
- `tests/agents/agent-smoke.sh`: opt-in smoke test that drives real coding agents (Claude Code, Codex, pi, Hermes, opencode) against idx-mcp.

## [0.3.0] - 2026-10-15

### Highlights
- **New: `idx-mcp`, an MCP server.** It serves the same market, financial and ownership data to MCP clients over stdio, through 11 tools: `get_quotes`, `get_price_history`, `screen_stocks`, `get_company`, `analyze_stock`, `compare_stocks`, `get_shareholders`, `get_investor_holdings`, `search_investors`, `get_ownership_changes`, `ownership_status`.
  - Install with `claude mcp add idx -- npx -y idx-mcp`, `cargo install idx-mcp`, or `nix profile install github:0xrsydn/idx-cli#idx-mcp`.
  - Live results come as `{data, source, fetched_at, stale}`.
  - Errors use the CLI's `{error, code, message}` body.
  - The server shares idx's config, cache and ownership database.
  - `--allow-sync` adds an `ownership_sync` tool.
- **Agent-native CLI output.** idx now prints JSON when stdout is not a terminal, and tables when it is. Agents and scripts get structured data without flags. JSON is compact when piped. `-o jsonl` prints one record per line. No color codes appear when piped.
- **`idx-core` library.** All data access, caching and analysis now live in a separate crate shared by `idx` and `idx-mcp`.

### Breaking changes
- **Default output when piped is JSON.** Use `-o table`, `IDX_OUTPUT=table`, or `general.output = "table"` to get tables back. A config created by `idx config init` before 0.3 pins `output = "table"`; run `idx config set general.output auto` to switch to the new behavior.
- **Exit codes by error class.** Before 0.3, every error exited with 1.

  | Exit | Meaning |
  | --- | --- |
  | 2 | invalid input or config |
  | 3 | not found, no data, or no cached data offline |
  | 4 | upstream unavailable; retry later |
  | 5 | unsupported |
  | 1 | other |

### CLI
- `stocks quote -` and `stocks compare -` read symbols from stdin, separated by whitespace or commas. Example: `idx stocks screen --filter high-dividend | jq -r '.[].symbol' | idx stocks compare -`.
- Financial statement line items come out in a stable order in JSON.
- Fixed: tables with colored cells (signals, change types) had a ragged right border in terminals.

### Ownership
- Fixed: the IDX workbook stores the share code `TRUE` (TRINITI DINAMIK) as a boolean cell, so its holders were imported under ticker `1`.
  - The published snapshot for 2026-09-30 has been rebuilt. The rebuild also corrects the bogus August→September changes for `TRUE` and `1`.
  - With 0.3, `idx ownership sync` picks up the rebuild automatically.
  - On 0.2.x, run `idx ownership sync --force` once.
- Sync now updates a database that is still byte-identical to an earlier build of the same snapshot. The manifest gains an optional `replaces_sqlite_sha256` field, which older clients ignore. A database you imported or edited locally still needs `--force`.

### Distribution
- Release assets add `idx-mcp-<platform>` binaries next to `idx-<platform>`, all listed in `SHA256SUMS`.
- New npm package `idx-mcp`, alongside `idx-cli`. New crates `idx-core` and `idx-mcp`.
- Rust: `idx` builds with 1.85+, and `idx-mcp` needs 1.88+.

### Verification
- 143 golden outputs (every command in table and JSON, plus error cases) are unchanged except for the documented output-default and exit-code changes.
- Live A/B checks against 0.2.4 match.
- Each MCP tool's data equals the CLI's JSON.

## [0.2.4] - 2026-09-26

### Highlights
- **Ownership data is current again.** Since June 2026 IDX publishes the monthly "Pemegang Saham di Atas 1%" list as **XLSX** on the [Data Kepemilikan Saham](https://www.idx.co.id/id/perusahaan-tercatat/data-kepemilikan-saham/) page instead of a PDF announcement. `idx ownership discover` finds it there and `idx ownership import` reads it. The published snapshot (`idx ownership sync`) now covers **2026-06-30, 2026-07-31 and 2026-08-31**.
- **New install channels:** `curl -fsSL https://raw.githubusercontent.com/0xrsydn/idx-cli/main/install.sh | sh` and npm (`npx idx-cli`, `npm i -g idx-cli`). Both use prebuilt binaries with SHA-256 verification.
- **Sync accepts larger snapshots.** v0.2.3 and earlier cap snapshot downloads at 10 MiB. This version accepts up to the manifest's size (at most 1 GiB), which leaves room for more months of history later.

### Ownership
- XLSX parser for the above-1% holder register (#25). Only the exact 12-column layout is accepted, so the daily above-5% and investor-type workbooks are rejected instead of mis-imported. Both the Feb/Mar 2026 `INVESTOR_TYPE` and the later `INVESTOR_CLASSIFICATION` headers are handled.
- Discovery merges the announcement API with the data page (#26). Downloads retry across curl-impersonate browser profiles, since IDX's Cloudflare rejects `curl_chrome142` on the new page.
- `ownership import --url` accepts `.xlsx`.
- Snapshot sync: the download is bounded by the manifest's `size_bytes`, and a body larger than advertised is rejected (#31).

### Snapshot publishing (maintainers)
- `build-latest-ownership-snapshot.sh --history <n>` includes earlier months (#27). `--max-snapshot-bytes` (default 10 MiB) refuses snapshots that released clients can't download (#31).
- Idempotent, packaged publisher: `nix build .#ownership-publisher` gives `idx-ownership-publish` and `idx-ownership-freshness`. Every run ends in one `RESULT:` line (#29). Upload verification and partial-publish recovery (#30).

### Distribution
- Release workflow builds static musl Linux (x64, arm64) and macOS (arm64, x64) binaries, plus `SHA256SUMS` and `install.sh` (#22, #24).
- npm wrapper with checksum-verified postinstall (#22). pnpm 10+ and bun need `--allow-build` / `--trust`.

### Compatibility
- The snapshot manifest is still schema v1. v0.2.3 clients keep syncing as long as snapshots stay at or below 10 MiB, which the publisher enforces.
- Discover JSON gains `format` and `as_of_date` fields; existing fields are unchanged.

## [0.2.3] - 2026-08-01

### Fixes
- handles the new spaced-header KSEI PDF layout (SHARE CODE, INVESTOR CLASSIFICATION) that broke schema classification
- normalizes spaced header text before schema classification so both underscore (SHARE_CODE) and spaced layouts parse
- adds INVESTOR_CLASSIFICATION to schema markers and header labels
- satisfies clippy 1.97 lints that failed the ubuntu CI step (filter, sort_by_key(Reverse), ?)

### Scope
- published from commit `603c0e4` (main, after PR #21 merge)
- adds a test fixture from the live June 2026 KSEI PDF and a spaced-header test case
- all 222 tests pass (143 unit + 79 integration), clippy + fmt clean
- snapshot data asset unchanged: latest KSEI above-1% report is still as_of 2026-05-29; the parser fix enables future June/July imports once IDX publishes them

## [0.2.2] - 2026-04-06

### Fixes
- handles April 2026 KSEI PDFs that omit zero-valued scrip columns on some holder rows
- defaults missing component share fields to zero while still requiring total shares
- restores successful import and sync against the live April 2026 KSEI ownership file format

### Scope
- published from commit `04eaa75`
- includes the `0.2.2` version bump that was already shipped to crates.io
- this release object backfills the missing GitHub tag/release for that published crate version

## [0.2.1] - 2026-04-06

### Highlights
- adds `idx ownership discover` to locate the latest supported IDX above-1 shareholder register PDF
- adds `idx ownership import --url <pdf-url>` for direct remote import
- adds `idx ownership sync` for maintained snapshot-based bootstrap and refresh
- adds local archive ZIP/TXT ingest as a fallback backstop path
- expands smoke coverage and fixture-backed ownership tests

### Notes
- `stocks` remains MSN-first, with Yahoo retained for history fallback
- this release is being backfilled on GitHub so release objects match the existing tag history

## [0.2.0] - 2026-03-07

### 🔍 Ownership Intelligence Module

First-of-its-kind local ownership data for all IDX-listed stocks. Import KSEI's ≥1% shareholder registry, query cross-holdings, track concentration — all offline from a single SQLite file.

#### New Commands

```bash
# Import KSEI ownership PDF (monthly release from idx.co.id)
idx ownership import --file ownership_202603.pdf
idx ownership import --url https://idx.co.id/...pdf

# Query any ticker's shareholders
idx ownership ticker BBCA
idx ownership ticker GOTO --source ksei

# Who else does this investor hold?
idx ownership entity "GOVERNMENT OF NORWAY"

# Fuzzy search entities
idx ownership search "salim"

# Cross-holding analysis
idx ownership cross-holders --top 20
idx ownership concentration --by hhi --top 10

# Ownership graph traversal
idx ownership graph BBCA --depth 2
idx ownership graph BBCA --format dot  # Graphviz export

# Diff between monthly releases
idx ownership changes --from 2026-01-27 --to 2026-02-27

# Entity resolution tools
idx ownership resolve unresolved
idx ownership resolve map "PT ASTRA INTL" "ASTRA INTERNATIONAL"
idx ownership resolve merge 42 99
```

#### Highlights
- **KSEI PDF parser** — mutool stext + quick-xml, 99.2% accuracy across 73-page PDFs
- **7,256 ownership rows** across **955 tickers** from a single import
- **FTS5 trigram search** on 5,175 entities
- **Graph traversal** with recursive CTEs (ASCII tree + Graphviz DOT)
- **Entity resolution CLI** — manual mapping + merge for deduplication
- **SQLite-backed** — single `ownership.db` file, zero infrastructure
- **Feature-gated** — `--features ownership` (default-on)

#### Also in this release
- Hybrid history provider: MSN default + Yahoo fallback (`--history-provider auto|yahoo|msn`)
- Bing Finance institutional ownership API client (5 endpoints, ready for integration)
- `docs/ARCHITECTURE.md` and `docs/CONVENTIONS.md`

#### Stats
- 82 tests passing (unit + integration)
- QA validated: 41/41 pass across 20 sample tickers

## [0.1.0] - 2026-03-05

The first tagged version: quotes, history, fundamentals and screens from MSN and Yahoo. It was published without release notes.
