# Design

Decisions the code cannot show by itself; behavior is in the tests.

## idx-core and its frontends

- `idx-core` is the only way this project gets market, financial and investor
  data; `idx`, `idx-mcp` and any later frontend stay thin over it.
- Two access patterns, kept visibly separate: live data (market, financial) is
  fetched and cached by TTL; local data (ownership) is read from SQLite filled
  by `sync` or `import`, and its queries never touch the network.
- Every upstream is unofficial or scraped and changes without notice. Report
  which source answered and how fresh it is; never present stale or fallback
  data as current.
- The API is blocking (`ureq`, `rusqlite`). Async frontends call it through
  `spawn_blocking`; revisit only if an HTTP frontend needs high concurrency.
  No async rewrite of the providers, and no hosted service.
- A long-lived frontend keeps one `Idx`, which builds each HTTP client once
  and reuses its connections. Independent sections and symbols fan out on
  scoped threads (`runtime::fan_out`), which hand their warnings back in
  input order. IPOT calls stay sequential, so an outage costs one request.
- An agent never reads the MCP server's stderr, so idx-mcp returns a call's
  warnings in the result.

## Types

- Define the data types first; they are the spec. Prefer a domain type
  (newtype, enum, struct) over `String` or a bare number.
- Share counts are whole numbers, never floats.

## CLI output for agents

- The CLI is a Unix filter first and a pretty terminal tool second: agents
  drive it through a shell and pipe it into `jq`, `grep` and Python.
- idx can only tell whether stdout is a terminal, not whether an agent is
  calling, and harnesses often run commands in a pseudo-terminal. So the
  default is JSON everywhere; a human asks for tables with `--table` (or
  `-o table`, or `general.output = "auto"` for tables in a terminal only).
  Tables cost 2-5x the bytes of JSON.
- No `{data, meta}` wrapper in CLI JSON, so `jq` paths stay short and JSONL
  works per record. Freshness goes through MCP; the CLI keeps its stderr
  stale-cache warning.

## idx-mcp

- Tools are grouped by the question an agent asks, not one per CLI command,
  to keep the tool list short.
- Every list and count input is capped, so a misbehaving or prompt-injected
  agent cannot turn one call into unbounded upstream traffic, and pages stay
  under the ~40 KB that overflows some agents' tool output.

## Testing

- Unit tests keep precise parser, normalization, calculation and boundary
  regressions; they do not pin incidental wording, enum counts or wiring.
- Prefer CLI workflow tests with real temporary SQLite and local fixtures for
  user-visible contracts. Assert values, types and error codes, not wording.
- Stateful workflows: compare cached data across offline and failure
  transitions; a failed snapshot update must keep the database bytes and query
  results.
- Code that takes untrusted input or decides what may be overwritten gets a
  `mod properties` with `proptest`. Name the test after the rule. Draw from
  small pools so equal values collide, and near a boundary when one matters.
  Two shapes recur: a generated input reads back as what generated it; a
  mutated fixture parses within the type's rules or fails. Prove a new
  property by planting the bug it guards against. Commit the
  `proptest-regressions/` file with the fix.
- Races a sequential model cannot show get a threaded test that repeats a real
  interleaving; a small fixed set of states gets an exhaustive table.
- Fixtures are real responses, sanitized.
- When consolidating tests, keep error, boundary and data-integrity coverage;
  counts do not matter.
- Commit messages are conventional commits (`release:` for version bumps).

## Live checks

- IDX sits behind Cloudflare and returns `403` to many datacenter IPs,
  GitHub-hosted runners included. Run IDX cases from a network IDX accepts.
- `scripts/live-smoke.sh` never seeds a Stockbit login into its isolated
  configs: a copied refresh token would rotate and retire the real one. With a
  session, the Stockbit cases share your session file under its lock.
- Build the old side of `--compare` with
  `nix build "git+file://$PWD?ref=main" -o old`.
- `tests/agents/agent-smoke.sh` on NixOS: Hermes Agent swaps a bare `npx` for
  a generic-Linux Node that NixOS cannot load; use `nix develop .#agents-fhs`.
  Hermes logs server stderr to `$HERMES_HOME/logs/mcp-stderr.log`.
- A wrapper that pins `XDG_*` paths (such as a Nix `opencode2` wrapper)
  defeats the agent smoke test's isolated configs; put the plain binary first
  on `PATH`.

## Releasing

- A version number can never be republished.
- `npm publish` needs the owner's two-factor approval (browser or `--otp`).
