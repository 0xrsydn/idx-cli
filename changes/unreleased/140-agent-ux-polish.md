### Improvements

- `idx ownership search` and MCP `search_investors` match every word of the query in any order, so `SALIM ANTHONI` finds `ANTHONI SALIM`. Exact names, exact aliases and name prefixes still rank first, then the whole query in order, then the words in any order. Search operators such as `OR`, `-` and `*` are plain text. (#140)
- `idx ownership entity` and MCP `get_investor_holdings` still show the best match, but when a name matches several investors and is not a single exact name or alias match (including when multiple investors share an exact match), a warning names up to five others (`"thohir" matches more than one investor; these are the holdings of "GARIBALDI THOHIR". Others that match: "TRINUGRAHA THOHIR"...`). (#140)
- `screen_stocks` and `stocks screen` warn when every returned stock last traded over a week ago, naming the newest quote's date, since MSN's list is then out of date. (#140)

### Bug Fixes

- The stale-news warning on `stocks news` and MCP `get_company` news now judges the news about the company itself: fresh general market news no longer hides company news that is weeks old. (#140)

### Output Changes

- The stale-news warning reads `the newest item about the company from MSN is from ...`. When MSN returns only general market news for a stock, `stocks news` and `get_company` now warn `MSN has no news about BBCA.JK itself: every item is general market news, the newest from ...`, however fresh that news is. (#140)
- MCP `get_investor_holdings` and `screen_stocks` can return the new warnings above in `warnings`; the response shapes are unchanged. The `search_investors` `query` and `get_investor_holdings` `entity` descriptions now say how names match. (#140)
