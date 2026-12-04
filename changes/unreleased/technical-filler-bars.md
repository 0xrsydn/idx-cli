### Bug Fixes

- `stocks technical` and `analyze_stock` no longer count the zero-volume bars Yahoo adds for days a stock did not trade as sessions, so a suspended stock such as TRUK reads as of its last trade instead of the latest session, and its RSI, moving averages and MACD stop flattening toward the stale close; `--history-provider msn`, whose candles carry no volume, is unaffected. (#103)

### Output Changes

- The technical report's `as_of`, `current_price`, `volume.current` and every indicator (`stocks technical -o json`, the `technical` section of `analyze_stock`) are computed over traded sessions only: for a stock that did not trade on the latest sessions, `as_of` is its last trade date and `volume.current` that day's volume, where they were the latest padded date and `0`. `stocks history` and `get_price_history` still return Yahoo's bars as served. (#103)
- The technical report adds `behind_session` (`stocks technical -o json`, `analyze_stock`), true when `as_of` is before the latest IDX session, as quotes and screener rows define it; the table notes such a report. (#103)
