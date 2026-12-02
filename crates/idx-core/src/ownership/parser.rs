use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::IdxError;
use crate::ownership::types::KseiRawRow;

const Y_TOLERANCE: f32 = 0.8;
const HEADER_MATCH_MIN: usize = 4;

const HEADER_LABELS: &[&str] = &[
    "DATE",
    "SHARECODE",
    "ISSUERNAME",
    "INVESTORNAME",
    "INVESTORTYPE",
    "INVESTORCLASSIFICATION",
    "LOCALFOREIGN",
    "NATIONALITY",
    "DOMICILE",
    "HOLDINGSSCRIPLESS",
    "HOLDINGSSCRIP",
    "TOTALHOLDINGSHARES",
    "PERCENTAGE",
];

const HOLDER_REGISTER_SCHEMA_MARKERS: &[&str] = &[
    "TEXT=\"DATE\"",
    "TEXT=\"SHARE_CODE\"",
    "TEXT=\"INVESTOR_NAME\"",
    "TEXT=\"INVESTOR_TYPE\"",
    "TEXT=\"INVESTOR_CLASSIFICATION\"",
    "TEXT=\"LOCAL_FOREIGN\"",
    "TEXT=\"TOTAL_HOLDING_SHARES\"",
    "TEXT=\"PERCENTAGE\"",
];
const ANNOUNCEMENT_WRAPPER_SCHEMA_MARKERS: &[&str] =
    &["TEXT=\"PENGUMUMAN\"", "PT_BURSA_EFEK_INDONESIA_(BEI)"];
const ABOVE_FIVE_SCHEMA_MARKERS: &[&str] =
    &["TEXT=\"INVS\"", "REKENING_TAMPUNGAN_KSEI", "CLOSED_MEMBER-"];
const INVESTOR_TYPE_SCHEMA_MARKERS: &[&str] = &[
    "TEXT=\"STOCK_CODE\"",
    "TEXT=\"NUMBER_OF_SHARES\"",
    "TEXT=\"FOREIGN\"",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipPdfSchema {
    HolderRegister,
    AnnouncementWrapper,
    LegacyAboveFivePercent,
    LegacyInvestorType,
    Unknown,
}

impl OwnershipPdfSchema {
    pub fn label(self) -> &'static str {
        match self {
            Self::HolderRegister => "holder_register",
            Self::AnnouncementWrapper => "announcement_wrapper",
            Self::LegacyAboveFivePercent => "legacy_above5",
            Self::LegacyInvestorType => "legacy_investor_type",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
struct PageLine {
    x: f32,
    y: f32,
    text: String,
}

/// Extract mutool stext XML from a PDF file.
pub fn extract_pdf_stext(path: &Path) -> Result<String, IdxError> {
    check_mutool()?;

    let output = Command::new("mutool")
        .arg("convert")
        .arg("-F")
        .arg("stext")
        .arg("-o")
        .arg("-")
        .arg(path)
        .output()
        .map_err(|e| IdxError::PdfParseError(format!("failed to run mutool: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(IdxError::PdfParseError(format!(
            "mutool convert failed: {}",
            stderr.trim()
        )));
    }

    let xml = String::from_utf8(output.stdout)
        .map_err(|e| IdxError::PdfParseError(format!("invalid utf-8 stext output: {e}")))?;

    Ok(xml)
}

/// Classify a PDF schema from mutool stext XML before the row parser runs.
pub fn classify_stext_xml(xml: &str) -> OwnershipPdfSchema {
    let normalized = normalize_stext_for_classification(xml);

    if count_schema_markers(&normalized, HOLDER_REGISTER_SCHEMA_MARKERS) >= 5 {
        return OwnershipPdfSchema::HolderRegister;
    }
    if count_schema_markers(&normalized, ABOVE_FIVE_SCHEMA_MARKERS) >= 2 {
        return OwnershipPdfSchema::LegacyAboveFivePercent;
    }
    if count_schema_markers(&normalized, INVESTOR_TYPE_SCHEMA_MARKERS) >= 3 {
        return OwnershipPdfSchema::LegacyInvestorType;
    }
    if count_schema_markers(&normalized, ANNOUNCEMENT_WRAPPER_SCHEMA_MARKERS) >= 2 {
        return OwnershipPdfSchema::AnnouncementWrapper;
    }

    OwnershipPdfSchema::Unknown
}

/// Normalize stext XML for schema classification.
///
/// Newer KSEI PDFs use spaces in header text (e.g. `SHARE CODE` instead of
/// `SHARE_CODE`, `INVESTOR CLASSIFICATION` instead of `INVESTOR_TYPE`).  The
/// schema markers use the underscored form, so we replace spaces with
/// underscores inside `text="..."` attribute values to match both layouts.
fn normalize_stext_for_classification(xml: &str) -> String {
    let upper = xml.to_ascii_uppercase();
    let mut result = String::with_capacity(upper.len());
    let bytes = upper.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i..].starts_with(b"TEXT=\"") {
            result.push_str("TEXT=\"");
            i += r#"TEXT=""#.len();
            while i < bytes.len() && bytes[i] != b'"' {
                let ch = bytes[i] as char;
                result.push(if ch == ' ' { '_' } else { ch });
                i += 1;
            }
            if i < bytes.len() {
                result.push('"');
                i += 1;
            }
        } else {
            result.push(bytes[i] as char);
            i += 1;
        }
    }

    result
}

