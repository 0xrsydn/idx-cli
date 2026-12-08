use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::error::IdxError;
use crate::ownership::types::{
    InvestorTypeCode, KseiHoldingDraft, KseiRawRow, Locality, OwnershipSource,
};

/// Parse Indonesian locale number string to i64.
/// "1.533.682.440" → 1533682440, "0" → 0
pub fn parse_id_number(s: &str) -> Result<i64, IdxError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(IdxError::ParseError(
            "empty Indonesian number string".to_string(),
        ));
    }

    let normalized = trimmed.replace(['.', ' '], "");
    if normalized.is_empty() || !normalized.chars().all(|c| c.is_ascii_digit()) {
        return Err(IdxError::ParseError(format!(
            "invalid Indonesian number format: {s}"
        )));
    }

    normalized
        .parse::<i64>()
        .map_err(|e| IdxError::ParseError(format!("failed to parse Indonesian number '{s}': {e}")))
}

fn parse_id_number_or_zero(s: &str) -> Result<i64, IdxError> {
    if s.trim().is_empty() {
        Ok(0)
    } else {
        parse_id_number(s)
    }
}

/// Parse Indonesian locale percentage to basis points (i64).
/// "54,94" → 5494, "0,00" → 0, "100,00" → 10000
pub fn parse_id_percentage(s: &str) -> Result<i64, IdxError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(IdxError::ParseError(
            "empty Indonesian percentage string".to_string(),
        ));
    }

    let mut parts = trimmed.split(',');
    let whole = parts.next().unwrap_or_default();
    let frac = parts.next().unwrap_or("00");

    if parts.next().is_some() {
        return Err(IdxError::ParseError(format!(
            "invalid Indonesian percentage format: {s}"
        )));
    }

    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return Err(IdxError::ParseError(format!(
            "invalid Indonesian percentage whole part: {s}"
        )));
    }

    if !frac.chars().all(|c| c.is_ascii_digit()) || frac.len() > 2 {
        return Err(IdxError::ParseError(format!(
            "invalid Indonesian percentage fractional part: {s}"
        )));
    }

    let whole_i = whole.parse::<i64>().map_err(|e| {
        IdxError::ParseError(format!("failed to parse Indonesian percentage '{s}': {e}"))
    })?;

    let frac_padded = if frac.len() == 1 {
        format!("{frac}0")
    } else {
        frac.to_string()
    };
    let frac_i = frac_padded.parse::<i64>().map_err(|e| {
        IdxError::ParseError(format!("failed to parse Indonesian percentage '{s}': {e}"))
    })?;

    whole_i
        .checked_mul(100)
        .and_then(|bps| bps.checked_add(frac_i))
        .filter(|bps| (0..=10_000).contains(bps))
        .ok_or_else(|| IdxError::ParseError(format!("Indonesian percentage '{s}' is out of range")))
}

/// Parse KSEI date format to NaiveDate.
/// "27-Feb-2026" → NaiveDate(2026, 2, 27)
pub fn parse_ksei_date(s: &str) -> Result<NaiveDate, IdxError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(IdxError::ParseError("empty KSEI date string".to_string()));
    }

    NaiveDate::parse_from_str(trimmed, "%d-%b-%Y")
        .map_err(|e| IdxError::ParseError(format!("invalid KSEI date '{s}': {e}")))
}

/// Normalize an investor name for entity matching.
pub fn normalize_name(raw: &str) -> String {
    let chars: Vec<char> = raw
        .to_uppercase()
        .chars()
        .filter(|ch| !matches!(ch, '\'' | '\u{2019}'))
        .collect();
    let mut spaced = String::with_capacity(raw.len() + 8);
    for (i, &ch) in chars.iter().enumerate() {
        match ch {
            '.' if is_web_address_dot(&chars, i) => spaced.push('.'),
            ',' | '.' => spaced.push(' '),
            '(' => spaced.push_str(" ("),
            ')' => spaced.push_str(") "),
            other => spaced.push(other),
        }
    }
    let tidy = hug_parentheses_dropping_empty_ones(&collapse_whitespace(&spaced));

    let tokens: Vec<&str> = tidy.split_whitespace().collect();
    let mut kept = tokens.as_slice();
    while let [first, rest @ ..] = kept
        && *first == "PT"
    {
        kept = rest;
    }
    while let [rest @ .., last] = kept
        && matches!(
            *last,
            "PT" | "TBK" | "PERSERO" | "(PERSERO)" | "LIMITED" | "PTE" | "LTD"
        )
    {
        kept = rest;
    }

    kept.join(" ")
}

