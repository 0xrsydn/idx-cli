### Bug Fixes

- Prices outside IDX keep their decimals: `stocks screen --region sg|hk|us|jp`, `screen_stocks`, and Yahoo quotes, history and technical reports for symbols such as `D05.SI` show `0.043` SGD or `66.65` SGD instead of rounding them to whole units, which turned sub-dollar stocks into a price of `0`.
- `large-cap` screens compare market caps in the region's currency only, so LATAM Airlines' 13.6T market cap in Chilean pesos no longer ranks above Apple in `--region us`; stocks whose market cap MSN states in another currency are left out of that ranking, with a warning saying how many and which currencies.

### Output Changes

- `price`, `change`, `prev_close`, `week52_high`, `week52_low`, `bid`, `offer`, OHLC `open`/`high`/`low`/`close` and the technical report's `current_price` are JSON numbers with up to four decimals for non-IDR symbols; IDR values stay integers, so IDX output is unchanged.
- Quotes and screen rows for non-IDR symbols add `currency` (ISO 4217, such as `SGD` or `USD`); it is absent for IDR.
- Screen rows add `market_cap_currency` when MSN states the market cap in another currency than the price, such as `CLP` for `LTM` or `CAD` for `RY`; a market cap MSN states in no currency is `null` instead of a number of unknown unit.
- `large-cap` rows no longer include stocks whose market cap is in another currency than the region's, and the screen warns about them (`warnings` in `screen_stocks`, stderr in the CLI).