/// Parse a KSEI ownership PDF into raw rows.
/// Shells out to `mutool` for XML extraction, classifies the schema,
/// and only parses the supported holder-register layout.
pub fn parse_ksei_pdf(path: &Path) -> Result<Vec<KseiRawRow>, IdxError> {
    let xml = extract_pdf_stext(path)?;
    ensure_supported_schema(classify_stext_xml(&xml))?;
    parse_stext_xml(&xml)
}

/// Parse mutool stext XML output into raw rows.
/// Pure function — takes XML string, returns parsed rows.
pub fn parse_stext_xml(xml: &str) -> Result<Vec<KseiRawRow>, IdxError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut rows: Vec<KseiRawRow> = Vec::new();
    let mut current_page: Option<Vec<PageLine>> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.name().as_ref() == b"page" => {
                current_page = Some(Vec::new());
            }
            Ok(Event::Start(e)) if e.name().as_ref() == b"line" => {
                if let Some(page) = current_page.as_mut()
                    && let Some(line) = parse_line_attrs(&reader, &e)?
                {
                    page.push(line);
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"page" => {
                if let Some(page) = current_page.take() {
                    rows.extend(extract_rows_from_page(&page));
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(IdxError::PdfParseError(format!(
                    "failed to parse stext XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(rows)
}

/// Check if mutool is available in PATH.
pub fn check_mutool() -> Result<(), IdxError> {
    // mutool with no args prints usage to stderr and exits non-zero,
    // so we just check that the binary is found and executable.
    Command::new("mutool")
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| IdxError::PdfParseError(format!("mutool not found in PATH: {e}")))?;
    Ok(())
}

fn ensure_supported_schema(schema: OwnershipPdfSchema) -> Result<(), IdxError> {
    match schema {
        OwnershipPdfSchema::HolderRegister => Ok(()),
        OwnershipPdfSchema::AnnouncementWrapper => Err(IdxError::Unsupported(
            "IDX announcement wrapper PDFs are not importable; run `idx ownership discover` and use the `lamp1` attachment URL".to_string(),
        )),
        OwnershipPdfSchema::LegacyAboveFivePercent => Err(IdxError::Unsupported(
            "legacy IDX `above5` ownership PDFs are not supported for import; only the `above1` holder-register `lamp1` attachment is supported".to_string(),
        )),
        OwnershipPdfSchema::LegacyInvestorType => Err(IdxError::Unsupported(
            "legacy IDX `investor-type` ownership PDFs are not supported for import; only the `above1` holder-register `lamp1` attachment is supported".to_string(),
        )),
        OwnershipPdfSchema::Unknown => Err(IdxError::ParseError(
            "PDF did not match the supported KSEI holder-register layout".to_string(),
        )),
    }
}

fn count_schema_markers(haystack: &str, markers: &[&str]) -> usize {
    markers
        .iter()
        .filter(|marker| haystack.contains(**marker))
        .count()
}

fn parse_line_attrs(
    reader: &Reader<&[u8]>,
    event: &BytesStart<'_>,
) -> Result<Option<PageLine>, IdxError> {
    let mut bbox: Option<String> = None;
    let mut text: Option<String> = None;

    for attr_result in event.attributes().with_checks(false) {
        let attr = attr_result
            .map_err(|err| IdxError::PdfParseError(format!("invalid XML attribute: {err}")))?;

        match attr.key.as_ref() {
            b"bbox" => {
                bbox = Some(
                    attr.decode_and_unescape_value(reader.decoder())
                        .map_err(|err| {
                            IdxError::PdfParseError(format!("invalid XML bbox attribute: {err}"))
                        })?
                        .to_string(),
                );
            }
            b"text" => {
                text = Some(
                    attr.decode_and_unescape_value(reader.decoder())
                        .map_err(|err| {
                            IdxError::PdfParseError(format!("invalid XML text attribute: {err}"))
                        })?
                        .to_string(),
                );
            }
            _ => {}
        }
    }

    let Some(text) = text.map(|value| normalize_spaces(&value)) else {
        return Ok(None);
    };
    if text.is_empty() {
        return Ok(None);
    }

    let Some(bbox) = bbox else {
        return Ok(None);
    };
    let mut parts = bbox.split_whitespace();
    let x = parts.next().and_then(|value| value.parse::<f32>().ok());
    let y = parts.next().and_then(|value| value.parse::<f32>().ok());

    match (x, y) {
        (Some(x), Some(y)) => Ok(Some(PageLine { x, y, text })),
        _ => Ok(None),
    }
}

fn extract_rows_from_page(page: &[PageLine]) -> Vec<KseiRawRow> {
    let mut rows_by_y: HashMap<i32, Vec<PageLine>> = HashMap::new();
    for line in page {
        rows_by_y
            .entry(y_bucket(line.y))
            .or_default()
            .push(line.clone());
    }

    let mut y_keys: Vec<i32> = rows_by_y.keys().copied().collect();
    y_keys.sort_unstable();

    let mut rows = Vec::new();
    for y in y_keys {
        let Some(lines) = rows_by_y.get(&y) else {
            continue;
        };

        let mut sorted = lines.clone();
        sorted.sort_by(|left, right| left.x.total_cmp(&right.x));

        let texts: Vec<String> = sorted.into_iter().map(|line| line.text).collect();
        if is_header_row(&texts) {
            continue;
        }

        let row = parse_row_segments(&texts);
        if is_data_row(&row) {
            rows.push(row);
        }
    }

    rows
}

fn is_header_row(texts: &[String]) -> bool {
    texts
        .iter()
        .filter(|text| HEADER_LABELS.contains(&normalize_header_label(text).as_str()))
        .count()
        >= HEADER_MATCH_MIN
}

fn parse_row_segments(texts: &[String]) -> KseiRawRow {
    let mut row = KseiRawRow {
        date: String::new(),
        share_code: String::new(),
        issuer_name: String::new(),
        investor_name: String::new(),
        investor_type: String::new(),
        local_foreign: String::new(),
        nationality: String::new(),
        domicile: String::new(),
        holdings_scripless: String::new(),
        holdings_scrip: String::new(),
        total_holding_shares: String::new(),
        percentage: String::new(),
    };

    let mut remaining: Vec<String> = texts
        .iter()
        .map(|text| normalize_spaces(text))
        .filter(|text| !text.is_empty())
        .collect();
    if remaining.is_empty() {
        return row;
    }

    if let Some((date, share_code)) = split_date_and_share(&remaining[0]) {
        row.date = date;
        row.share_code = share_code;
        let _ = remaining.remove(0);
    }

    if row.date.is_empty() {
        return row;
    }

    if row.share_code.is_empty()
        && remaining
            .first()
            .is_some_and(|segment| is_share_code_like(segment))
    {
        row.share_code = remaining.remove(0);
    }

    if remaining
        .last()
        .is_some_and(|segment| is_percentage_like(segment))
    {
        row.percentage = remaining.pop().unwrap_or_default();
    }
    let numeric_tail = pop_numeric_tail(&mut remaining);
    match numeric_tail.as_slice() {
        [scripless, scrip, total] => {
            row.holdings_scripless = scripless.clone();
            row.holdings_scrip = scrip.clone();
            row.total_holding_shares = total.clone();
        }
        // Some PDFs omit the zero-valued scrip column entirely.
        [scripless, total] => {
            row.holdings_scripless = scripless.clone();
            row.holdings_scrip = "0".to_string();
            row.total_holding_shares = total.clone();
        }
        [total] => {
            row.total_holding_shares = total.clone();
        }
        _ => {}
    }

    let mut geo_fields = Vec::new();
    let has_locality = remaining
        .iter()
        .skip(2)
        .any(|segment| is_locality_marker(segment));
    let mut left_of_locality = false;
    while remaining.len() > 2 {
        let Some(candidate) = remaining.last().cloned() else {
            break;
        };

        if row.local_foreign.is_empty() && is_locality_marker(&candidate) {
            row.local_foreign = remaining.pop().unwrap_or_default();
            left_of_locality = true;
            continue;
        }

        let is_investor_type = match has_locality {
            true => {
                left_of_locality
                    && (is_investor_type_marker(&candidate)
                        || is_investor_classification(&candidate))
            }
            false => is_investor_type_marker(&candidate),
        };
        left_of_locality = false;
        if row.investor_type.is_empty() && is_investor_type {
            row.investor_type = remaining.pop().unwrap_or_default();
            continue;
        }

        if geo_fields.len() < 2 {
            geo_fields.push(remaining.pop().unwrap_or_default());
            continue;
        }

        break;
    }

    geo_fields.reverse();
    if let Some(first) = geo_fields.first() {
        row.nationality = first.clone();
    }
    if geo_fields.len() > 1 {
        row.domicile = geo_fields[1..].join(" ");
    }

    if let Some(first) = remaining.first() {
        row.issuer_name = first.clone();
    }
    if remaining.len() > 1 {
        row.investor_name = remaining[1..].join(" ");
    }

    row
}

fn split_date_and_share(segment: &str) -> Option<(String, String)> {
    let trimmed = segment.trim();
    if trimmed.len() < 11 {
        return None;
    }

    let date = trimmed.get(..11)?.to_string();
    if !is_ksei_date(&date) {
        return None;
    }

    let share_code = trimmed.get(11..).unwrap_or_default().trim().to_string();
    Some((date, share_code))
}

fn is_share_code_like(value: &str) -> bool {
    let trimmed = value.trim();
    (3..=8).contains(&trimmed.len())
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
}

fn pop_numeric_tail(remaining: &mut Vec<String>) -> Vec<String> {
    let mut numeric_tail = Vec::new();
    while numeric_tail.len() < 3
        && remaining
            .last()
            .is_some_and(|segment| is_id_number_like(segment))
    {
        numeric_tail.push(remaining.pop().unwrap_or_default());
    }
    numeric_tail.reverse();
    numeric_tail
}

fn is_id_number_like(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed != "-"
        && trimmed.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
}

fn is_investor_type_marker(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && trimmed.len() <= 4 && trimmed.chars().all(|ch| ch.is_ascii_uppercase())
}

fn is_investor_classification(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.chars().next().is_some_and(char::is_uppercase)
        && trimmed
            .chars()
            .all(|ch| ch.is_alphabetic() || " ()&,.-/'".contains(ch))
}

fn is_locality_marker(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_uppercase().as_str(),
        "L" | "F" | "A" | "D" | "LOCAL" | "FOREIGN" | "ASING" | "DOMESTIC"
    )
}

fn normalize_header_label(text: &str) -> String {
    let mut normalized = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch.to_ascii_uppercase());
        }
    }
    normalized
}

fn y_bucket(y: f32) -> i32 {
    (y / Y_TOLERANCE).round() as i32
}

fn normalize_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;

    for ch in input.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }

    out.trim().to_string()
}

