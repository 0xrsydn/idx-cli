//! Two KSEI releases of a small register, for `idx_core::ownership::db`:
//! written through idx-core's v4 path, or as a v1 database before the
//! entity migrations.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use ephyra::{Gen, gens};
use idx_core::error::IdxError;
use idx_core::ownership::db::{
    SCHEMA_V1, ensure_schema, insert_ksei_holdings, insert_release, upsert_ticker,
    write_ksei_release,
};
use idx_core::ownership::entities::resolve_entity;
use idx_core::ownership::types::{KseiHolding, OwnershipRelease, OwnershipSource};
use rusqlite::{Connection, params};

/// Holder spellings as KSEI printed them across releases: punctuation,
/// apostrophe, `PT` and space variants of the same holders, and a web
/// address.
pub const NAMES: [&str; 14] = [
    "DRS LO KHENG HONG",
    "DRS. LO KHENG HONG",
    "AGUNG ALAM ANUGRAH PT",
    "AGUNG ALAM ANUGRAH, PT",
    "PT AGUNG ALAM ANUGRAH",
    "INTRACO PENTA .",
    "INTRACO PENTA",
    "O'NEIL CAPITAL",
    "ONEIL CAPITAL",
    "TOKO PEDIA",
    "TOKOPEDIA",
    "BANK CENTRAL ASIA TBK",
    "TOKOPEDIA.COM",
    "Bank Central Asia Tbk.",
];
pub const TICKERS: [&str; 3] = ["BBCA", "DILD", "TLKM"];
pub const FROM_DATE: &str = "2026-09-30";
pub const TO_DATE: &str = "2026-10-31";

/// One register cell: (ticker, holder spelling, stake in the earlier
/// release, stake in the later one), stakes in basis points. A later cell
/// for the same ticker and spelling replaces an earlier one, so every list
/// is a valid register.
pub type Cell = (usize, usize, Option<u16>, Option<u16>);
/// The register, and which spellings were resolved to an entity.
pub type Register = (Vec<Cell>, [bool; NAMES.len()]);

#[ephyra::generator(metrics = register_metrics)]
pub fn registers() -> impl Gen<Value = Register> {
    let stake = || gens::option(gens::int(1u16..=10_000));
    (
        gens::vec((
            gens::int(0..=TICKERS.len() - 1),
            gens::int(0..=NAMES.len() - 1),
            stake(),
            stake(),
        ))
        .len(0..=24),
        std::array::from_fn(|_| gens::bool_with(0.75)),
    )
}

/// `cells`: raw cells; `held before`, `held after`: distinct holdings in
/// each release (0 makes `query_changes` refuse the date).
fn register_metrics(r: &Register, _size: usize) -> Vec<(&'static str, f64)> {
    let book = Book::of(r);
    vec![
        ("cells", r.0.len() as f64),
        ("held before", book.from.len() as f64),
        ("held after", book.to.len() as f64),
    ]
}

/// The register as stakes per release, keyed by (ticker, spelling).
#[derive(Debug, Clone, Default)]
pub struct Book {
    pub from: BTreeMap<(usize, usize), i64>,
    pub to: BTreeMap<(usize, usize), i64>,
    pub resolved: [bool; NAMES.len()],
}

impl Book {
    pub fn of((cells, resolved): &Register) -> Self {
        let mut book = Book {
            resolved: *resolved,
            ..Book::default()
        };
        for (ticker, name, from, to) in cells {
            let key = (*ticker, *name);
            for (side, stake) in [(&mut book.from, from), (&mut book.to, to)] {
                match stake {
                    Some(bps) => side.insert(key, i64::from(*bps)),
                    None => side.remove(&key),
                };
            }
        }
        book
    }

    /// Basis points held per ticker in one release.
    pub fn per_ticker(side: &BTreeMap<(usize, usize), i64>) -> BTreeMap<&'static str, i64> {
        let mut out = BTreeMap::new();
        for ((ticker, _), bps) in side {
            *out.entry(TICKERS[*ticker]).or_insert(0) += bps;
        }
        out
    }
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap_or(NaiveDate::MIN)
}

