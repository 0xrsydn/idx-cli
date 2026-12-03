### Bug Fixes

- `ownership entity` and `get_investor_holdings` report an unknown investor as not found instead of a parse error, and so do `ownership graph` for an unknown root and `ownership resolve merge` for an unknown entity id. (#102)
- An index such as `^JKSE` keeps its own name in quotes, intraday, technical reports and errors instead of gaining an exchange suffix (`^JKSE.JK`); `^JKSE.JK` typed by hand still names the index. (#102)
- Weekly and monthly history no longer ends with a stray bar dated today that holds only today's session: Yahoo's live row is folded into its week or month, so every bar is dated by its Monday or the 1st and the last one counts the whole period so far. (#102)

### Output Changes

- An unknown investor (`ownership entity`, `get_investor_holdings`), graph root or merge id now fails with `SYMBOLNOTFOUND` and exit code 3 instead of `PARSEERROR` and exit code 1; a known ticker with no holders (for the chosen `--source`) fails with `NOMARKETDATA` and exit code 3 instead of `PARSEERROR`. (#102)
- The `symbol` of an index in JSON and MCP results (`quote.symbol` from `get_intraday`, `symbol` in technical reports and `compare_stocks` failures) is `^JKSE`, not `^JKSE.JK`; a broker summary or foreign flow asked of an index fails at once with `UNSUPPORTED` instead of timing out upstream. (#102)
- History bars of IDX stocks and indices whose day, week or month has not closed yet carry `"partial": true` in JSON, `get_price_history` and JSONL, and `(partial)` beside the date in the table; closed bars have no `partial` field. (#102)
