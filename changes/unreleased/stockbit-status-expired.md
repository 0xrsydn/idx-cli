### Bug Fixes

- `idx stockbit status` and the MCP `stockbit_status` tool no longer report a Stockbit session whose access and refresh tokens have both expired as logged in; the table says `no (session expired)` and tells you to run `idx stockbit login` again. A session with an expired access token but a live refresh token still counts as logged in.
- idx-mcp tells agents to call the `stockbit_login` tool, rather than to run `idx stockbit login`, when a Stockbit session is missing, expired or refused.

### Output Changes

- `stockbit status` JSON and `stockbit_status` now set `logged_in` only while a token is unexpired, and add `expired: true` when a stored or seeded session has no unexpired token; `expired` is absent otherwise.
- `stockbit_status` adds `next` when there is no usable session and no sign-in is waiting, saying to call `stockbit_login`.
- idx-mcp `AUTHERROR` messages and `warnings` about the Stockbit session say `call stockbit_login` where the CLI says ``run `idx stockbit login` ``; the CLI's messages and error codes are unchanged.
