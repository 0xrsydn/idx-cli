# AGENTS.md

`idx` (CLI) and `idx-mcp` (MCP server) over the `idx-core` library: Indonesian
stock market data and KSEI shareholder ownership.

## Gate

`nix flake check -L` runs fmt, clippy with the repo's lints, every test, the
golden files, the changelog format, the comment ratchet and the generated web
pages. When it fails, read the failure: each check says how to fix it. For a
quick loop, run `nix develop --command cargo test <name>`.

## What the checks cannot catch

1. Change the golden files (`crates/*/tests/golden`) only for an output change
   you mean to make. Regenerate them with `UPDATE_GOLDEN=1` and get the user's
   approval. Never edit them to make a test pass.
2. If you change behaviour that reaches an upstream, run
   `scripts/live-smoke.sh --compare <older idx>` and report its summary. List
   BLOCKED (IDX 403) cases on their own; they are not passes.
3. If users or agents can see the change, add
   `changes/unreleased/<branch>.md` (see `changes/README.md`). Put any change
   to JSON, MCP results or error codes under `Output Changes`.
4. Put upstream behaviour you discover (endpoint quirks, limits, dates seen) in
   `docs/`. Say everything else in code: names, types, tests. Don't write
   comments.
