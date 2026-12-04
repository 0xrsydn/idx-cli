### New Features

- `high-dividend` screens carry each stock's trailing 12-month dividend yield, rank by it, and show it in a `DIV YIELD` table column. (#100)

### Bug Fixes

- Screens no longer return other exchanges' stocks relabelled as IDX tickers with `.JK`: the `us`, `sg`, `hk` and `jp` regions are removed, since idx-cli takes IDX tickers. (#97)
- `large-cap` and `high-volume` screens rank every IDX-listed stock, so `large-cap` on IDX starts at BBCA, BBRI and BREN instead of the largest names among recent top performers. (#98)
- A screen MSN answers with no stocks, such as `low-pe` on IDX, returns an empty result instead of failing with `PARSEERROR`, and the table says `No stocks matched this screen.` (#100)
- `52w-high` and `52w-low` return only stocks in the top or bottom 5% of their 52-week range, drawn from every listed stock, instead of MSN's list, where most rows were far from either end. (#100)

### Improvements

- `stocks screen --help` and the `screen_stocks` description say what each filter ranks, and that `low-pe` carries no P/E figures. (#100)

### Output Changes

- **Breaking:** `stocks screen` no longer takes `--region` and `screen_stocks` no longer takes `region`; screens cover IDX only, `--region` is an `INVALIDINPUT` error, and `screen_stocks` answers an unknown argument such as `region` with an error result instead of ignoring it. (#97)
- Ranked screens list rows with `behind_session: true` after every current row. (#98)
- `high-dividend` rows add `dividend_yield_pct` (percent, e.g. `6.6076`), absent from every other screen and from quotes. (#100)
- An empty screen is `[]` in JSON and `{"data": []}` in `screen_stocks`, where it was a `PARSEERROR`. (#100)
