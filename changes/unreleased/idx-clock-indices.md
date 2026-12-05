### Bug Fixes

- Quotes, `stocks technical` and history for non-IDX indices such as `^GSPC` or `^N225` no longer run on the IDX clock: only `.JK` stocks and `^JK` indices get `behind_session` and partial-bar marks from IDX trading days. (#108)

### Output Changes

- `behind_session` is now `false`, and the last bar is no longer marked `partial` by IDX trading days, for non-IDX `^` indices. (#108)
