//! `idx_core::ownership::db`: `query_changes` conserves stakes, and the
//! v1 -> v4 entity migration keeps every holding while merging spellings.

use std::collections::{BTreeMap, BTreeSet};

use idx_core::error::ErrorCode;
use idx_core::ownership::db::{ensure_schema, query_changes};
use idx_core::ownership::entities::canonical_entity_name;
use idx_core::ownership::types::{ChangeRow, ChangeType};
use idx_verify::ownership_db::{
    Book, FROM_DATE, Register, TO_DATE, current_database, registers, v1_database,
};
use rusqlite::Connection;

/// Each row is internally consistent, and per ticker the stakes before plus
/// every delta equal the stakes after.
fn assert_conserved(book: &Book, changes: &[ChangeRow]) {
    let mut net: BTreeMap<&str, i64> = BTreeMap::new();
    for row in changes {
        let (old, new) = (row.old_bps.unwrap_or(0), row.new_bps.unwrap_or(0));
        assert_eq!(row.delta_bps, new - old, "{row:?}");
        assert_ne!(
            row.delta_bps, 0,
            "an unchanged stake is not a change: {row:?}"
        );
        let expected = match (row.old_bps, row.new_bps) {
            (None, Some(_)) => ChangeType::New,
            (Some(_), None) => ChangeType::Exited,
            (Some(o), Some(n)) if n > o => ChangeType::Increased,
            (Some(_), Some(_)) => ChangeType::Decreased,
            (None, None) => panic!("a change with no stake on either side: {row:?}"),
        };
        assert_eq!(row.change_type, expected, "{row:?}");
        *net.entry(row.ticker_code.as_str()).or_default() += row.delta_bps;
    }
    let (before, after) = (Book::per_ticker(&book.from), Book::per_ticker(&book.to));
    let tickers: BTreeSet<&str> = before.keys().chain(after.keys()).copied().collect();
    for ticker in tickers {
        let old = before.get(ticker).copied().unwrap_or(0);
        let new = after.get(ticker).copied().unwrap_or(0);
        let delta = net.get(ticker).copied().unwrap_or(0);
        assert_eq!(
            old + delta,
            new,
            "{ticker}: {old} bps + changes {delta} != {new} bps; {changes:#?}"
        );
    }
    assert!(
        changes
            .windows(2)
            .all(|w| w[0].ticker_code <= w[1].ticker_code),
        "changes are grouped by ticker"
    );
}

fn changes(conn: &Connection, book: &Book) -> Option<Vec<ChangeRow>> {
    match query_changes(conn, FROM_DATE, TO_DATE) {
        Ok(changes) => {
            assert!(!book.from.is_empty() && !book.to.is_empty());
            Some(changes)
        }
        Err(e) => {
            assert!(book.from.is_empty() || book.to.is_empty(), "{e}");
            assert_eq!(e.code(), ErrorCode::InvalidInput, "{e}");
            None
        }
    }
}

#[ephyra::test(gen = registers(), tests = 300)]
fn query_changes_conserves_stakes(register: Register) {
    let book = Book::of(&register);
    let conn = current_database(&book).expect("register written");
    if let Some(changes) = changes(&conn, &book) {
        assert_conserved(&book, &changes);
    }
}

/// (release, ticker id, raw name, bps, entity id) for every holding.
type Holding = (String, i64, String, i64, Option<i64>);

fn holdings(conn: &Connection) -> Vec<Holding> {
    let mut stmt = conn
        .prepare(
            "SELECT release_sha256, ticker_id, raw_investor_name, percentage_bps, entity_id
             FROM ksei_holdings ORDER BY release_sha256, ticker_id, raw_investor_name",
        )
        .expect("prepare");
    stmt.query_map([], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

fn entities(conn: &Connection) -> BTreeMap<i64, String> {
    let mut stmt = conn
        .prepare("SELECT id, canonical_name FROM entities")
        .expect("prepare");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn spaceless(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace()).collect()
}

#[ephyra::test(gen = registers(), tests = 300)]
fn v1_migration_keeps_holdings_and_merges_spellings(register: Register) {
    let book = Book::of(&register);
    let conn = v1_database(&book).expect("v1 register written");
    let held_before = holdings(&conn);
    let names_before = entities(&conn);
    let changes_before = changes(&conn, &book);

    ensure_schema(&conn).expect("migrated");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, 4);

    // Every holding survives with its stake; only its entity may move.
    let held_after = holdings(&conn);
    let strip = |h: &[Holding]| {
        h.iter()
            .map(|(a, b, c, d, e)| (a.clone(), *b, c.clone(), *d, e.is_some()))
            .collect::<Vec<_>>()
    };
    assert_eq!(strip(&held_after), strip(&held_before), "holdings changed");

    let names_after = entities(&conn);
    let canonical: BTreeSet<&String> = names_after.values().collect();
    assert_eq!(
        canonical.len(),
        names_after.len(),
        "canonical names are unique: {names_after:?}"
    );
    for name in names_after.values() {
        assert_eq!(
            &canonical_entity_name(name),
            name,
            "{name:?} is not canonical"
        );
    }

    // Spellings with one canonical name now share an entity; spellings that
    // differ beyond whitespace never do.
    let moved: Vec<(i64, i64)> = held_before
        .iter()
        .zip(&held_after)
        .filter_map(|(before, after)| before.4.zip(after.4))
        .collect();
    for &(old_a, new_a) in &moved {
        assert!(
            names_after.contains_key(&new_a),
            "holding points at a deleted entity {new_a}"
        );
        for &(old_b, new_b) in &moved {
            let (a, b) = (
                canonical_entity_name(&names_before[&old_a]),
                canonical_entity_name(&names_before[&old_b]),
            );
            if a == b {
                assert_eq!(new_a, new_b, "{a:?} split across entities");
            }
            if spaceless(&a) != spaceless(&b) {
                assert_ne!(new_a, new_b, "{a:?} and {b:?} merged");
            }
        }
    }

    // The migration moves no stake between tickers.
    let changes_after = changes(&conn, &book);
    assert_eq!(changes_before.is_some(), changes_after.is_some());
    if let Some(after) = &changes_after {
        assert_conserved(&book, after);
    }
    if let Some(before) = &changes_before {
        assert_conserved(&book, before);
    }

    // A second open finds nothing left to migrate.
    ensure_schema(&conn).expect("reopened");
    assert_eq!(entities(&conn), names_after);
    assert_eq!(holdings(&conn), held_after);
}
