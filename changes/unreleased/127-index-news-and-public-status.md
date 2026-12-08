### Bug Fixes

- `stocks news` and MCP `get_company` for an index (`IHSG`/`^JKSE`, `LQ45`) now fail with `UNSUPPORTED` ("indices do not have news") instead of `SYMBOLNOTFOUND`, matching the other five company sections so default `get_company` calls on an index no longer report `SYMBOLNOTFOUND`. (#127)

### Output Changes

- `stocks news` and default `get_company` calls for an index (`IHSG`/`^JKSE`, `LQ45`) now return `UNSUPPORTED` instead of `SYMBOLNOTFOUND`. (#127)
- `idx-mcp --public` now omits `db_path` from `ownership_status` responses so the server's local database path is not exposed to public callers; non-public MCP and CLI output are unchanged. (#127)
