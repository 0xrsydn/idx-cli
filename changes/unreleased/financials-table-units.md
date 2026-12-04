### Bug Fixes

- The `stocks financials` table shows each line item in its own unit, in a new `UNIT` column: amounts in the statement's currency (IDR, or USD for reporters such as ADRO), EPS, DPS and book value per share with their decimals (`127.6555 IDR/share`, `0.0072 USD/share`), headcount and share counts as plain counts, margins and tax rate as percents (`59.5%`), and current, quick and debt-to-equity ratios with their decimals (`0.8097`), instead of truncating every value to a whole number under `VALUE (IDR)`; JSON and MCP output are unchanged.
