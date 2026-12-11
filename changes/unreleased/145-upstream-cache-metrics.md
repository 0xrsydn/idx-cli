### Improvements

- idx-mcp's `/metrics` adds `idx_mcp_cache_lookups_total{source,bucket,outcome}` (`hit`, `fetched`, `stale`, `failed`), `idx_mcp_upstream_failures_total{source,code}` and `idx_mcp_upstream_rate_limited_total{source}`, which counts every HTTP 429 from MSN, Yahoo or IPOT, retried ones included. A hosted server can chart its cache hit ratio and the load each provider sees, and alert when a provider starts limiting its IP. (#145)