fn is_data_row(row: &KseiRawRow) -> bool {
    is_ksei_date(&row.date)
        && is_percentage_like(&row.percentage)
        && !row.share_code.trim().is_empty()
        && !row.investor_name.trim().is_empty()
}

fn is_ksei_date(s: &str) -> bool {
    if s.len() != 11 {
        return false;
    }

    let mut parts = s.split('-');
    let day = parts.next();
    let mon = parts.next();
    let year = parts.next();

    if parts.next().is_some() {
        return false;
    }

    match (day, mon, year) {
        (Some(d), Some(m), Some(y)) => {
            d.len() == 2
                && d.chars().all(|c| c.is_ascii_digit())
                && m.len() == 3
                && m.chars().all(|c| c.is_ascii_alphabetic())
                && y.len() == 4
                && y.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

fn is_percentage_like(s: &str) -> bool {
    let cleaned = s.trim();
    if cleaned.is_empty() {
        return false;
    }

    let mut parts = cleaned.split(',');
    let left = parts.next();
    let right = parts.next();

    if parts.next().is_some() {
        return false;
    }

    match (left, right) {
        (Some(l), Some(r)) => {
            !l.is_empty()
                && l.chars().all(|c| c.is_ascii_digit())
                && !r.is_empty()
                && r.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::ownership::entities::normalize_ksei_row;

    use super::{
        OwnershipPdfSchema, check_mutool, classify_stext_xml, parse_ksei_pdf, parse_row_segments,
        parse_stext_xml,
    };

    #[test]
    fn test_parse_stext_xml_live_like_lines_extract_rows() {
        let xml = build_live_like_stext_xml();

        let rows = parse_stext_xml(&xml).expect("failed to parse live-like fixture XML");
        assert_eq!(rows.len(), 3);

        let first = &rows[0];
        assert_eq!(first.date, "27-Feb-2026");
        assert_eq!(first.share_code, "AADI");
        assert_eq!(first.issuer_name, "ADARO ANDALAN INDONESIA Tbk");
        assert_eq!(first.investor_name, "ADARO STRATEGIC INVESTMENTS");
        assert_eq!(first.investor_type, "CP");
        assert_eq!(first.local_foreign, "D");
        assert_eq!(first.nationality, "INDONESIA");
        assert_eq!(first.holdings_scripless, "3.200.142.830");
        assert_eq!(first.holdings_scrip, "0");
        assert_eq!(first.total_holding_shares, "3.200.142.830");
        assert_eq!(first.percentage, "66,18");

        let last = &rows[2];
        assert_eq!(last.share_code, "BBRI");
        assert_eq!(last.investor_name, "PT NUSANTARA CAPITAL");
        assert_eq!(last.investor_type, "ID");
        assert_eq!(last.local_foreign, "A");
        assert_eq!(last.nationality, "SINGAPORE");
        assert_eq!(last.percentage, "15,00");
    }

    #[test]
    fn test_parse_stext_xml_real_above1_excerpt_extracts_row() {
        let xml = include_str!("../../tests/fixtures/ksei_above1_stext_excerpt.xml");

        let rows = parse_stext_xml(xml).expect("failed to parse real above1 excerpt XML");
        assert_eq!(rows.len(), 1);

        let row = &rows[0];
        assert_eq!(row.date, "27-Feb-2026");
        assert_eq!(row.share_code, "AADI");
        assert_eq!(row.issuer_name, "ADARO ANDALAN INDONESIA Tbk");
        assert_eq!(row.investor_name, "ADARO STRATEGIC INVESTMENTS");
        assert_eq!(row.investor_type, "CP");
        assert_eq!(row.local_foreign, "D");
        assert_eq!(row.nationality, "INDONESIA");
        assert_eq!(row.holdings_scripless, "3.200.142.830");
        assert_eq!(row.holdings_scrip, "0");
        assert_eq!(row.total_holding_shares, "3.200.142.830");
        assert_eq!(row.percentage, "41,10");
    }

    #[test]
    fn test_parse_row_segments_missing_scrip_defaults_to_zero() {
        let texts = vec![
            "27-Apr-2026 AADI".to_string(),
            "ADARO ANDALAN INDONESIA Tbk".to_string(),
            "ADARO STRATEGIC INVESTMENTS".to_string(),
            "CP".to_string(),
            "D".to_string(),
            "INDONESIA".to_string(),
            "3.200.142.830".to_string(),
            "3.200.142.830".to_string(),
            "66,18".to_string(),
        ];

        let row = parse_row_segments(&texts);
        assert_eq!(row.date, "27-Apr-2026");
        assert_eq!(row.share_code, "AADI");
        assert_eq!(row.holdings_scripless, "3.200.142.830");
        assert_eq!(row.holdings_scrip, "0");
        assert_eq!(row.total_holding_shares, "3.200.142.830");
        assert_eq!(row.percentage, "66,18");
    }

    #[test]
    fn test_parse_row_segments_missing_scrip_normalizes_without_error() {
        let texts = vec![
            "27-Apr-2026 AADI".to_string(),
            "ADARO ANDALAN INDONESIA Tbk".to_string(),
            "ADARO STRATEGIC INVESTMENTS".to_string(),
            "CP".to_string(),
            "D".to_string(),
            "INDONESIA".to_string(),
            "3.200.142.830".to_string(),
            "3.200.142.830".to_string(),
            "66,18".to_string(),
        ];

        let row = parse_row_segments(&texts);
        let draft = normalize_ksei_row(&row).expect("missing scrip column should normalize");

        assert_eq!(draft.holdings_scripless, 3_200_142_830);
        assert_eq!(draft.holdings_scrip, 0);
        assert_eq!(draft.total_shares, 3_200_142_830);
    }

    #[test]
    fn spaced_register_reads_the_classification_word_as_the_investor_type() {
        let xml = include_str!("../../tests/fixtures/ksei_above1_spaced_stext_excerpt.xml");
        let rows = parse_stext_xml(xml).expect("spaced register parses");
        let holding = normalize_ksei_row(&rows[0]).expect("spaced row normalizes");
        assert_eq!(
            holding.investor_type.map(|code| code.0),
            Some("CORPORATE".to_string()),
            "stored as the XLSX register stores it"
        );
        assert_eq!(holding.nationality.as_deref(), Some("INDONESIA"));
        assert_eq!(holding.domicile, None);
        assert_eq!(holding.raw_investor_name, "PERSADA CAPITAL INVESTAMA");
    }

    #[test]
    fn classify_stext_xml_detects_supported_holder_register_schema() {
        let xml = include_str!("../../tests/fixtures/ksei_above1_stext_excerpt.xml");
        assert_eq!(classify_stext_xml(xml), OwnershipPdfSchema::HolderRegister);
    }

    #[test]
    fn classify_stext_xml_detects_announcement_wrapper_schema() {
        let xml = include_str!("../../tests/fixtures/ksei_announcement_wrapper_stext_excerpt.xml");
        assert_eq!(
            classify_stext_xml(xml),
            OwnershipPdfSchema::AnnouncementWrapper
        );
    }

    #[test]
    fn classify_stext_xml_detects_spaced_holder_register_schema() {
        let xml = include_str!("../../tests/fixtures/ksei_above1_spaced_stext_excerpt.xml");
        assert_eq!(classify_stext_xml(xml), OwnershipPdfSchema::HolderRegister);
    }

    #[test]
    fn classify_stext_xml_detects_legacy_above5_schema() {
        let xml = include_str!("../../tests/fixtures/ksei_above5_stext_excerpt.xml");
        assert_eq!(
            classify_stext_xml(xml),
            OwnershipPdfSchema::LegacyAboveFivePercent
        );
    }

    #[test]
    fn classify_stext_xml_detects_legacy_investor_type_schema() {
        let xml = include_str!("../../tests/fixtures/ksei_investor_type_stext_excerpt.xml");
        assert_eq!(
            classify_stext_xml(xml),
            OwnershipPdfSchema::LegacyInvestorType
        );
    }

    #[test]
    fn test_parse_ksei_pdf_real_file_row_count() {
        if check_mutool().is_err() {
            eprintln!("skipping mutool-dependent test: mutool not available");
            return;
        }

        let pdf_path =
            Path::new("/var/lib/openclaw/projects/idx-cli/research/ownership_202603.pdf");
        if !pdf_path.exists() {
            eprintln!("skipping mutool-dependent test: sample PDF not found");
            return;
        }

        let rows = parse_ksei_pdf(pdf_path).expect("failed to parse real KSEI PDF");
        assert!(
            rows.len() >= 7_200,
            "expected at least 7200 rows, got {}",
            rows.len()
        );
    }

    fn build_live_like_stext_xml() -> String {
        let mut xml = String::from(r#"<?xml version="1.0"?><document>"#);

        append_page(
            &mut xml,
            "page1",
            &[
                (31.56, 86.33, "DATE"),
                (56.64, 86.33, "SHARE_CODE"),
                (121.22, 86.33, "ISSUER_NAME"),
                (267.17, 86.33, "INVESTOR_NAME"),
                (390.89, 86.33, "INVESTOR_TYPE"),
                (434.11, 86.33, "LOCAL_FOREIGN"),
                (475.87, 86.33, "NATIONALITY"),
                (525.19, 86.33, "DOMICILE"),
                (574.63, 86.33, "HOLDINGS_SCRIPLESS"),
                (629.98, 86.33, "HOLDINGS_SCRIP"),
                (680.02, 86.33, "TOTAL_HOLDING_SHARES"),
                (741.22, 86.33, "PERCENTAGE"),
                (28.68, 91.01, "27-Feb-2026 AADI"),
                (85.10, 91.01, "ADARO ANDALAN INDONESIA Tbk"),
                (179.30, 91.01, "ADARO STRATEGIC INVESTMENTS"),
                (381.41, 91.01, "CP"),
                (424.75, 91.01, "D"),
                (504.07, 91.01, "INDONESIA"),
                (597.58, 91.01, "3.200.142.830"),
                (630.10, 91.01, "0"),
                (680.12, 91.01, "3.200.142.830"),
                (741.30, 91.01, "66,18"),
                (28.68, 96.01, "27-Feb-2026 AADI"),
                (85.10, 96.01, "ADARO ANDALAN INDONESIA Tbk"),
                (179.30, 96.01, "PUBLIC"),
                (381.41, 96.01, "OT"),
                (424.75, 96.01, "A"),
                (504.07, 96.01, "SINGAPORE"),
                (597.58, 96.01, "500.000.000"),
                (630.10, 96.01, "0"),
                (680.12, 96.01, "500.000.000"),
                (741.30, 96.01, "10,34"),
            ],
        );

        append_page(
            &mut xml,
            "page2",
            &[
                (28.68, 20.00, "27-Feb-2026 BBRI"),
                (85.10, 20.00, "BANK RAKYAT INDONESIA Tbk"),
                (179.30, 20.00, "PT NUSANTARA CAPITAL"),
                (381.41, 20.00, "ID"),
                (424.75, 20.00, "A"),
                (504.07, 20.00, "SINGAPORE"),
                (597.58, 20.00, "1.250.000.000"),
                (630.10, 20.00, "0"),
                (680.12, 20.00, "1.250.000.000"),
                (741.30, 20.00, "15,00"),
            ],
        );

        xml.push_str("</document>");
        xml
    }

    fn append_page(xml: &mut String, id: &str, lines: &[(f32, f32, &str)]) {
        xml.push_str(&format!(r#"<page id="{id}" width="792" height="612">"#));
        for (x, y, text) in lines {
            append_line(xml, *x, *y, text);
        }
        xml.push_str("</page>");
    }

    fn append_line(xml: &mut String, x: f32, y: f32, text: &str) {
        let width = x + (text.len() as f32 * 2.0);
        let height = y + 3.48;
        xml.push_str(&format!(
            r#"<line bbox="{x:.2} {y:.2} {width:.2} {height:.2}" text="{}"></line>"#,
            escape_xml_attr(text)
        ));
    }

    fn escape_xml_attr(text: &str) -> String {
        text.chars()
            .map(|ch| match ch {
                '&' => "&amp;".to_string(),
                '<' => "&lt;".to_string(),
                '>' => "&gt;".to_string(),
                '"' => "&quot;".to_string(),
                '\'' => "&apos;".to_string(),
                other => other.to_string(),
            })
            .collect::<String>()
    }

    mod properties {
        use chrono::NaiveDate;
        use proptest::prelude::*;

        use super::super::is_data_row;
        use super::*;
        use crate::mutation;
        use crate::ownership::types::{InvestorTypeCode, KseiHoldingDraft, Locality};

        const FIXTURES: &[&str] = &[
            include_str!("../../tests/fixtures/ksei_above1_stext_excerpt.xml"),
            include_str!("../../tests/fixtures/ksei_above1_spaced_stext_excerpt.xml"),
            include_str!("../../tests/fixtures/ksei_above1_stext_excerpt_prev.xml"),
            include_str!("../../tests/fixtures/ksei_above5_stext_excerpt.xml"),
        ];
        const TOKENS: &[&str] = &[
            "<page>",
            "</page>",
            "<line>",
            "</line>",
            "<line bbox=\"28.68 91.01 0 0\" text=\"27-Feb-2026 AADI\"></line>",
            "<line bbox=\"NaN inf 0 0\" text=\"41,10\"></line>",
            "bbox=\"",
            "text=\"",
            "\"",
            "<",
            ">",
            "&amp;",
            "&bogus;",
            "&#0;",
            "&#xD800;",
            " ",
            "41,10",
            "100,01",
            "3.200.142.830",
            "99999999999999999999",
            "30-Feb-2026",
            "27-Feb-2026",
            "D",
            "Corporate",
            "CP",
            "-",
        ];

        fn rows_are_holdings_within_the_rules(xml: &str) -> Result<(), TestCaseError> {
            let _ = classify_stext_xml(xml);
            for row in parse_stext_xml(xml).iter().flatten() {
                prop_assert!(
                    is_data_row(row),
                    "a row without date, code, investor or percentage: {:?}",
                    row
                );
                if let Ok(holding) = normalize_ksei_row(row) {
                    let broken = holding.broken_rule();
                    prop_assert!(broken.is_none(), "{:?}: {:?}", broken, holding);
                }
            }
            Ok(())
        }

        fn grouped(count: i64) -> String {
            let digits = count.to_string();
            let mut out = String::new();
            for (index, digit) in digits.chars().enumerate() {
                if index > 0 && (digits.len() - index).is_multiple_of(3) {
                    out.push('.');
                }
                out.push(digit);
            }
            out
        }

        #[derive(Debug, Clone)]
        struct Holder {
            date: NaiveDate,
            code: &'static str,
            code_in_own_line: bool,
            issuer: &'static str,
            investor: &'static str,
            investor_type: Option<&'static str>,
            locality: (&'static str, Locality),
            geo: (Option<&'static str>, Option<&'static str>),
            scripless: i64,
            scrip: Option<i64>,
            total: i64,
            percentage_bps: i64,
        }

        impl Holder {
            fn segments(&self) -> Vec<String> {
                let date = self.date.format("%d-%b-%Y").to_string();
                let mut segments = match self.code_in_own_line {
                    true => vec![date, self.code.to_string()],
                    false => vec![format!("{date} {}", self.code)],
                };
                segments.push(self.issuer.to_string());
                segments.push(self.investor.to_string());
                segments.extend(self.investor_type.map(str::to_string));
                segments.push(self.locality.0.to_string());
                segments.extend(self.geo.0.map(str::to_string));
                segments.extend(self.geo.1.map(str::to_string));
                segments.push(grouped(self.scripless));
                segments.extend(self.scrip.map(grouped));
                segments.push(grouped(self.total));
                segments.push(format!(
                    "{},{:02}",
                    self.percentage_bps / 100,
                    self.percentage_bps % 100
                ));
                segments
            }

            fn holding(&self) -> KseiHoldingDraft {
                KseiHoldingDraft {
                    ticker_code: self.code.to_string(),
                    issuer_name: Some(self.issuer.to_string()),
                    raw_investor_name: self.investor.to_string(),
                    investor_type: self
                        .investor_type
                        .map(|code| InvestorTypeCode(code.to_uppercase())),
                    locality: Some(self.locality.1),
                    nationality: self.geo.0.map(str::to_string),
                    domicile: self.geo.1.map(str::to_string),
                    holdings_scripless: self.scripless,
                    holdings_scrip: self.scrip.unwrap_or(0),
                    total_shares: self.total,
                    percentage_bps: self.percentage_bps,
                    report_date: self.date,
                }
            }
        }

        fn holder() -> impl Strategy<Value = Holder> {
            let shares = 0..=100_000_000_000_000i64;
            (
                (
                    (2000..2040i32, 1..=12u32, 1..=28u32).prop_map(|(year, month, day)| {
                        NaiveDate::from_ymd_opt(year, month, day).unwrap()
                    }),
                    prop::sample::select(vec!["AADI", "BBCA", "TRUE", "ZYRX", "BBRI"]),
                    any::<bool>(),
                    prop::sample::select(vec![
                        "ADARO ANDALAN INDONESIA Tbk",
                        "PT. BANK CENTRAL ASIA, Tbk.",
                        "Unilever Indonesia Tbk",
                    ]),
                    prop::sample::select(vec![
                        "PERSADA CAPITAL INVESTAMA",
                        "IR. T. PERMADI RACHMAT",
                        "BPJS KETENAGAKERJAAN - JHT",
                        "UBS AG SINGAPORE S/A CLIENT 2",
                        "PUBLIC",
                    ]),
                ),
                (
                    prop::sample::select(vec![
                        None,
                        Some("CP"),
                        Some("ID"),
                        Some("OT"),
                        Some("Corporate"),
                        Some("Individual"),
                        Some("Private Bank"),
                        Some("Financial Institutional"),
                        Some("Commanditaire Vennootschap (CV) Or Limited Partnership"),
                        Some("INSURANCE"),
                    ]),
                    prop::sample::select(vec![
                        ("D", Locality::Local),
                        ("L", Locality::Local),
                        ("A", Locality::Foreign),
                        ("F", Locality::Foreign),
                    ]),
                    prop::sample::select(vec![
                        (Some("INDONESIA"), None),
                        (Some("INDONESIAN"), Some("INDONESIA")),
                        (Some("SINGAPORE"), Some("UNITED STATES")),
                        (Some("Malaysia"), None),
                        (Some("THAI"), Some("THAILAND")),
                        (Some("US"), None),
                        (None, None),
                    ]),
                    shares.clone(),
                    proptest::option::of(shares.clone()),
                    shares,
                    0..=10_000i64,
                ),
            )
                .prop_map(
                    |(
                        (date, code, code_in_own_line, issuer, investor),
                        (investor_type, locality, geo, scripless, scrip, total, percentage_bps),
                    )| Holder {
                        date,
                        code,
                        code_in_own_line,
                        issuer,
                        investor,
                        investor_type,
                        locality,
                        geo,
                        scripless,
                        scrip,
                        total,
                        percentage_bps,
                    },
                )
        }

        fn register(
            pages: &[Vec<Holder>],
            spaced_header: bool,
            shuffled_lines: &[usize],
            kept_segments: &[bool],
        ) -> String {
            let header = [
                "DATE",
                "SHARE_CODE",
                "ISSUER_NAME",
                "INVESTOR_NAME",
                "INVESTOR_CLASSIFICATION",
                "LOCAL_FOREIGN",
                "NATIONALITY",
                "DOMICILE",
                "HOLDINGS_SCRIPLESS",
                "HOLDINGS_SCRIP",
                "TOTAL_HOLDING_SHARES",
                "PERCENTAGE",
            ];
            let mut xml = String::from(r#"<?xml version="1.0"?><document>"#);
            for (index, page) in pages.iter().enumerate() {
                let mut lines: Vec<(f32, f32, String)> = header
                    .iter()
                    .enumerate()
                    .map(|(column, label)| {
                        let label = match spaced_header {
                            true => label.replace('_', " "),
                            false => label.to_string(),
                        };
                        (30.0 + column as f32 * 60.0, 86.33, label)
                    })
                    .collect();
                for (row, holder) in page.iter().enumerate() {
                    let y = 91.01 + row as f32 * 5.0;
                    lines.extend(
                        holder
                            .segments()
                            .into_iter()
                            .enumerate()
                            .filter(|(column, _)| {
                                kept_segments
                                    .get(row * 16 + column)
                                    .copied()
                                    .unwrap_or(true)
                            })
                            .map(|(column, text)| (28.68 + column as f32 * 55.0, y, text)),
                    );
                }
                for (from, to) in shuffled_lines.iter().enumerate() {
                    let (from, to) = (from % lines.len(), to % lines.len());
                    lines.swap(from, to);
                }
                let lines: Vec<(f32, f32, &str)> = lines
                    .iter()
                    .map(|(x, y, text)| (*x, *y, text.as_str()))
                    .collect();
                append_page(&mut xml, &format!("page{index}"), &lines);
            }
            xml.push_str("</document>");
            xml
        }

        proptest! {
            #[test]
            fn any_text_is_holder_rows_or_an_error(text in "\\PC{0,400}") {
                rows_are_holdings_within_the_rules(&text)?;
            }

            #[test]
            fn a_mutated_register_is_holder_rows_or_an_error(
                fixture in prop::sample::select(FIXTURES),
                edits in mutation::edits(TOKENS),
            ) {
                rows_are_holdings_within_the_rules(&mutation::apply(fixture, &edits))?;
            }

            #[test]
            fn a_register_with_lines_lost_is_holdings_within_the_rules_or_an_error(
                page in prop::collection::vec(holder(), 1..5),
                kept_segments in prop::collection::vec(prop::bool::weighted(0.8), 64),
            ) {
                let xml = register(&[page], false, &[], &kept_segments);
                for row in parse_stext_xml(&xml).expect("generated register parses") {
                    if let Ok(holding) = normalize_ksei_row(&row) {
                        let broken = holding.broken_rule();
                        prop_assert!(broken.is_none(), "{:?}: {:?}", broken, holding);
                    }
                }
            }

            #[test]
            fn a_register_row_reads_back_as_the_holding_it_describes(
                pages in prop::collection::vec(prop::collection::vec(holder(), 1..5), 1..3),
                spaced_header in any::<bool>(),
                shuffled_lines in prop::collection::vec(any::<usize>(), 0..40),
            ) {
                let xml = register(&pages, spaced_header, &shuffled_lines, &[]);
                prop_assert_eq!(classify_stext_xml(&xml), OwnershipPdfSchema::HolderRegister);
                let holdings: Result<Vec<_>, _> = parse_stext_xml(&xml)
                    .expect("generated register parses")
                    .iter()
                    .map(normalize_ksei_row)
                    .collect();
                let expected: Vec<_> = pages.iter().flatten().map(Holder::holding).collect();
                prop_assert_eq!(holdings.as_ref().ok(), Some(&expected), "{:?}", holdings.as_ref().err());
            }
        }
    }
}
