### Improvements

- `stocks quote` and MCP `get_quotes` now preserve `market_cap`, `market_cap_currency`, `avg_volume`, `dividend_yield_pct`, and 52-week range bounds from MSN when Yahoo catches up on a lagging quote (filling any `None` fields Yahoo's chart endpoint omits). (#143)
- `stocks quote` and MCP `get_quotes` fetch up to four symbols at once on MSN and Yahoo (instead of sequentially), cutting cold multi-ticker quote latency while keeping input order and block/rate-limit short-circuiting unchanged. (#143)

### Output Changes

- `idx-mcp` `INVALIDINPUT` messages for bad integer arguments now read `expected a non-negative whole number` instead of exposing Rust type names (`expected usize`, `expected u8`, etc.). (#143)
