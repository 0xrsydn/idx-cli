### Improvements

- idx-mcp keeps one set of HTTP clients for its whole life instead of building them for every tool call, so calls reuse open connections and skip repeated TLS handshakes. MSN data comes from one client instead of eight. (#138)
- `get_company` fetches its sections and `analyze_stock` its analyses at the same time, and `stocks compare` and `compare_stocks` fetch up to four tickers at once. Output order, partial `errors`/`failures` and `warnings` are unchanged. (#138)

### Bug Fixes

- While IPOT stays down, idx waits longer between checks: 60 s, then 120 s, 300 s and 600 s at most, back to normal on IPOT's first answer. A check after a cooldown is a single request with no retry on a 5xx, and while one call checks, others answer `PROVIDERUNAVAILABLE` at once instead of each stalling 5 to 30 s. (#138)

### Output Changes

- The `PROVIDERUNAVAILABLE` message during an IPOT cooldown now gives the current wait and the seconds left (`idx waits 120 s before asking IPOT again, 95 s left`), with `down N times in a row` once the wait has grown. While another call is checking IPOT it reads `idx is asking IPOT now whether it is back`. A single-try failure reads `on 1 try`. (#138)
