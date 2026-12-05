### Bug Fixes

- `stocks intraday` and a Stockbit `stocks quote` set `behind_session` when the listing is suspended or delisted, or when the intraday chart has no trades and no last-trade time. A suspended stock such as MABA no longer reads as the current session. (#109)

### Output Changes

- `stocks intraday -o json`, `get_intraday`, and a Stockbit `stocks quote` / `get_quotes`: `behind_session` is true for a suspended or delisted listing, and for an intraday whose `points` are empty and whose `as_of` is null. It stays false for a trading listing that has not traded yet this session. (#109)
