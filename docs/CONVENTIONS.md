# Conventions

## Design Philosophy

### Schema-Driven Development
Define data types FIRST, then build logic around them. Types are the spec.

```rust
// ✅ Good: rich type with documented fields, integer precision
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KseiHolding {
    /// Ownership percentage in basis points: 41.10% → 4110.
    pub percentage_bps: i64,
    /// Total shares held (absolute count).
    pub total_shares: i64,
}

// ❌ Bad: stringly-typed, float precision
pub struct Holding {
    pub percentage: f64,       // what unit? what precision?
    pub shares: String,        // why string?
}
```

### Functional Approach
Parse/transform functions are **pure**: take input, return `Result<T, IdxError>`, no side effects.

```rust
// ✅ Good: pure function, testable in isolation
pub fn parse_id_number(s: &str) -> Result<i64, IdxError> { ... }
pub fn normalize_name(raw: &str) -> String { ... }
pub fn parse_quote_from_str(symbol: &str, raw: &str) -> Result<Quote, IdxError> { ... }

// ❌ Bad: function with side effects, hard to test
pub fn fetch_and_save_quote(symbol: &str) -> Result<(), IdxError> { ... }
```

### Types Over Primitives
Use newtypes, enums, and rich structs. Avoid `String` where a domain type exists.

```rust
// ✅ Good
pub struct InvestorTypeCode(pub String);
pub enum Locality { Local, Foreign }
pub enum FlowSignal { Holder, Buyer, Seller, NewPosition, Exited }

// ❌ Bad
pub type InvestorType = String;
pub type Locality = String;
```

## Naming

### Files
- `types.rs` — domain data types for a module
- `mod.rs` — module declarations and re-exports
- `client.rs` — HTTP client code
- `map.rs` / `parse.rs` — response mapping / parsing functions
- `raw_types.rs` — raw API response shapes (before normalization)

### Functions
- `parse_*` — deserialize raw data into domain types
- `normalize_*` — clean/transform data (names, numbers, dates)
- `resolve_*` — lookup/match entities
- `query_*` — read from database
- `fetch_*` — HTTP requests to external APIs
- `render_*` — output formatting (tables, JSON)
- `handle` — CLI command dispatch entry point

### Types
- `*Raw` / `*RawRow` — pre-normalization data (strings from API/PDF)
- `*Holding` — ownership fact row
- `*Metrics` — computed analytics
- `*Row` — display-ready composite type
- `*Args` — clap command arguments

## Patterns

### Provider Trait Pattern
```rust
pub trait QuoteProvider {
    fn quote(&self, symbol: &str) -> Result<Quote, IdxError>;
}

// Factory function, not direct construction
pub fn default_provider(kind: ProviderKind) -> Box<dyn MarketDataProvider> { ... }
```

### Parse Pipeline Pattern
```rust
// Raw API response → domain type, always via parse function
let raw: &str = &response_body;
let quote = yahoo::parse_quote_from_str("BBCA.JK", raw)?;
```

### DB Function Pattern
```rust
// Take &Connection, caller manages lifetime. Use transactions for bulk.
pub fn insert_ksei_holdings(conn: &Connection, holdings: &[KseiHolding]) -> Result<usize, IdxError> { ... }
pub fn query_ticker_holdings(conn: &Connection, code: &str) -> Result<TickerOwnership, IdxError> { ... }
```

### Error Propagation
```rust
// Map external errors to IdxError variants
let conn = Connection::open(path)
    .map_err(|e| IdxError::DatabaseError(e.to_string()))?;
```

## Integer Precision
- **Percentages:** basis points (i64). `41.10%` → `4110`
- **Shares:** absolute count (i64). No floats.
- **Prices:** `Price`, a fixed-point amount in ten-thousandths of its currency,
  rounded from float at the parse boundary: IDR to whole rupiah, index levels
  (`^JKSE`) to two decimals or Yahoo's `priceHint`, other currencies to
  Yahoo's `priceHint` or four decimals. A whole `Price` serializes as a JSON
  integer, so IDX output reads `9875`, never `9875.0`. IDX-only types (order
  book, broker and flow figures) keep whole IDR in `i64`.
- **Money (USD):** whole dollars (i64) for Bing data.

## Comments
Code carries its own explanation, because comments drift from the code they
describe and nothing checks them. Comments are banned in Rust sources;
`crates/idx-cli/tests/comments.rs` enforces it.

