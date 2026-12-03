### New Features

- `high-dividend` screens carry each stock's trailing 12-month dividend yield, rank by it, and show it in a `DIV YIELD` table column. (#100)

### Bug Fixes

- `stocks screen --region us|sg|hk|jp` and `screen_stocks` return each exchange's own symbols (`SNDK`, `2442`) instead of relabelling them as IDX tickers with `.JK`. (#97)
- `large-cap` and `high-volume` screens rank every stock listed in the region, so `large-cap` on IDX starts at BBCA, BBRI and BREN instead of the largest names among recent top performers. (#98)
- A screen MSN answers with no stocks, such as `low-pe` on IDX, returns an empty result instead of failing with `PARSEERROR`, and the table says `No stocks matched this screen.` (#100)
- `52w-high` and `52w-low` return only stocks in the top or bottom 5% of their 52-week range, drawn from every listed stock, instead of MSN's list, where most rows were far from either end. (#100)

### Improvements

- `stocks screen --help` and the `screen_stocks` description say what each filter ranks, and that `low-pe` carries no P/E figures. (#100)

### Output Changes

- Screen rows for the `us`, `sg`, `hk` and `jp` regions carry the upstream symbol in `symbol`, without a `.JK` suffix. (#97)
- Ranked screens list IDX rows with `behind_session: true` after every current row. (#98)
- `high-dividend` rows add `dividend_yield_pct` (percent, e.g. `6.6076`), absent from every other screen and from quotes. (#100)
- An empty screen is `[]` in JSON and `{"data": []}` in `screen_stocks`, where it was a `PARSEERROR`. (#100)

### Notes

- MSN returns at most 5000 stocks per screen request, so `large-cap`, `high-volume`, `52w-high` and `52w-low` for `us` (about 6200 stocks) rank its 5000 largest by market cap and warn on stderr. (#98)