fn holding(
    ticker_id: i64,
    entity_id: Option<i64>,
    name: &str,
    bps: i64,
    date: &str,
    sha: &str,
) -> KseiHolding {
    KseiHolding {
        id: 0,
        ticker_id,
        entity_id,
        raw_investor_name: name.to_string(),
        investor_type: None,
        locality: None,
        nationality: None,
        domicile: None,
        holdings_scripless: bps * 1_000,
        holdings_scrip: 0,
        total_shares: bps * 1_000,
        percentage_bps: bps,
        report_date: day(date),
        release_sha256: sha.to_string(),
    }
}

fn release(sha: &str, date: &str, rows: usize, imported_at: i64) -> OwnershipRelease {
    OwnershipRelease {
        id: 0,
        source_url: None,
        sha256: sha.to_string(),
        as_of_date: day(date),
        row_count: rows,
        imported_at,
    }
}

fn sides(book: &Book) -> [(&BTreeMap<(usize, usize), i64>, &str, &str, i64); 2] {
    [
        (&book.from, "from-sha", FROM_DATE, 1),
        (&book.to, "to-sha", TO_DATE, 2),
    ]
}

/// The register as idx-core writes it today: a fresh (v4) database,
/// spellings resolved with `resolve_entity`, releases written with
/// `write_ksei_release`.
pub fn current_database(book: &Book) -> Result<Connection, IdxError> {
    let conn = Connection::open_in_memory().map_err(db)?;
    ensure_schema(&conn)?;
    let tickers = tickers(&conn)?;
    let mut entities = BTreeMap::new();
    for (name, resolved) in NAMES.iter().zip(book.resolved) {
        if resolved {
            entities.insert(*name, resolve_entity(&conn, name, OwnershipSource::Ksei)?);
        }
    }
    for (side, sha, date, imported_at) in sides(book) {
        let rows: Vec<KseiHolding> = side
            .iter()
            .map(|((t, n), bps)| {
                holding(
                    tickers[*t],
                    entities.get(NAMES[*n]).copied(),
                    NAMES[*n],
                    *bps,
                    date,
                    sha,
                )
            })
            .collect();
        if !rows.is_empty() {
            write_ksei_release(
                &conn,
                &release(sha, date, rows.len(), imported_at),
                &rows,
                false,
            )?;
        }
    }
    Ok(conn)
}

/// The register as an idx-core of schema v1 left it: one entity per
/// resolved spelling, named as printed, and releases inserted without any
/// merging.
pub fn v1_database(book: &Book) -> Result<Connection, IdxError> {
    let conn = Connection::open_in_memory().map_err(db)?;
    conn.execute_batch(SCHEMA_V1).map_err(db)?;
    conn.pragma_update(None, "user_version", 1).map_err(db)?;
    let tickers = tickers(&conn)?;
    let mut entities = BTreeMap::new();
    for (name, resolved) in NAMES.iter().zip(book.resolved) {
        if resolved {
            conn.execute(
                "INSERT INTO entities (canonical_name, created_at, updated_at) VALUES (?1, 0, 0)",
                params![name],
            )
            .map_err(db)?;
            let id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO entity_aliases (entity_id, raw_name, source, confidence, method)
                 VALUES (?1, ?2, 'ksei', 1.0, 'exact')",
                params![id, name],
            )
            .map_err(db)?;
            entities.insert(*name, id);
        }
    }
    for (side, sha, date, imported_at) in sides(book) {
        let rows: Vec<KseiHolding> = side
            .iter()
            .map(|((t, n), bps)| {
                holding(
                    tickers[*t],
                    entities.get(NAMES[*n]).copied(),
                    NAMES[*n],
                    *bps,
                    date,
                    sha,
                )
            })
            .collect();
        if !rows.is_empty() {
            insert_release(&conn, &release(sha, date, rows.len(), imported_at))?;
            insert_ksei_holdings(&conn, &rows)?;
        }
    }
    Ok(conn)
}

fn tickers(conn: &Connection) -> Result<Vec<i64>, IdxError> {
    TICKERS
        .iter()
        .map(|code| upsert_ticker(conn, code, None))
        .collect()
}

fn db(e: rusqlite::Error) -> IdxError {
    IdxError::DatabaseError(e.to_string())
}
