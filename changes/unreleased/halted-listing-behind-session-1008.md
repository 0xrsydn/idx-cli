### Bug Fixes

- `stocks intraday` and a Stockbit `stocks quote` set `behind_session` for a suspended or delisted listing, `stocks intraday` also sets it when the chart has no trades and no last-trade time, and the table notes such a quote under it. A suspended stock such as MABA no longer reads as the current session. (#109)

### Output Changes

- `stocks intraday -o json`, `get_intraday`, and a Stockbit `stocks quote` / `get_quotes`: `behind_session` is true for a suspended or delisted listing, and for an intraday whose `points` are empty and whose `as_of` is null. It stays false for a trading listing that has not traded yet this session. (#109)
- Stockbit quotes (`stocks quote`, `stocks intraday`, `get_quotes`, `get_intraday`) and order books (`stocks orderbook`, `get_orderbook`) carry `halt`, `suspended` or `delisted`, when Stockbit lists the stock so; it is absent otherwise. (#109)
