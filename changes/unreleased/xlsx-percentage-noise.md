### Bug Fixes

- `ownership import` of an XLSX register no longer rejects a sole holder whose `PERCENTAGE` cell Excel stores as `100.00000000000001`; percentages are rounded to basis points before the 0–100% check.