- **Where the "why" goes instead:** a test whose name or assertion message
  states the rule (it fails when the rule breaks); a function, constant or
  variable name; a type that makes the wrong state unrepresentable; an error
  message the user sees. Cross-cutting architecture goes in `docs/`.
- **Rendered doc comments are data, not comments:** `///` on items deriving
  clap's `Parser`/`Args`/`Subcommand`/`ValueEnum` or schemars' `JsonSchema`
  becomes `--help` text or an MCP schema, so the lint exempts it.
- **Ratchet:** `crates/idx-cli/tests/comment_baseline.txt` holds each file's
  remaining comment lines. A file may not exceed its count, and a lower count
  must be locked in with `IDX_UPDATE_COMMENT_BASELINE=1 cargo test -p idx-cli
  --test comments`. Never raise a count to make a change pass.
- **Cleanup:** `/delete-comment` (`.claude/skills/delete-comment/SKILL.md`).

## Testing
- **Canonical verification:** `nix flake check -L` locally and before pushing; CI uses the same gate. Do not repeat full Cargo build/lint/test runs after a successful flake check.
- **Focused debugging:** use `nix develop --command cargo test <filter>` when iterating on one failure.
- **Unit tests:** retain precise parser, normalization, calculation, and boundary regressions; avoid pinning incidental wording, enum counts, or internal wiring.
- **Integration tests:** prefer CLI workflows, real temporary/in-memory SQLite, and deterministic local provider fixtures for user-visible contracts and state transitions.
- **Output contracts:** parse JSON from stdout on success and stderr on failure; errors must leave stdout empty. Assert meaningful values, types, and stable error codes rather than substrings or diagnostic wording.
- **Stateful workflows:** compare cached data across offline/failure transitions, and verify failed snapshot updates preserve both database bytes and query results. Put behavioral coverage in `tests/cli.rs`, not shell smoke.
- **Property tests:** code that takes untrusted input or decides what may be overwritten gets a `mod properties` beside its unit tests, written with `proptest`: the sign-in page's request parser and cross-site check, pasted sessions, the refresh-token model, the snapshot replacement rules, the ownership parsers (XLSX, PDF stext, archive TXT) and the MSN, Yahoo and Stockbit response parsers. State the rule as the test name and draw from small pools (three dates, four hashes) so equal values collide often; when a boundary matters (the 35-day cadence), draw near it most of the time. Two shapes recur: a generated input must read back as what generated it, and a mutated fixture must parse within the type's rules or fail. `crate::mutation` edits fixture text, bytes and JSON trees, and `broken_rule()` on `KseiHoldingDraft`, `Quote`, `Ohlc`, `OrderBook`, `Intraday` and `Fundamentals` states what any parsed value must satisfy. Check a new property by planting the bug it guards against; a rule that a mutated fixture never reaches needs inputs drawn closer to valid. A failure prints its minimal input and writes it to `crates/idx-core/proptest-regressions/`; commit that file with the fix so the case stays a test. `PROPTEST_CASES=5000 cargo test properties` digs deeper, and `PROPTEST_RNG_SEED=<n>` replays a run. Races the sequential model cannot show (the session lock) get a threaded test that repeats a real interleaving; a small, fixed set of states (what a crashed sync leaves on disk) gets an exhaustive table instead.
- **Fixtures:** `tests/fixtures/*.json` — real API responses, sanitized
- **No live API calls in CI** — `IDX_USE_MOCK_PROVIDER=1` selects the fixture-backed mock provider, which exists only when idx-core's `testing` feature is on (idx-cli enables it as a dev-dependency, so `cargo test` has it and release builds do not)
- **Test naming:** `test_<function>_<scenario>` (e.g., `test_parse_id_number_with_dots`)
- **Coverage over counts:** replacing redundant unit assertions with stronger integration scenarios must retain meaningful error, boundary, and data-integrity coverage.

## Git / VCS
- Push via `nix develop --command git push` (for prek hooks)
- Branch naming: `feat/<name>`, `fix/<name>`, `docs/<name>`
- Commit messages: conventional commits (`feat:`, `fix:`, `refactor:`, `docs:`)
- Changelog: a PR that changes what users or agents see adds one entry file,
  `changes/unreleased/<branch-name>.md`, rather than editing `CHANGELOG.md`, so
  stacked PRs never conflict. See [changes/README.md](../changes/README.md).
