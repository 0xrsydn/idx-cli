### Improvements

- When MSN returns a behind-session quote (`behind_session: true`) for an unhalted IDX stock outside `--offline` mode, `idx` and `idx-mcp` now check Yahoo's cached quote and serve it (`source: "yahoo"`) whenever Yahoo has a strictly newer trade in the current session. On exchange holidays, non-traded stocks, or Yahoo errors, MSN's quote is kept unchanged. (#142)

### Bug Fixes

- `idx-mcp` tool schemas for `screen_stocks.limit`, `get_foreign_flow.days`, `search_investors.limit`, and `get_ownership_changes.limit` now declare `minimum: 1` and their exact runtime `maximum` (`200`, `60`, `100`, and `300`) instead of `minimum: 0` with no upper bound. (#142)
- `idx-mcp` parameter deserialization `INVALIDINPUT` messages no longer repeat their prefix (`"invalid input: invalid arguments: ..."` now reads `"invalid input: ..."`). (#142)

### Output Changes

- `stocks quote` and MCP `get_quotes` with the default MSN provider may return `source: "yahoo"` with `behind_session: false` during trading hours when MSN lags a session behind Yahoo. (#142)
- `idx-mcp` input schemas tighten `minimum` to `1` and add `maximum` on `screen_stocks.limit`, `get_foreign_flow.days`, `search_investors.limit`, and `get_ownership_changes.limit`. (#142)
- `idx-mcp` `INVALIDINPUT` parameter deserialization messages drop the redundant `invalid arguments: ` prefix. (#142)
