use rusqlite::{Connection, params};

use crate::error::IdxError;
use crate::ownership::entities::canonical_entity_name;
use crate::ownership::types::Entity;

pub(crate) fn like_literal(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Investors whose canonical name or any recorded alias (the raw names KSEI
/// prints, such as `PT ASTRA INTERNATIONAL TBK`) contains `query` as typed or normalized, ignoring
/// case and punctuation. Ranked by an exact name, then an exact alias, then a name
/// prefix, then investors holding shares in the latest release, then shorter names.
pub fn search_entities(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<Entity>, IdxError> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let limit =
        i64::try_from(limit).map_err(|e| IdxError::DatabaseError(format!("invalid limit: {e}")))?;
    let escaped = like_literal(q);
    let contains = format!("%{escaped}%");
    let prefix = format!("{escaped}%");
    let name = canonical_entity_name(q);
    let escaped_name = like_literal(&name);
    let name_contains = format!("%{escaped_name}%");
    let name_prefix = format!("{escaped_name}%");

    let mut stmt = conn
        .prepare(
            "WITH latest_ksei AS (
                SELECT sha256 FROM ownership_releases
                ORDER BY as_of_date DESC, imported_at DESC, id DESC
                LIMIT 1
             ),
             latest_bing AS (
                SELECT ticker_id, MAX(report_date) AS report_date
                FROM bing_holdings
                GROUP BY ticker_id
             ),
             current_holders AS (
                SELECT k.entity_id FROM ksei_holdings k
                JOIN latest_ksei r ON r.sha256 = k.release_sha256
                WHERE k.entity_id IS NOT NULL
                UNION
                SELECT b.entity_id FROM bing_holdings b
                JOIN latest_bing lb
                  ON lb.ticker_id = b.ticker_id AND lb.report_date = b.report_date
                WHERE b.entity_id IS NOT NULL AND b.signal = 'holder'
             )
             SELECT e.id, e.canonical_name, e.entity_type, e.country,
                    MIN(CASE
                        WHEN UPPER(e.canonical_name) IN (UPPER(?1), UPPER(?5)) THEN 0
                        WHEN UPPER(a.raw_name) = UPPER(?1) THEN 1
                        WHEN e.canonical_name LIKE ?3 ESCAPE '\\'
                          OR e.canonical_name LIKE ?7 ESCAPE '\\' THEN 2
                        ELSE 3
                    END) AS match_rank,
                    e.id IN (SELECT entity_id FROM current_holders) AS holds_now
             FROM entities e
             LEFT JOIN entity_aliases a ON a.entity_id = e.id
             WHERE e.canonical_name LIKE ?2 ESCAPE '\\'
                OR a.raw_name LIKE ?2 ESCAPE '\\'
                OR e.canonical_name LIKE ?6 ESCAPE '\\'
             GROUP BY e.id
             ORDER BY match_rank, holds_now DESC, LENGTH(e.canonical_name), e.canonical_name
             LIMIT ?4",
        )
        .map_err(|e| IdxError::DatabaseError(e.to_string()))?;

    let rows = stmt
        .query_map(
            params![q, contains, prefix, limit, name, name_contains, name_prefix],
            |row| {
                Ok(Entity {
                    id: row.get(0)?,
                    canonical_name: row.get(1)?,
                    entity_type: row.get(2)?,
                    country: row.get(3)?,
                })
            },
        )
        .map_err(|e| IdxError::DatabaseError(e.to_string()))?;

    rows.map(|row| row.map_err(|e| IdxError::DatabaseError(e.to_string())))
        .collect()
}

/// Former name of [`search_entities`], kept for library users.
#[deprecated(since = "0.3.3", note = "use search_entities")]
pub fn fts_search(conn: &Connection, query: &str, limit: usize) -> Result<Vec<Entity>, IdxError> {
    search_entities(conn, query, limit)
}

/// Search no longer uses an FTS index, so there is nothing to rebuild; kept
/// for library users.
#[deprecated(since = "0.3.3", note = "search reads entities and aliases directly")]
pub fn rebuild_fts(_conn: &Connection) -> Result<(), IdxError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};

    use super::search_entities;
    use crate::ownership::db::ensure_schema;

    fn conn_with(entities: &[(&str, &[&str])]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        for (name, aliases) in entities {
            conn.execute(
                "INSERT INTO entities (canonical_name, created_at, updated_at) VALUES (?1, 0, 0)",
                params![name],
            )
            .unwrap();
            let id = conn.last_insert_rowid();
            for alias in *aliases {
                conn.execute(
                    "INSERT INTO entity_aliases (entity_id, raw_name, source, method)
                     VALUES (?1, ?2, 'ksei', 'exact')",
                    params![id, alias],
                )
                .unwrap();
            }
        }
        conn
    }

    fn names(conn: &Connection, query: &str) -> Vec<String> {
        search_entities(conn, query, 10)
            .unwrap()
            .into_iter()
            .map(|e| e.canonical_name)
            .collect()
    }

    #[test]
    fn finds_investors_by_alias() {
        let conn = conn_with(&[
            ("ASTRA INTERNATIONAL", &["PT ASTRA INTERNATIONAL TBK"]),
            ("ASTRA OTOPARTS", &[]),
        ]);

        assert_eq!(
            names(&conn, "pt astra international tbk"),
            ["ASTRA INTERNATIONAL"]
        );
    }

    #[test]
    fn ranks_exact_then_prefix_then_shorter_and_lists_each_once() {
        let conn = conn_with(&[
            ("SALIM GROUP HOLDINGS", &["PT SALIM", "SALIM"]),
            ("ANTHONI SALIM", &[]),
            ("SALIM", &[]),
        ]);

        assert_eq!(
            names(&conn, "salim"),
            ["SALIM", "SALIM GROUP HOLDINGS", "ANTHONI SALIM"]
        );
    }

    #[test]
    fn a_name_prefix_ranks_above_a_mid_name_match() {
        let conn = conn_with(&[("BANK MANDIRI TASPEN", &[]), ("PT BANK", &[])]);

        assert_eq!(
            names(&conn, "bank"),
            ["BANK MANDIRI TASPEN", "PT BANK"],
            "prefix before substring, though the substring match is shorter"
        );
    }

    #[test]
    fn treats_like_wildcards_literally_and_empty_queries_as_no_match() {
        let conn = conn_with(&[("ALPHA_FUND", &[]), ("ALPHAXFUND", &[]), ("BETA 100%", &[])]);

        assert_eq!(names(&conn, "alpha_fund"), ["ALPHA_FUND"]);
        assert_eq!(names(&conn, "100%"), ["BETA 100%"]);
        assert!(names(&conn, "  ").is_empty());
    }

    #[test]
    fn ignores_punctuation_the_way_entity_names_are_stored() {
        let conn = conn_with(&[
            ("DRS LO KHENG HONG", &["DRS. LO KHENG HONG"]),
            ("AGUNG ALAM ANUGRAH", &[]),
            ("BUKALAPAK.COM", &[]),
        ]);

        assert_eq!(names(&conn, "Drs. Lo Kheng Hong"), ["DRS LO KHENG HONG"]);
        assert_eq!(names(&conn, "DRS.LO KHENG"), ["DRS LO KHENG HONG"]);
        assert_eq!(names(&conn, "lo kheng hong"), ["DRS LO KHENG HONG"]);
        assert_eq!(
            names(&conn, "AGUNG ALAM ANUGRAH, PT"),
            ["AGUNG ALAM ANUGRAH"]
        );
        assert_eq!(names(&conn, "PT. Bukalapak.com Tbk"), ["BUKALAPAK.COM"]);
    }

    #[test]
    fn among_equal_matches_prefers_an_investor_holding_shares_now() {
        use chrono::NaiveDate;

        use crate::ownership::db::{insert_bing_holdings, upsert_ticker, write_ksei_release};
        use crate::ownership::types::{BingHolding, FlowSignal, KseiHolding, OwnershipRelease};

        let conn = conn_with(&[
            ("LO KHENG HONG", &[]),
            ("DRS LO KHENG HONG", &[]),
            ("THE KHENG HONG FUND", &[]),
        ]);
        let id = |name: &str| -> i64 {
            conn.query_row(
                "SELECT id FROM entities WHERE canonical_name = ?1",
                [name],
                |row| row.get(0),
            )
            .unwrap()
        };
        let (old, current, fund) = (
            id("LO KHENG HONG"),
            id("DRS LO KHENG HONG"),
            id("THE KHENG HONG FUND"),
        );
        let dild = upsert_ticker(&conn, "DILD", None).unwrap();
        let release = |sha256: &str, date: &str, imported_at: i64, entity_id: i64| {
            let as_of_date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
            let holding = KseiHolding {
                id: 0,
                ticker_id: dild,
                entity_id: Some(entity_id),
                raw_investor_name: format!("holder {entity_id}"),
                investor_type: None,
                locality: None,
                nationality: None,
                domicile: None,
                holdings_scripless: 1,
                holdings_scrip: 0,
                total_shares: 1,
                percentage_bps: 554,
                report_date: as_of_date,
                release_sha256: sha256.to_string(),
            };
            let release = OwnershipRelease {
                id: 0,
                source_url: None,
                sha256: sha256.to_string(),
                as_of_date,
                row_count: 1,
                imported_at,
            };
            write_ksei_release(&conn, &release, &[holding], false).unwrap();
        };
        release("sep", "2026-09-30", 1, old);
        release("oct", "2026-10-31", 2, current);

        assert_eq!(
            names(&conn, "kheng hong"),
            ["DRS LO KHENG HONG", "LO KHENG HONG", "THE KHENG HONG FUND"],
            "the September-only holder ranks with investors that hold nothing now"
        );
        assert_eq!(
            names(&conn, "lo kheng hong")[0],
            "LO KHENG HONG",
            "an exact name still ranks first"
        );

        let holder = |entity_id: i64, date: &str, signal: FlowSignal| BingHolding {
            id: 0,
            ticker_id: dild,
            entity_id: Some(entity_id),
            raw_investor_name: format!("bing {entity_id} {date}"),
            investor_type: None,
            shares_held: Some(1),
            shares_changed: None,
            pct_ownership_bps: None,
            value_usd: None,
            report_date: NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap(),
            signal,
            fetched_at: 0,
        };
        insert_bing_holdings(
            &conn,
            &[
                holder(old, "2026-06-30", FlowSignal::Holder),
                holder(fund, "2026-09-30", FlowSignal::Holder),
            ],
        )
        .unwrap();
        assert_eq!(
            names(&conn, "kheng hong"),
            ["DRS LO KHENG HONG", "THE KHENG HONG FUND", "LO KHENG HONG"],
            "a holder in the latest Bing report counts; one in an older report does not"
        );
    }
}
