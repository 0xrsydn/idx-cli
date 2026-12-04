### Bug Fixes

- `get_orderbook` and `get_intraday` declare the limits they enforce: `depth` is 1 to 50 and `tail` 1 to 400 in the input schema, where it said `minimum: 0` with no maximum, so clients that validate against the schema sent values the tool then refused.
- Shareholder movements read Stockbit's management and employee option exercises (`MESOP_OPTION`, seen on GOTO and ERAA) as `stock_option`, part of the `corporate-action` filter, where they showed as `other` (cache bucket `stockbit-movements-v2`, so rows cached before the upgrade are read again).

### Output Changes

- `get_shareholder_movements` / `ownership movements`: `action` can be `stock_option`; rows that read `other` before now read `stock_option`.
- The `get_orderbook` `depth` and `get_intraday` `tail` input schemas are `integer` with `minimum: 1` and a `maximum` (50, 400) instead of a nullable `uint` from 0.

### Docs

- `get_shareholder_movements` lists every `action` and says `price` is as disclosed: option exercises and employee-plan transfers can read the exercise or par price (GOTO's 2). The Stockbit page says a logged-in `--provider stockbit` quote has no `as_of`.