fn is_web_address_dot(chars: &[char], i: usize) -> bool {
    let joined_to_name = i > 0 && chars[i - 1].is_alphanumeric();
    let suffix_len = chars[i + 1..]
        .iter()
        .take_while(|c| c.is_alphanumeric())
        .count();
    let suffix: String = chars[i + 1..i + 1 + suffix_len].iter().collect();
    joined_to_name && matches!(suffix.as_str(), "COM" | "NET" | "ORG")
}

fn hug_parentheses_dropping_empty_ones(single_spaced: &str) -> String {
    let mut out = String::with_capacity(single_spaced.len());
    for ch in single_spaced.chars() {
        match ch {
            ' ' if out.is_empty() || out.ends_with(['(', ' ']) => {}
            ')' => {
                if out.ends_with(' ') {
                    out.pop();
                }
                if out.ends_with('(') {
                    out.pop();
                } else {
                    out.push(')');
                }
            }
            other => out.push(other),
        }
    }
    out
}

pub fn canonical_entity_name(raw: &str) -> String {
    let normalized = normalize_name(raw);
    if normalized.is_empty() {
        collapse_whitespace(raw).to_uppercase()
    } else {
        normalized
    }
}

/// Convert a KseiRawRow into a normalized KseiHoldingDraft.
/// Applies all parsing functions above.
pub fn normalize_ksei_row(raw: &KseiRawRow) -> Result<KseiHoldingDraft, IdxError> {
    let investor_type = normalize_investor_type(&raw.investor_type);
    let locality = normalize_locality(&raw.local_foreign);

    Ok(KseiHoldingDraft {
        ticker_code: raw.share_code.trim().to_string(),
        issuer_name: optional_string(&raw.issuer_name),
        raw_investor_name: raw.investor_name.trim().to_string(),
        investor_type,
        locality,
        nationality: optional_string(&raw.nationality),
        domicile: optional_string(&raw.domicile),
        holdings_scripless: parse_id_number_or_zero(&raw.holdings_scripless)?,
        holdings_scrip: parse_id_number_or_zero(&raw.holdings_scrip)?,
        total_shares: parse_id_number(&raw.total_holding_shares)?,
        percentage_bps: parse_id_percentage(&raw.percentage)?,
        report_date: parse_ksei_date(&raw.date)?,
    })
}

/// Find or create a canonical entity for a raw investor name.
/// Strategy: exact match on normalized name → rule-based normalization → create new.
/// Returns entity_id.
pub fn resolve_entity(
    conn: &Connection,
    raw_name: &str,
    source: OwnershipSource,
) -> Result<i64, IdxError> {
    let source_db = source_to_db(source);
    let raw_trimmed = raw_name.trim();

    if raw_trimmed.is_empty() {
        return Err(IdxError::ParseError("empty raw entity name".to_string()));
    }

    let exact_normalized = collapse_whitespace(raw_trimmed).to_uppercase();
    let rule_normalized = canonical_entity_name(raw_trimmed);

    if let Some(entity_id) = find_entity_by_alias(conn, raw_trimmed, source_db)? {
        return Ok(entity_id);
    }

    if let Some(entity_id) = find_entity_by_canonical(conn, &exact_normalized)? {
        insert_alias(conn, entity_id, raw_trimmed, source_db, "exact")?;
        return Ok(entity_id);
    }

    if rule_normalized != exact_normalized
        && let Some(entity_id) = find_entity_by_canonical(conn, &rule_normalized)?
    {
        insert_alias(conn, entity_id, raw_trimmed, source_db, "rule")?;
        return Ok(entity_id);
    }

    let now: i64 = chrono::Utc::now().timestamp();
    conn.execute(
        "INSERT INTO entities (canonical_name, entity_type, country, created_at, updated_at)
         VALUES (?1, NULL, NULL, ?2, ?2)",
        params![rule_normalized, now],
    )
    .map_err(|e| IdxError::DatabaseError(format!("insert entity failed: {e}")))?;

    let entity_id = conn.last_insert_rowid();
    insert_alias(conn, entity_id, raw_trimmed, source_db, "exact")?;

    Ok(entity_id)
}

