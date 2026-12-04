### Bug Fixes

- Prices outside IDX keep their decimals: `stocks screen --region sg|hk|us|jp`, `screen_stocks`, and Yahoo quotes, history and technical reports for symbols such as `D05.SI` show `0.043` SGD or `66.65` SGD instead of rounding them to whole units, which turned sub-dollar stocks into a price of `0`.

### Output Changes

- `price`, `change`, `prev_close`, `week52_high`, `week52_low`, `bid`, `offer`, OHLC `open`/`high`/`low`/`close` and the technical report's `current_price` are JSON numbers with up to four decimals for non-IDR symbols; IDR values stay integers, so IDX output is unchanged.
- Quotes and screen rows for non-IDR symbols add `currency` (ISO 4217, such as `SGD` or `USD`); it is absent for IDR.
