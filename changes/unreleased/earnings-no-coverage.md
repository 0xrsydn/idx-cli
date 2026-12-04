### Bug Fixes

- `stocks earnings` and `get_company` no longer fail with a parse error for stocks MSN has no earnings coverage for, such as FUTR or SAGE; they show an empty earnings report, and the table prints "No earnings data available for this stock." (#104)

### Output Changes

- `stocks earnings -o json` for a stock without MSN earnings coverage exits 0 with `{"symbol", "eps_year_ago_quarter": null, "revenue_year_ago_quarter": null, "forecast": [], "history": []}` where it exited 1 with a `PARSEERROR`; `get_company` returns that report under `earnings` instead of listing the section under `errors`, and fails no longer when `earnings` is the only section requested. (#104)