pub(crate) fn normalize_investor_type(raw: &str) -> Option<InvestorTypeCode> {
    let value = raw.trim();
    if value.is_empty() {
        None
    } else {
        Some(InvestorTypeCode(value.to_uppercase()))
    }
}

pub(crate) fn normalize_locality(raw: &str) -> Option<Locality> {
    match raw.trim().to_uppercase().as_str() {
        "L" | "D" => Some(Locality::Local),
        "F" | "A" => Some(Locality::Foreign),
        _ => None,
    }
}

fn optional_string(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn source_to_db(source: OwnershipSource) -> &'static str {
    match source {
        OwnershipSource::Ksei => "ksei",
        OwnershipSource::Bing => "bing",
    }
}

fn find_entity_by_alias(
    conn: &Connection,
    raw_name: &str,
    source: &str,
) -> Result<Option<i64>, IdxError> {
    conn.query_row(
        "SELECT entity_id FROM entity_aliases WHERE raw_name = ?1 AND source = ?2",
        params![raw_name, source],
        |row| row.get(0),
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        _ => Err(IdxError::DatabaseError(e.to_string())),
    })
}

fn find_entity_by_canonical(
    conn: &Connection,
    canonical_name: &str,
) -> Result<Option<i64>, IdxError> {
    conn.query_row(
        "SELECT id FROM entities WHERE canonical_name = ?1",
        params![canonical_name],
        |row| row.get(0),
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        _ => Err(IdxError::DatabaseError(e.to_string())),
    })
}

