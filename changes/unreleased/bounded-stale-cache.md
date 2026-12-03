### Bug Fixes

- A failed fetch no longer answers with a cached order book, quote, intraday chart or screener result older than 15 minutes, so `get_orderbook` and `stocks orderbook` can no longer pass off a book from weeks ago as today's; price history and technical reports fall back to cache up to 3 days old, corporate actions and shareholder movements up to 7 days, and profiles and financials at any age. (#99)
- Stockbit tools give the same answer to a refused session whatever happens to be cached: `get_orderbook`, `get_corporate_actions`, `get_corporate_calendar` and `get_shareholder_movements` (and their CLI commands) always fail with `AUTHERROR` instead of sometimes serving stale cache, which also ends the stale `data: []` calendar. (#99)

### Output Changes

- **Breaking:** With a refused Stockbit session, Stockbit-backed results that used to come back as `stale: true` successes are now `AUTHERROR` errors (exit 4, an MCP error result), and a fetch failure with only an over-age cache entry is now the fetch's own error (for example `HTTP` or `PROVIDERUNAVAILABLE`). (#99)
- The stale-cache warning names when the served entry was fetched: `network failed (...), serving stale cache for BBCA.JK fetched <RFC 3339 time>`. (#99)
