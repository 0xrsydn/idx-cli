### Bug Fixes

- `ownership entity` and `get_investor_holdings` report an unknown investor as not found instead of a parse error, and so do `ownership graph` for an unknown root and `ownership resolve merge` for an unknown entity id. (#102)

### Output Changes

- An unknown investor (`ownership entity`, `get_investor_holdings`), graph root or merge id now fails with `SYMBOLNOTFOUND` and exit code 3 instead of `PARSEERROR` and exit code 1; a known ticker with no holders (for the chosen `--source`) fails with `NOMARKETDATA` and exit code 3 instead of `PARSEERROR`. (#102)
