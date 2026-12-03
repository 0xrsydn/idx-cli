### Bug Fixes

- `stocks screen --region us|sg|hk|jp` and `screen_stocks` return each exchange's own symbols (`SNDK`, `2442`) instead of relabelling them as IDX tickers with `.JK`. (#97)
- `large-cap` and `high-volume` screens rank every stock listed in the region, so `large-cap` on IDX starts at BBCA, BBRI and BREN instead of the largest names among recent top performers. (#98)

### Output Changes

- Screen rows for the `us`, `sg`, `hk` and `jp` regions carry the upstream symbol in `symbol`, without a `.JK` suffix. (#97)
- Ranked screens list IDX rows with `behind_session: true` after every current row. (#98)

### Notes

- MSN returns at most 5000 stocks per screen request, so `large-cap` and `high-volume` for `us` (about 6200 stocks) rank its 5000 largest by market cap and warn on stderr. (#98)