fn insert_alias(
    conn: &Connection,
    entity_id: i64,
    raw_name: &str,
    source: &str,
    method: &str,
) -> Result<(), IdxError> {
    conn.execute(
        "INSERT OR IGNORE INTO entity_aliases (entity_id, raw_name, source, confidence, method)
         VALUES (?1, ?2, ?3, 1.0, ?4)",
        params![entity_id, raw_name, source, method],
    )
    .map_err(|e| IdxError::DatabaseError(format!("insert alias failed: {e}")))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rusqlite::Connection;

    use crate::ownership::entities::{
        normalize_ksei_row, normalize_name, parse_id_number, parse_id_percentage, parse_ksei_date,
        resolve_entity,
    };
    use crate::ownership::types::{KseiRawRow, OwnershipSource};

    #[test]
    fn test_parse_id_number() {
        assert_eq!(parse_id_number("1.533.682.440").unwrap(), 1_533_682_440);
        assert_eq!(parse_id_number("0").unwrap(), 0);
        assert_eq!(parse_id_number("3.200.142.830").unwrap(), 3_200_142_830);
        assert!(parse_id_number("").is_err());
    }

    #[test]
    fn test_parse_id_percentage() {
        assert_eq!(parse_id_percentage("54,94").unwrap(), 5494);
        assert_eq!(parse_id_percentage("0,00").unwrap(), 0);
        assert_eq!(parse_id_percentage("100,00").unwrap(), 10000);
        assert_eq!(parse_id_percentage("41,10").unwrap(), 4110);
    }

    #[test]
    fn test_parse_ksei_date_various_months() {
        let samples = [
            ("01-Jan-2026", NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            ("01-Feb-2026", NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()),
            ("01-Mar-2026", NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()),
            ("01-Apr-2026", NaiveDate::from_ymd_opt(2026, 4, 1).unwrap()),
            ("01-May-2026", NaiveDate::from_ymd_opt(2026, 5, 1).unwrap()),
            ("01-Jun-2026", NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()),
            ("01-Jul-2026", NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()),
            ("01-Aug-2026", NaiveDate::from_ymd_opt(2026, 8, 1).unwrap()),
            ("01-Sep-2026", NaiveDate::from_ymd_opt(2026, 9, 1).unwrap()),
            ("01-Oct-2026", NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()),
            ("01-Nov-2026", NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()),
            ("01-Dec-2026", NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
        ];

        for (input, expected) in samples {
            assert_eq!(parse_ksei_date(input).unwrap(), expected);
        }

        assert_eq!(
            parse_ksei_date("27-Feb-2026").unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 27).unwrap()
        );
    }

    #[test]
    fn normalize_name_strips_many_prefixes_in_linear_time() {
        let hostile = format!("{}ACME TBK", "PT ".repeat(100_000));
        assert_eq!(normalize_name(&hostile), "ACME");
        assert_eq!(normalize_name("PT TBK"), "");
    }

    #[test]
    fn test_normalize_name() {
        assert_eq!(
            normalize_name("PT. ASTRA INTERNATIONAL TBK"),
            "ASTRA INTERNATIONAL"
        );
        assert_eq!(
            normalize_name("PT BANK CENTRAL ASIA Tbk"),
            "BANK CENTRAL ASIA"
        );
        assert_eq!(
            normalize_name("UOB KAY HIAN PRIVATE LIMITED"),
            "UOB KAY HIAN PRIVATE"
        );
        assert_eq!(
            normalize_name("DJS Ketenagakerjaan (JHT)"),
            "DJS KETENAGAKERJAAN (JHT)"
        );
        assert_eq!(
            normalize_name("BPJS KETENAGAKERJAAN"),
            "BPJS KETENAGAKERJAAN"
        );
    }

    #[test]
    fn normalize_name_ignores_punctuation_variants_seen_in_ksei() {
        let same = [
            (
                "DRS. LO KHENG HONG",
                "DRS LO KHENG HONG",
                "DRS LO KHENG HONG",
            ),
            ("DRS.JOHNNY", "DRS JOHNNY", "DRS JOHNNY"),
            ("INTRACO PENTA .", "INTRACO PENTA", "INTRACO PENTA"),
            (
                "AGUNG ALAM ANUGRAH, PT",
                "AGUNG ALAM ANUGRAH PT",
                "AGUNG ALAM ANUGRAH",
            ),
            (
                "STAR PACIFIC TBK,PT.",
                "PT STAR PACIFIC Tbk",
                "STAR PACIFIC",
            ),
            (
                "BANK MESTIKA DHARMA,",
                "BANK MESTIKA DHARMA TBK, PT",
                "BANK MESTIKA DHARMA",
            ),
            (
                "MAYBANK SECURITIES PTE. LTD.",
                "MAYBANK SECURITIES PTE.LTD",
                "MAYBANK SECURITIES",
            ),
            (
                "FAJAR UNTUNG SDN,BHD",
                "FAJAR UNTUNG SDN BHD",
                "FAJAR UNTUNG SDN BHD",
            ),
            (
                "ZICO TRUST (S) LTD.",
                "ZICO TRUST ( S ) LTD",
                "ZICO TRUST (S)",
            ),
            ("PT.Grafiti Pers", "GRAFITI PERS, PT", "GRAFITI PERS"),
            (
                "NY. T.P. RACHMAT L.R. IMANTO",
                "NY T P RACHMAT L R IMANTO",
                "NY T P RACHMAT L R IMANTO",
            ),
            (
                "BUMI RESOURCES (PERSERO)",
                "BUMI RESOURCES PERSERO",
                "BUMI RESOURCES",
            ),
            (
                "PT. BUKALAPAK.COM TBK",
                "BUKALAPAK.COM TBK PT",
                "BUKALAPAK.COM",
            ),
        ];
        for (a, b, expected) in same {
            assert_eq!(normalize_name(a), expected, "{a}");
            assert_eq!(normalize_name(b), expected, "{b}");
        }
    }

    #[test]
    fn normalize_name_drops_apostrophes_without_splitting_the_word() {
        assert_eq!(normalize_name("MOHAMAD AS'AD"), "MOHAMAD ASAD");
        assert_eq!(normalize_name("MOHAMAD AS\u{2019}AD"), "MOHAMAD ASAD");
        assert_eq!(normalize_name("MOHAMAD ASAD"), "MOHAMAD ASAD");
        assert_eq!(
            normalize_name("XIAMEN YAN PALACE BIRD'S NEST INDUSTRY CO LTD"),
            "XIAMEN YAN PALACE BIRDS NEST INDUSTRY CO"
        );
        assert_eq!(normalize_name("' ACME '"), "ACME");
        assert_eq!(
            normalize_name("FOO.COM'S"),
            normalize_name("FOO.COMS"),
            "an apostrophe after a web suffix does not keep the dot"
        );
        assert_eq!(normalize_name("FOO.COM'S"), "FOO COMS");
        assert_eq!(normalize_name("A'.COM"), normalize_name("A.COM"));
    }

    #[test]
    fn normalize_name_keeps_web_addresses_and_meaningful_parentheses() {
        assert_eq!(normalize_name("bukalapak.com"), "BUKALAPAK.COM");
        assert_eq!(normalize_name("EXAMPLE.NET LTD."), "EXAMPLE.NET");
        assert_eq!(normalize_name("A.COMPANY"), "A COMPANY");
        assert_eq!(normalize_name("CO. COM"), "CO COM");
        assert_eq!(normalize_name(".COM"), "COM");
        assert_eq!(
            normalize_name("DJS Ketenagakerjaan (JHT)"),
            normalize_name("DJS KETENAGAKERJAAN(JHT)")
        );
        assert_eq!(normalize_name("ACME ()"), "ACME");
        assert_eq!(
            normalize_name("ACME (())"),
            "ACME",
            "nested empty parentheses go too"
        );
        assert_eq!(normalize_name("ACME ( ( ) )"), "ACME");
        assert_eq!(normalize_name(" . , "), "");
    }

    #[test]
    fn canonical_entity_name_falls_back_when_normalizing_leaves_nothing() {
        assert_eq!(super::canonical_entity_name("pt  tbk"), "PT TBK");
        assert_eq!(
            super::canonical_entity_name("DRS. LO KHENG HONG"),
            "DRS LO KHENG HONG"
        );
    }

    #[test]
    fn resolve_entity_reuses_an_entity_across_punctuation_variants() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ownership::db::ensure_schema(&conn).unwrap();
        let first = resolve_entity(&conn, "DRS LO KHENG HONG", OwnershipSource::Ksei).unwrap();
        let second = resolve_entity(&conn, "DRS. LO KHENG HONG", OwnershipSource::Ksei).unwrap();
        assert_eq!(first, second);
        let aliases: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entity_aliases WHERE entity_id = ?1",
                [first],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(aliases, 2);
    }

    #[test]
    fn test_resolve_entity_create_then_reuse() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE entities (
                id INTEGER PRIMARY KEY,
                canonical_name TEXT NOT NULL,
                entity_type TEXT,
                country TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE entity_aliases (
                id INTEGER PRIMARY KEY,
                entity_id INTEGER NOT NULL,
                raw_name TEXT NOT NULL,
                source TEXT NOT NULL,
                confidence REAL NOT NULL DEFAULT 1.0,
                method TEXT NOT NULL,
                UNIQUE(raw_name, source)
            );
            "#,
        )
        .unwrap();

        let id1 =
            resolve_entity(&conn, "PT. ASTRA INTERNATIONAL TBK", OwnershipSource::Ksei).unwrap();
        let id2 =
            resolve_entity(&conn, "PT. ASTRA INTERNATIONAL TBK", OwnershipSource::Ksei).unwrap();

        assert_eq!(id1, id2);
    }

    #[test]
    fn test_normalize_ksei_row_defaults_empty_component_shares_to_zero() {
        let raw = KseiRawRow {
            date: "27-Apr-2026".to_string(),
            share_code: "AADI".to_string(),
            issuer_name: "ADARO ANDALAN INDONESIA Tbk".to_string(),
            investor_name: "ADARO STRATEGIC INVESTMENTS".to_string(),
            investor_type: "CP".to_string(),
            local_foreign: "D".to_string(),
            nationality: "INDONESIA".to_string(),
            domicile: String::new(),
            holdings_scripless: String::new(),
            holdings_scrip: String::new(),
            total_holding_shares: "3.200.142.830".to_string(),
            percentage: "66,18".to_string(),
        };

        let draft = normalize_ksei_row(&raw).expect("empty component shares should normalize");
        assert_eq!(draft.holdings_scripless, 0);
        assert_eq!(draft.holdings_scrip, 0);
        assert_eq!(draft.total_shares, 3_200_142_830);
    }

    #[test]
    fn test_normalize_ksei_row_still_requires_total_shares() {
        let raw = KseiRawRow {
            date: "27-Apr-2026".to_string(),
            share_code: "AADI".to_string(),
            issuer_name: "ADARO ANDALAN INDONESIA Tbk".to_string(),
            investor_name: "ADARO STRATEGIC INVESTMENTS".to_string(),
            investor_type: "CP".to_string(),
            local_foreign: "D".to_string(),
            nationality: "INDONESIA".to_string(),
            domicile: String::new(),
            holdings_scripless: String::new(),
            holdings_scrip: String::new(),
            total_holding_shares: String::new(),
            percentage: "66,18".to_string(),
        };

        assert!(normalize_ksei_row(&raw).is_err());
    }

    #[test]
    fn huge_percentages_are_parse_errors_not_overflow() {
        assert!(super::parse_id_percentage("9223372036854775807,99").is_err());
        assert!(super::parse_id_percentage("40000000,00").is_err());
        assert_eq!(super::parse_id_percentage("100,00").unwrap(), 10_000);
        assert_eq!(super::parse_id_percentage("54,94").unwrap(), 5494);
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{
            canonical_entity_name, normalize_name, parse_id_number, parse_id_percentage,
        };

        const RESERVED: &[&str] = &[
            "PT", "TBK", "PERSERO", "LIMITED", "PTE", "LTD", "COM", "NET", "ORG",
        ];
        const NAME_PIECES: &[&str] = &[
            "PT",
            "PT.",
            "TBK",
            "Tbk",
            "(PERSERO)",
            "PERSERO",
            "LIMITED",
            "PTE.",
            "LTD.",
            ".",
            ",",
            "'",
            "\u{2019}",
            "(",
            ")",
            "()",
            "((",
            "))",
            ".COM",
            ".com",
            ".NET",
            ".org",
            "COM",
            "A",
            "BANK",
            "AS'AD",
            "ß",
            "ǰ",
            "ǅ",
            "ﬀ",
            "İ",
            "\u{345}",
            "Ⓐ",
            " ",
            "  ",
            "\t",
            "\u{a0}",
            "\u{3000}",
            "1912",
            "S",
        ];

        fn investor_like_name() -> impl Strategy<Value = String> {
            prop::collection::vec(prop::sample::select(NAME_PIECES), 0..12)
                .prop_map(|pieces| pieces.concat())
        }

        fn any_name() -> impl Strategy<Value = String> {
            prop_oneof![any::<String>(), investor_like_name()]
        }

        fn word() -> impl Strategy<Value = String> {
            "[A-Z][A-Z0-9]{0,7}".prop_filter("a legal-form or web suffix is not a name word", |w| {
                !RESERVED.contains(&w.as_str())
            })
        }

        fn apostrophe_inside(word: &str, at: prop::sample::Index, curly: bool) -> String {
            let mut chars: Vec<char> = word.chars().collect();
            chars.insert(
                at.index(chars.len() + 1),
                if curly { '\u{2019}' } else { '\'' },
            );
            chars.into_iter().collect()
        }

        #[derive(Debug, Clone)]
        struct Respelling {
            separators: Vec<&'static str>,
            apostrophes: Vec<Option<(prop::sample::Index, bool)>>,
            prefix: &'static str,
            suffix: &'static str,
            lowercase: bool,
        }

        fn respelling(words: usize) -> impl Strategy<Value = Respelling> {
            (
                prop::collection::vec(
                    prop::sample::select(vec![
                        " ", "  ", ", ", ".", ". ", " . ", ",", " ,", "\t", " .,",
                    ]),
                    words.saturating_sub(1),
                ),
                prop::collection::vec(
                    prop::option::weighted(0.3, (any::<prop::sample::Index>(), any::<bool>())),
                    words,
                ),
                prop::sample::select(vec![
                    "", "PT ", "PT. ", "PT.", "PT, ", "PT PT ", "Pt. ", " PT  ",
                ]),
                prop::sample::select(vec![
                    "",
                    " TBK",
                    " Tbk",
                    ", PT",
                    " PT.",
                    " TBK, PT",
                    " TBK,PT.",
                    " (PERSERO)",
                    " (Persero) Tbk",
                    " PERSERO",
                    " LIMITED",
                    " PTE. LTD.",
                    " PTE.LTD",
                    " PTE LTD",
                    " LTD.",
                    ",PT.",
                    " ,",
                    " .",
                ]),
                any::<bool>(),
            )
                .prop_map(|(separators, apostrophes, prefix, suffix, lowercase)| {
                    Respelling {
                        separators,
                        apostrophes,
                        prefix,
                        suffix,
                        lowercase,
                    }
                })
        }

        fn respell(words: &[String], how: &Respelling) -> String {
            let mut out = how.prefix.to_string();
            for (i, word) in words.iter().enumerate() {
                if i > 0 {
                    out.push_str(how.separators[i - 1]);
                }
                match how.apostrophes[i] {
                    Some((at, curly)) => out.push_str(&apostrophe_inside(word, at, curly)),
                    None => out.push_str(word),
                }
            }
            out.push_str(how.suffix);
            if how.lowercase {
                out.to_lowercase()
            } else {
                out
            }
        }

        fn name_and_respelling() -> impl Strategy<Value = (Vec<String>, Respelling)> {
            prop::collection::vec(word(), 1..5).prop_flat_map(|words| {
                let n = words.len();
                (Just(words), respelling(n))
            })
        }

        fn id_thousands(n: u64) -> String {
            let digits = n.to_string();
            let mut out = String::new();
            for (i, digit) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i).is_multiple_of(3) {
                    out.push('.');
                }
                out.push(digit);
            }
            out
        }

        proptest! {
            #[test]
            fn normalizing_a_normalized_name_changes_nothing(raw in any_name()) {
                let once = normalize_name(&raw);
                let twice = normalize_name(&once);
                prop_assert_eq!(&twice, &once, "normalize_name is not idempotent for {:?}", raw);
                prop_assert_eq!(
                    canonical_entity_name(&canonical_entity_name(&raw)),
                    canonical_entity_name(&raw),
                    "canonical_entity_name is not idempotent for {:?}",
                    raw
                );
            }

            #[test]
            fn punctuation_legal_forms_case_and_spacing_never_split_a_holder(
                (words, how) in name_and_respelling(),
            ) {
                let plain = words.join(" ");
                let respelled = respell(&words, &how);
                prop_assert_eq!(normalize_name(&plain), plain.clone(), "a plain name is its own canonical form");
                prop_assert_eq!(
                    normalize_name(&respelled),
                    plain,
                    "{:?} is the same holder respelled as {:?}",
                    words,
                    respelled
                );
            }

            #[test]
            fn a_web_address_keeps_its_dot_inside_legal_forms(
                before in prop::collection::vec(word(), 0..3),
                label in word(),
                tld in prop::sample::select(vec!["COM", "com", "Com", "NET", "net", "ORG", "org"]),
                prefix in prop::sample::select(vec!["", "PT ", "PT. ", "PT."]),
                suffix in prop::sample::select(vec!["", " TBK", " Tbk", " TBK, PT", ", PT", " PT.", " LTD."]),
            ) {
                let mut expected: Vec<String> = before.clone();
                expected.push(format!("{label}.{}", tld.to_uppercase()));
                let raw = format!("{prefix}{}{suffix}", {
                    let mut parts = before;
                    parts.push(format!("{label}.{tld}"));
                    parts.join(" ")
                });
                prop_assert_eq!(normalize_name(&raw), expected.join(" "), "{:?}", raw);
            }

            #[test]
            fn a_name_with_any_visible_character_has_a_nonempty_canonical_name(raw in any_name()) {
                let visible = raw.chars().any(|c| !c.is_whitespace());
                prop_assert_eq!(
                    !canonical_entity_name(&raw).is_empty(),
                    visible,
                    "{:?} has a canonical name exactly when it shows a character",
                    raw
                );
            }

            #[test]
            fn indonesian_thousands_round_trip(
                n in prop_oneof![0..1_000_000u64, any::<u64>().prop_map(|n| n % (i64::MAX as u64 + 1))],
                pad in "[ ]{0,2}",
            ) {
                let formatted = format!("{pad}{}{pad}", id_thousands(n));
                prop_assert_eq!(parse_id_number(&formatted).ok(), Some(n as i64), "{:?}", formatted);
            }

            #[test]
            fn indonesian_percentages_round_trip_to_basis_points(bps in 0..=10_000i64) {
                let two_places = format!("{},{:02}", bps / 100, bps % 100);
                prop_assert_eq!(parse_id_percentage(&two_places).ok(), Some(bps), "{:?}", two_places);
                if bps % 10 == 0 {
                    let one_place = format!("{},{}", bps / 100, (bps % 100) / 10);
                    prop_assert_eq!(parse_id_percentage(&one_place).ok(), Some(bps), "{:?}", one_place);
                }
                if bps % 100 == 0 {
                    let whole = (bps / 100).to_string();
                    prop_assert_eq!(parse_id_percentage(&whole).ok(), Some(bps), "{:?}", whole);
                }
            }

            #[test]
            fn number_and_percentage_parsers_answer_any_text_within_range(raw in any_name()) {
                if let Ok(n) = parse_id_number(&raw) {
                    prop_assert!(n >= 0, "{:?} parsed to a negative share count {}", raw, n);
                }
                if let Ok(bps) = parse_id_percentage(&raw) {
                    prop_assert!((0..=10_000).contains(&bps), "{:?} parsed to {} bps", raw, bps);
                }
            }
        }
    }
}
