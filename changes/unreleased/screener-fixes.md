### Bug Fixes

- `stocks screen --region us|sg|hk|jp` and `screen_stocks` return each exchange's own symbols (`SNDK`, `2442`) instead of relabelling them as IDX tickers with `.JK`. (#97)

### Output Changes

- Screen rows for the `us`, `sg`, `hk` and `jp` regions carry the upstream symbol in `symbol`, without a `.JK` suffix. (#97)
