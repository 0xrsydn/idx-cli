### Bug Fixes

- `stocks quote` and `get_quotes` return the quotes they could fetch when some tickers fail, as `stocks compare` and `compare_stocks` do, instead of failing the whole call on the first unknown ticker; the call fails only when every ticker fails or the provider refuses this client.
- An earnings report that MSN sends without a year-ago figure shows `null` for it instead of `0`.

- Earnings `eps_last_year` and `revenue_last_year` read as full-year figures but were the actuals of the same quarter a year before the next quarter to report (Q4 2025's while Q4 2026 is next). They are renamed for what they are, and the `get_company` description points to the `history` rows whose `period_type` is a year for full-year actuals.

### Output Changes

- `get_quotes` adds `failures`, the tickers that failed as `{error, code, message, symbol}` in input order (`[]` when none), the shape `compare_stocks` and `analyze_bandar` use; a call with some unknown tickers now succeeds where it was a `SYMBOLNOTFOUND` error.
- `stocks quote` with some unknown tickers exits 0 with the other quotes on stdout and a `failed to quote <symbol>` warning per failed ticker on stderr, where it exited non-zero with nothing on stdout.
- **Breaking:** earnings `eps_last_year` and `revenue_last_year` (`stocks earnings -o json`, `get_company`) are renamed `eps_year_ago_quarter` and `revenue_year_ago_quarter`, and are `null` when MSN has no value, where they were `0.0`.
