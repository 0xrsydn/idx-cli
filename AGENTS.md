# AGENTS.md

`idx-cli` is a Rust CLI (binary `idx`) for Indonesian stock market analysis
(`stocks`) and KSEI shareholder ownership (`ownership`), plus an MCP server
(binary `idx-mcp`) over the same library.

## Navigation
```text
crates/idx-core/            library: all data access and analysis
├── src/client.rs           Idx entry point, CachePolicy, Fetched<T>
├── src/{market,financial,investor}.rs   domain APIs over providers and the DB
├── src/api/                providers: msn/ (default), yahoo/ (history/OHLCV)
├── src/analysis/           technical, fundamental, signals
├── src/ownership/          xlsx + pdf parsers, archive (ZIP/TXT), remote discovery,
│                           snapshot sync, db (SQLite/FTS5), entities, search, graph
├── src/{cache,config,error,curl_impersonate}.rs, lib.rs (runtime)
└── tests/fixtures/         shared fixtures (also read by the mock provider)
crates/idx-cli/             binary `idx`
├── src/cli/                clap commands: stocks, ownership, config, cache
├── src/config.rs           IdxConfig: output format and color resolution
├── src/output/             table.rs, json.rs, style.rs
└── tests/                  cli.rs (behavior), golden.rs + golden/ (output parity)
crates/idx-mcp/             binary `idx-mcp`: stdio MCP tools (server.rs), inputs (params.rs)
└── tests/mcp.rs            JSON-RPC over stdio against the mock provider
tests/agents/               opt-in agent smoke test: real coding agents against idx-mcp
web/                        website + user docs (Astro Starlight, bun); deployed by Cloudflare Pages
scripts/                    smoke, installer, and ownership snapshot publisher
```

Docs:
- `docs/ARCHITECTURE.md`: providers, ownership ingest/discovery, error and output contract
- `docs/CONVENTIONS.md`: types, naming, testing, and git rules
- `docs/OWNERSHIP_SYNC.md` / `docs/OWNERSHIP_PUBLISH.md`: snapshot consumer contract / maintainer publishing
- `docs/SMOKE.md`: Nix checks, test layout, and the live drift check
- `docs/DESIGN.md`: idx-core / idx-mcp design and parity gates
- `docs/STOCKBIT.md`: Stockbit session endpoints and the design of features on them
- `docs/IDX_NEWS.md`: news sources research (IDX disclosures, Google News, Yahoo) and a proposed publisher design
- `ROADMAP.md`: open work
- `CHANGELOG.md` / `changes/README.md`: released changes / how a PR adds its entry

## Rules
1. Keep data access provider-driven; no ad hoc fetches in `cli/`.
2. Keep parse/normalize functions pure.
3. Tests use fixtures and `IDX_USE_MOCK_PROVIDER=1` (needs idx-core's `testing`
   feature, on under `cargo test`); never hit the live network.
4. Output contract: tables on stdout, one JSON document with `-o json`, errors
   on stderr (JSON-shaped in JSON mode), stdout empty on failure.
5. Keep ownership queries (`releases`, `ticker`, `changes`, ...) working across
   every ingest path: XLSX, legacy PDF, archive ZIP/TXT, and snapshot sync.
6. `ownership import --fetch-bing` is intentionally unsupported.
7. Output parity is a contract: never edit golden files to make a change pass.
   After changing CLI behavior, run the live check and report its summary;
   report IDX `403`s explicitly rather than counting them as passes.
8. A PR that changes what users or agents see adds
   `changes/unreleased/<branch-name>.md` (format in `changes/README.md`);
   `Output Changes` lists any change to JSON, MCP results or error codes.
9. No comments. Say it in code: a name, a type, a test, an assertion message;
   architecture goes in `docs/`. `crates/idx-cli/tests/comments.rs` ratchets
   per-file counts down (doc comments clap or schemars render are exempt);
   `/delete-comment` runs the cleanup.

## Enforced

| Rule | What fails when it breaks |
| --- | --- |
| A suspended or delisted IDX listing, and an intraday chart with no trades and no last-trade time, is `behind_session`. A trading listing with no timestamp is not. | `market::tests::a_suspended_or_delisted_page_with_no_last_trade_time_is_behind_the_session` |

## Verify
```bash
nix flake check -L                       # canonical gate (fmt, clippy, tests, package)
nix develop --command cargo test <name>  # focused loop
scripts/live-smoke.sh --compare <old>    # live drift check, A/B against an older build
tests/agents/agent-smoke.sh              # after changing idx-mcp tools: real agents, opt-in
nix develop .#web --command sh -c 'cd web && bun install && bun run build'   # website
```

## Website
User-facing docs live in `web/src/content/docs/`; `docs/` is for maintainers.
When CLI help or idx-mcp tools change, regenerate the reference pages
(`web/scripts/gen-cli-reference.sh <idx>` and `web/scripts/gen-mcp-tools.sh
crates/idx-mcp/tests/golden/tools.json`); `nix flake check` fails until you do.
