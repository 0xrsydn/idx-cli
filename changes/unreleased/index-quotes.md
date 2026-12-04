### Bug Fixes

- Stockbit's index codes `IHSG` and `LQ45` name the index everywhere a symbol is taken: `stocks quote IHSG`, `stocks history IHSG` and the `get_quotes` and `get_price_history` tools answer for `^JKSE` instead of failing with `SYMBOLNOTFOUND` for `IHSG.JK`, and `stocks intraday IHSG` labels its quote `^JKSE`.
- Index levels keep their decimals: `^JKSE` quotes and history read `5387.24` instead of rounding to whole rupiah, as does the index quote from Stockbit's page in `stocks intraday` and `get_intraday`.
- Yahoo quotes report Yahoo's own day change percentage, such as `-0.528`, instead of a float worked back through the previous close (`-0.5279999999999896`).

### Output Changes

- `price`, `change`, `prev_close`, `week52_high`, `week52_low` and OHLC `open`/`high`/`low`/`close` for an index (`^JKSE`, `^JKLQ45`) are JSON numbers with two decimals, from Yahoo and from Stockbit's public page (`stocks intraday`, `get_intraday`); stock prices in rupiah stay integers.
- `IHSG` and `LQ45` (also with `.JK`) resolve to `^JKSE` and `^JKLQ45`, so results carry `"symbol": "^JKSE"` where `get_intraday` and `stocks intraday` said `IHSG.JK`, and quotes and history for them succeed where they returned `SYMBOLNOTFOUND`.
- Yahoo quotes' `change_pct` is Yahoo's `regularMarketChangePercent` when Yahoo sends one, so it can differ from the percentage of `change` over `prev_close` in the last decimals.
