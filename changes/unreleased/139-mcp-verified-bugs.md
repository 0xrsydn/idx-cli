### Bug Fixes

- Ownership lookups (`get_shareholders`, `ownership ticker`, and `ownership flow`) now strip a `.JK` suffix and normalize case/whitespace like `ownership changes` and market tools, so `BBCA.JK` no longer fails with `SYMBOLNOTFOUND`. (#139)
- Yahoo history parsing now emits a warning naming the count and dropped dates whenever bars with missing OHLC fields are skipped (such as an index bar returning a null close), instead of only warning in verbose mode. Today's not-yet-traded empty bar stays verbose-only. (#139)
- `idx-mcp` tool schemas no longer emit `"default": null` on optional fields whose JSON Schema `type` does not allow `null`, keeping strict MCP clients happy. (#139)
- `idx-mcp --public` now rewrites tool and parameter descriptions for `get_quotes`, `get_broker_summary`, `analyze_bandar`, and `get_foreign_flow` (and narrows `get_foreign_flow.source` to `["ipot"]`) so public callers are not told about unavailable local/Stockbit features. (#139)

### Output Changes

- `idx-mcp` parameter deserialization errors (wrong type, missing required field, or unknown field) now return a structured `{error: true, code: "INVALIDINPUT", message}` error instead of plain text without `structuredContent`. (#139)
- `idx-mcp` tool schemas drop `"default": null` from optional non-nullable fields; `required` lists and accepted arguments are unchanged. (#139)
- `idx-mcp` and `idx` history calls now surface a `warnings` entry when Yahoo returns incomplete historical bars and drops them. (#139)
