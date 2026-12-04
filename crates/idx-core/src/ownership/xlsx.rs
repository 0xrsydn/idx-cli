//! Parser for the IDX "Pemegang Saham di Atas 1%" XLSX workbook.
//!
//! Since June 2026 IDX publishes the monthly above-1% holder register as an
//! XLSX file on the "Data Kepemilikan Saham" page instead of a PDF
//! announcement. The workbook has one sheet: a disclaimer block, a `[PUBLIC]`
//! marker, then a 12-column table (13 since October 2026, see
//! `IGNORED_HEADER`). Only those columns are accepted, so the daily above-5%
//! workbook and the investor-type / classification workbooks published on the
//! same page are rejected instead of mis-imported.

use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use chrono::{Duration, NaiveDate};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::IdxError;
use crate::ownership::entities::{normalize_investor_type, normalize_locality, parse_ksei_date};
use crate::ownership::types::KseiHoldingDraft;

const EXPECTED_HEADER: [&str; 12] = [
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

/// Columns IDX has added to the register that the import does not store yet.
/// The October 2026 register (as of 30 Oct) inserted CONTROLLER_OR_AFFILIATE
/// (`CONTROLLER`, `AFFILIATE OF THE CONTROLLER`, or blank) after
/// INVESTOR_CLASSIFICATION. Any other unknown column still fails the header.
const IGNORED_HEADER: [&str; 1] = ["CONTROLLER_OR_AFFILIATE"];

/// Rows above this line are disclaimer text; the header must appear before it.
const MAX_HEADER_SEARCH_ROWS: usize = 50;

pub fn supports_xlsx_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("xlsx"))
}

pub fn parse_above1_xlsx_file(path: &Path) -> Result<Vec<KseiHoldingDraft>, IdxError> {
    let bytes = fs::read(path).map_err(|e| {
        IdxError::Io(format!(
            "failed to read ownership XLSX {}: {e}",
            path.display()
        ))
    })?;
    parse_above1_xlsx_bytes(&bytes)
}

pub fn parse_above1_xlsx_bytes(bytes: &[u8]) -> Result<Vec<KseiHoldingDraft>, IdxError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| IdxError::ParseError(format!("failed to open ownership XLSX: {e}")))?;

    let shared_strings = match read_zip_entry(&mut zip, "xl/sharedStrings.xml")? {
        Some(xml) => parse_shared_strings(&xml)?,
        None => Vec::new(),
    };
    let sheet_name = first_worksheet_name(&mut zip)?;
    let sheet_xml = read_zip_entry(&mut zip, &sheet_name)?
        .ok_or_else(|| IdxError::ParseError(format!("ownership XLSX is missing {sheet_name}")))?;

    let rows = parse_sheet_rows(&sheet_xml, &shared_strings)?;
    drafts_from_rows(&rows)
}

fn read_zip_entry(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<String>, IdxError> {
    let mut file = match zip.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => {
            return Err(IdxError::ParseError(format!(
                "failed to read ownership XLSX entry {name}: {e}"
            )));
        }
    };
    super::read_zip_entry_bounded(&mut file, &format!("ownership XLSX entry {name}")).map(Some)
}

fn first_worksheet_name(zip: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<String, IdxError> {
    let mut sheets: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| name.starts_with("xl/worksheets/") && name.ends_with(".xml"))
        .filter(|name| !name["xl/worksheets/".len()..].contains('/'))
        .map(|name| name.into_owned())
        .collect();
    sheets.sort_by_key(|name| {
        name.trim_start_matches("xl/worksheets/sheet")
            .trim_end_matches(".xml")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    sheets
        .into_iter()
        .next()
        .ok_or_else(|| IdxError::ParseError("ownership XLSX has no worksheet".to_string()))
}

fn xml_error(context: &str, err: impl std::fmt::Display) -> IdxError {
    IdxError::ParseError(format!("failed to parse ownership XLSX {context}: {err}"))
}

/// Shared strings table: each `<si>` is one string, made of one `<t>` or
/// several rich-text runs `<r><t>`. Phonetic hints (`<rPh>`) are skipped.
fn parse_shared_strings(xml: &str) -> Result<Vec<String>, IdxError> {
    let mut reader = Reader::from_str(xml);
    let mut strings = Vec::new();
    let mut current: Option<String> = None;
    let mut in_text = false;
    let mut in_phonetic = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"si" => current = Some(String::new()),
                b"t" => in_text = true,
                b"rPh" => in_phonetic = true,
                _ => {}
            },
            Ok(Event::Empty(e)) if e.local_name().as_ref() == b"si" => {
                check_shared_string_count(strings.len())?;
                strings.push(String::new())
            }
            Ok(Event::Text(text)) if in_text && !in_phonetic => {
                if let Some(value) = current.as_mut() {
                    let unescaped = text
                        .unescape()
                        .map_err(|e| xml_error("shared strings", e))?;
                    value.push_str(&unescaped);
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"si" => {
                    check_shared_string_count(strings.len())?;
                    strings.push(current.take().unwrap_or_default())
                }
                b"t" => in_text = false,
                b"rPh" => in_phonetic = false,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(xml_error("shared strings", e)),
            _ => {}
        }
    }

    Ok(strings)
}

/// One sheet row: its 1-based Excel row number and column letters
/// (`A`, `B`, ...) mapped to cell text. Sheet XML omits blank rows, so the
/// number comes from the row's `r` attribute, not its position.
#[derive(Debug, Default)]
struct SheetRow {
    number: usize,
    cells: HashMap<String, String>,
}

fn row_number(element: &BytesStart<'_>, fallback: usize) -> Result<usize, IdxError> {
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|e| xml_error("worksheet", e))?;
        if attribute.key.local_name().as_ref() == b"r"
            && let Ok(number) = String::from_utf8_lossy(&attribute.value).trim().parse()
        {
            return Ok(number);
        }
    }
    Ok(fallback)
}

/// Bounds on one worksheet. Real above-1% registers hold about 7,000 rows
/// and a few MB of text.
const MAX_CELL_TEXT_BYTES: usize = 256 * 1024 * 1024;
const MAX_SHEET_ROWS: usize = 1_000_000;

fn text_cap_error() -> IdxError {
    xml_error(
        "worksheet",
        format!("cell text exceeds {MAX_CELL_TEXT_BYTES} bytes"),
    )
}

const MAX_SHARED_STRINGS: usize = 2_000_000;

fn check_shared_string_count(count: usize) -> Result<(), IdxError> {
    if count >= MAX_SHARED_STRINGS {
        return Err(xml_error(
            "shared strings",
            format!("more than {MAX_SHARED_STRINGS} entries"),
        ));
    }
    Ok(())
}

fn check_row_count(rows: usize) -> Result<(), IdxError> {
    if rows >= MAX_SHEET_ROWS {
        return Err(xml_error(
            "worksheet",
            format!("more than {MAX_SHEET_ROWS} rows"),
        ));
    }
    Ok(())
}

fn parse_sheet_rows(xml: &str, shared_strings: &[String]) -> Result<Vec<SheetRow>, IdxError> {
    let mut reader = Reader::from_str(xml);
    let mut rows = Vec::new();
    let mut row: Option<SheetRow> = None;
    let mut cell: Option<(String, String)> = None;
    let mut value = String::new();
    let mut in_value = false;
    let mut cell_text_bytes = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"row" => {
                    check_row_count(rows.len())?;
                    row = Some(SheetRow {
                        number: row_number(&e, rows.len() + 1)?,
                        cells: HashMap::new(),
                    })
                }
                b"c" => {
                    cell = Some(cell_ref_and_type(&e)?);
                    value.clear();
                }
                b"v" | b"t" if cell.is_some() => in_value = true,
                _ => {}
            },
            Ok(Event::Empty(e)) if e.local_name().as_ref() == b"row" => {
                check_row_count(rows.len())?;
                rows.push(SheetRow {
                    number: row_number(&e, rows.len() + 1)?,
                    cells: HashMap::new(),
                })
            }
            Ok(Event::Text(text)) if in_value => {
                let unescaped = text.unescape().map_err(|e| xml_error("worksheet", e))?;
                value.push_str(&unescaped);
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"v" | b"t" => in_value = false,
                b"c" => {
                    if let (Some((column, cell_type)), Some(current_row)) =
                        (cell.take(), row.as_mut())
                    {
                        let text = match cell_type.as_str() {
                            "s" => {
                                let index = value.trim().parse::<usize>().map_err(|e| {
                                    xml_error("worksheet", format!("bad shared string index: {e}"))
                                })?;
                                let shared = shared_strings.get(index).ok_or_else(|| {
                                    xml_error(
                                        "worksheet",
                                        format!("shared string {index} out of range"),
                                    )
                                })?;
                                // Check before copying: one large string may be
                                // referenced from many cells.
                                if cell_text_bytes + shared.len() > MAX_CELL_TEXT_BYTES {
                                    return Err(text_cap_error());
                                }
                                shared.clone()
                            }
                            // Excel stores the share code TRUE (TRINITI DINAMIK)
                            // as a boolean cell holding 1.
                            "b" => match value.trim() {
                                "1" => "TRUE".to_string(),
                                "0" => "FALSE".to_string(),
                                _ => value.clone(),
                            },
                            _ => value.clone(),
                        };
                        cell_text_bytes += text.len();
                        if cell_text_bytes > MAX_CELL_TEXT_BYTES {
                            return Err(text_cap_error());
                        }
                        current_row.cells.insert(column, text);
                    }
                }
                b"row" => {
                    if let Some(current_row) = row.take() {
                        rows.push(current_row);
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(xml_error("worksheet", e)),
            _ => {}
        }
    }

    Ok(rows)
}

fn cell_ref_and_type(element: &BytesStart<'_>) -> Result<(String, String), IdxError> {
    let mut column = String::new();
    let mut cell_type = String::new();
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|e| xml_error("worksheet", e))?;
        let raw = String::from_utf8_lossy(&attribute.value).to_string();
        match attribute.key.local_name().as_ref() {
            b"r" => column = raw.chars().take_while(char::is_ascii_alphabetic).collect(),
            b"t" => cell_type = raw,
            _ => {}
        }
    }
    if column.is_empty() {
        return Err(xml_error("worksheet", "cell without a reference"));
    }
    Ok((column, cell_type))
}

fn drafts_from_rows(rows: &[SheetRow]) -> Result<Vec<KseiHoldingDraft>, IdxError> {
    let (header_index, columns) = rows
        .iter()
        .take(MAX_HEADER_SEARCH_ROWS)
        .enumerate()
        .find_map(|(index, row)| header_columns(row).map(|columns| (index, columns)))
        .ok_or_else(|| {
            IdxError::ParseError(
                "ownership XLSX header did not match the above-1% holder register layout \
                 (DATE, SHARE_CODE, ... PERCENTAGE); the above-5% and investor-type \
                 workbooks are not supported"
                    .to_string(),
            )
        })?;

    let mut drafts = Vec::new();
    for row in &rows[header_index + 1..] {
        let line = row.number;
        let field = |name: &str| -> &str {
            columns
                .get(name)
                .and_then(|column| row.cells.get(column))
                .map(|value| value.trim())
                .unwrap_or("")
        };

        let ticker_code = field("SHARE_CODE");
        let investor_name = field("INVESTOR_NAME");
        if ticker_code.is_empty() && investor_name.is_empty() {
            continue;
        }
        if ticker_code.is_empty() || investor_name.is_empty() {
            return Err(IdxError::ParseError(format!(
                "ownership XLSX row {line} is missing SHARE_CODE or INVESTOR_NAME"
            )));
        }

        drafts.push(KseiHoldingDraft {
            ticker_code: ticker_code.to_string(),
            issuer_name: optional(field("ISSUER_NAME")),
            raw_investor_name: investor_name.to_string(),
            investor_type: normalize_investor_type(field("INVESTOR_CLASSIFICATION")),
            locality: normalize_locality(field("LOCAL_FOREIGN")),
            nationality: optional(field("NATIONALITY")),
            domicile: optional(field("DOMICILE")),
            holdings_scripless: parse_shares(field("HOLDINGS_SCRIPLESS"), line, false)?,
            holdings_scrip: parse_shares(field("HOLDINGS_SCRIP"), line, false)?,
            total_shares: parse_shares(field("TOTAL_HOLDING_SHARES"), line, true)?,
            percentage_bps: parse_percentage_bps(field("PERCENTAGE"), line)?,
            report_date: parse_report_date(field("DATE"), line)?,
        });
    }

    if drafts.is_empty() {
        return Err(IdxError::ParseError(
            "ownership XLSX contained a header but no holder rows".to_string(),
        ));
    }

    Ok(drafts)
}

/// Map header labels to column letters if `row` is exactly the expected header.
fn header_columns(row: &SheetRow) -> Option<HashMap<&'static str, String>> {
    let mut found: HashMap<&'static str, String> = HashMap::new();
    for (column, text) in &row.cells {
        let mut label = text.trim().to_ascii_uppercase().replace(' ', "_");
        if label.is_empty() {
            continue;
        }
        // Feb/Mar 2026 workbooks name the column INVESTOR_TYPE and hold codes
        // (CP, ID, ...); later ones use INVESTOR_CLASSIFICATION with words.
        if label == "INVESTOR_TYPE" {
            label = "INVESTOR_CLASSIFICATION".to_string();
        }
        if IGNORED_HEADER.contains(&label.as_str()) {
            continue;
        }
        let expected = EXPECTED_HEADER.iter().find(|name| **name == label)?;
        found.insert(expected, column.clone());
    }
    (found.len() == EXPECTED_HEADER.len()).then_some(found)
}

fn optional(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

fn parse_number(raw: &str, line: usize, name: &str) -> Result<f64, IdxError> {
    raw.replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            IdxError::ParseError(format!("ownership XLSX row {line}: invalid {name} '{raw}'"))
        })
}

fn parse_shares(raw: &str, line: usize, required: bool) -> Result<i64, IdxError> {
    if raw.is_empty() {
        return if required {
            Err(IdxError::ParseError(format!(
                "ownership XLSX row {line}: missing TOTAL_HOLDING_SHARES"
            )))
        } else {
            Ok(0)
        };
    }
    let value = parse_number(raw, line, "share count")?;
    if value < 0.0 || value.fract() != 0.0 || value > i64::MAX as f64 {
        return Err(IdxError::ParseError(format!(
            "ownership XLSX row {line}: share count '{raw}' is not a whole number"
        )));
    }
    Ok(value as i64)
}

/// `54.94` (percent) -> 5494 basis points. Excel stores values such as
/// `1.1499999999999999`, so round to the nearest basis point.
fn parse_percentage_bps(raw: &str, line: usize) -> Result<i64, IdxError> {
    let basis_points = (parse_number(raw, line, "PERCENTAGE")? * 100.0).round();
    if !(0.0..=10_000.0).contains(&basis_points) {
        return Err(IdxError::ParseError(format!(
            "ownership XLSX row {line}: PERCENTAGE '{raw}' is out of range"
        )));
    }
    Ok(basis_points as i64)
}

/// DATE is an Excel serial day number (`46265` = 2026-08-31); accept the
/// KSEI text form (`31-Aug-2026`) as well in case the cell is stored as text.
fn parse_report_date(raw: &str, line: usize) -> Result<NaiveDate, IdxError> {
    if let Ok(serial) = raw.parse::<f64>() {
        let days = serial.trunc() as i64;
        let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).expect("valid Excel epoch");
        if (1..=2_958_465).contains(&days) {
            return Ok(epoch + Duration::days(days));
        }
    }
    parse_ksei_date(raw).map_err(|_| {
        IdxError::ParseError(format!("ownership XLSX row {line}: invalid DATE '{raw}'"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<KseiHoldingDraft> {
        parse_above1_xlsx_bytes(include_bytes!(
            "../../tests/fixtures/ksei_above1_20260831_excerpt.xlsx"
        ))
        .expect("above-1% XLSX excerpt parses")
    }

    #[test]
    fn parses_above1_xlsx_excerpt() {
        let drafts = fixture();
        assert_eq!(drafts.len(), 17, "no row is silently dropped");
        assert!(
            drafts
                .iter()
                .all(|d| d.report_date == NaiveDate::from_ymd_opt(2026, 8, 31).unwrap())
        );

        let dwimuria = drafts
            .iter()
            .find(|d| {
                d.ticker_code == "BBCA" && d.raw_investor_name == "PT DWIMURIA INVESTAMA ANDALAN"
            })
            .expect("BBCA controlling holder present");
        assert_eq!(dwimuria.percentage_bps, 5494);
        assert_eq!(
            dwimuria.investor_type.as_ref().map(|t| t.0.as_str()),
            Some("CORPORATE")
        );
        assert_eq!(
            dwimuria.total_shares,
            dwimuria.holdings_scripless + dwimuria.holdings_scrip
        );
    }

    #[test]
    fn parses_october_2026_register_with_controller_column() {
        let drafts = parse_above1_xlsx_bytes(include_bytes!(
            "../../tests/fixtures/ksei_above1_20261030_excerpt.xlsx"
        ))
        .expect("October 2026 register with CONTROLLER_OR_AFFILIATE parses");
        assert_eq!(drafts.len(), 11);
        assert!(
            drafts
                .iter()
                .all(|d| d.report_date == NaiveDate::from_ymd_opt(2026, 10, 30).unwrap())
        );

        let timothy = drafts
            .iter()
            .find(|d| d.ticker_code == "ZYRX" && d.raw_investor_name == "TIMOTHY SIDDIK SHU")
            .expect("ZYRX controller present");
        assert_eq!(
            timothy.total_shares, 752_076_700,
            "the new column at F moved every later column right; fields are read by name"
        );
        assert_eq!(timothy.percentage_bps, 5641);
        assert_eq!(timothy.nationality.as_deref(), Some("INDONESIAN"));
        assert!(timothy.locality.is_some());
    }

    #[test]
    fn controller_column_is_optional_but_other_extras_are_not() {
        let mut labels = EXPECTED_HEADER.to_vec();
        labels.insert(5, "CONTROLLER_OR_AFFILIATE");
        let columns = header_columns(&header_row(&labels)).expect("13-column header accepted");
        assert_eq!(columns["LOCAL_FOREIGN"], "G");
        assert_eq!(columns["PERCENTAGE"], "M");

        labels[5] = "PENGENDALI";
        assert!(header_columns(&header_row(&labels)).is_none());
    }

    fn header_row(labels: &[&str]) -> SheetRow {
        sheet_row(1, labels)
    }

    fn sheet_row(number: usize, values: &[&str]) -> SheetRow {
        SheetRow {
            number,
            cells: values
                .iter()
                .enumerate()
                .filter(|(_, value)| !value.is_empty())
                .map(|(index, value)| {
                    (
                        ((b'A' + index as u8) as char).to_string(),
                        value.to_string(),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn accepts_legacy_investor_type_header() {
        let mut labels = EXPECTED_HEADER.to_vec();
        labels[4] = "INVESTOR_TYPE";
        let columns = header_columns(&header_row(&labels)).expect("legacy header accepted");
        assert_eq!(columns["INVESTOR_CLASSIFICATION"], "E");

        let row = sheet_row(
            2,
            &[
                "46112",
                "AADI",
                "ADARO ANDALAN INDONESIA Tbk",
                "GARIBALDI THOHIR",
                "ID",
                "L         ",
                "INDONESIAN",
                "INDONESIA",
                "454011607",
                "0",
                "454011607",
                "5.83",
            ],
        );
        let drafts = drafts_from_rows(&[header_row(&labels), row]).expect("legacy rows parse");
        assert_eq!(
            drafts[0].investor_type.as_ref().map(|t| t.0.as_str()),
            Some("ID")
        );
        assert_eq!(
            drafts[0].report_date,
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap()
        );
        assert!(drafts[0].locality.is_some());
    }

    #[test]
    fn boolean_cells_read_as_excel_displays_them() {
        let xml = r#"<worksheet><sheetData><row r="6687">
            <c r="A6687"><v>46295</v></c>
            <c r="B6687" t="b"><v>1</v></c>
            <c r="C6687" t="b"><v>0</v></c>
        </row></sheetData></worksheet>"#;
        let rows = parse_sheet_rows(xml, &[]).expect("sheet parses");
        assert_eq!(rows[0].cells["A"], "46295");
        assert_eq!(rows[0].cells["B"], "TRUE");
        assert_eq!(rows[0].cells["C"], "FALSE");
    }

    #[test]
    fn row_errors_report_excel_row_numbers() {
        let missing_investor = sheet_row(
            709,
            &["46265", "BBCA", "BANK CENTRAL ASIA Tbk", "", "Corporate"],
        );
        let err = drafts_from_rows(&[header_row(&EXPECTED_HEADER), missing_investor])
            .expect_err("row without investor rejected");
        assert!(err.to_string().contains("row 709"), "{err}");
    }

    #[test]
    fn rejects_header_with_unknown_or_missing_columns() {
        let mut labels = EXPECTED_HEADER.to_vec();
        labels[11] = "PERUBAHAN";
        assert!(header_columns(&header_row(&labels)).is_none());
        assert!(header_columns(&header_row(&EXPECTED_HEADER[..11])).is_none());
    }

    #[test]
    fn rounds_float_noise_in_percentages() {
        assert_eq!(parse_percentage_bps("1.1499999999999999", 1).unwrap(), 115);
        assert_eq!(parse_percentage_bps("41.1", 1).unwrap(), 4110);
        assert_eq!(
            parse_percentage_bps("100.00000000000001", 1).unwrap(),
            10_000,
            "Excel's float noise on a sole holder's 100% must not reject the row"
        );
        assert!(parse_percentage_bps("100.5", 1).is_err());
        assert!(parse_percentage_bps("-0.5", 1).is_err());
        assert!(parse_percentage_bps("NaN", 1).is_err());
    }

    #[test]
    fn parses_excel_serial_and_text_dates() {
        let expected = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        assert_eq!(parse_report_date("46265", 1).unwrap(), expected);
        assert_eq!(parse_report_date("31-Aug-2026", 1).unwrap(), expected);
        assert!(parse_report_date("not a date", 1).is_err());
    }

    #[test]
    fn rejects_above5_workbook() {
        let err = parse_above1_xlsx_bytes(include_bytes!(
            "../../tests/fixtures/ksei_above5_20260923_excerpt.xlsx"
        ))
        .expect_err("above-5% workbook must be rejected");
        assert!(
            err.to_string().contains("above-1% holder register layout"),
            "{err}"
        );
    }

    #[test]
    fn rejects_non_xlsx_bytes() {
        assert!(parse_above1_xlsx_bytes(b"%PDF-1.7 not a workbook").is_err());
    }

    mod properties {
        use proptest::prelude::*;
        use proptest::sample::Index;

        use super::*;
        use crate::mutation;
        use crate::ownership::types::{InvestorTypeCode, Locality};

        const AUGUST: &[u8] =
            include_bytes!("../../tests/fixtures/ksei_above1_20260831_excerpt.xlsx");
        const OCTOBER: &[u8] =
            include_bytes!("../../tests/fixtures/ksei_above1_20261030_excerpt.xlsx");
        const XML_TOKENS: &[&str] = &[
            "<row>",
            "</row>",
            "<row r=\"9\">",
            "<row r=\"-1\">",
            "<c r=\"A9\">",
            "<c>",
            "</c>",
            "<c r=\"B9\" t=\"s\"><v>",
            "<c r=\"C9\" t=\"b\"><v>",
            "<c r=\"D9\" t=\"inlineStr\"><is><t>",
            "<v>",
            "</v>",
            "<v>-1</v>",
            "<v>1e400</v>",
            "<v>NaN</v>",
            "<v>99999</v>",
            "<si><t>DATE</t></si>",
            "<si/>",
            "<rPh><t>",
            "&amp;",
            "&bogus;",
            "&#0;",
            "\"",
            "<",
            ">",
        ];
        const CELL_VALUES: &[&str] = &[
            "",
            " ",
            "0",
            "-0",
            "-1",
            "1e3",
            "1e400",
            "NaN",
            "inf",
            "-inf",
            "1,000",
            "100",
            "100.0",
            "100.004",
            "99.995",
            "-0.001",
            "0.5",
            "9223372036854775807",
            "9223372036854775808",
            "46265",
            "46265.75",
            "0",
            "2958465",
            "2958466",
            "31-Aug-2026",
            "31-aug-2026",
            "30-Feb-2026",
            "BBCA",
            "TRUE",
            "PT DWIMURIA",
            "CORPORATE",
            "L",
            "F",
            "D",
            "A",
            "X",
            "\u{661}\u{662}",
            "\u{a0}12",
        ];
        const LETTERS: [&str; 13] = [
            "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M",
        ];

        fn unpacked(bytes: &'static [u8]) -> (String, String) {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("fixture is a zip");
            let strings = read_zip_entry(&mut zip, "xl/sharedStrings.xml")
                .expect("fixture shared strings read")
                .expect("fixture has shared strings");
            let sheet_name = first_worksheet_name(&mut zip).expect("fixture has a sheet");
            let sheet = read_zip_entry(&mut zip, &sheet_name)
                .expect("fixture sheet read")
                .expect("fixture sheet present");
            (strings, sheet)
        }

        fn layout() -> impl Strategy<Value = (HashMap<&'static str, &'static str>, Vec<SheetRow>)> {
            (
                Just(LETTERS.to_vec()).prop_shuffle(),
                any::<bool>(),
                any::<bool>(),
                0..4usize,
            )
                .prop_map(|(letters, controller, legacy_label, disclaimers)| {
                    let mut labels: Vec<&'static str> = EXPECTED_HEADER.to_vec();
                    if controller {
                        labels.push("CONTROLLER_OR_AFFILIATE");
                    }
                    let columns: HashMap<_, _> = labels.iter().copied().zip(letters).collect();
                    let header = SheetRow {
                        number: disclaimers + 1,
                        cells: columns
                            .iter()
                            .map(|(label, letter)| {
                                let label = match (*label, legacy_label) {
                                    ("INVESTOR_CLASSIFICATION", true) => "investor type",
                                    (label, _) => label,
                                };
                                (letter.to_string(), label.to_string())
                            })
                            .collect(),
                    };
                    let mut preamble: Vec<SheetRow> = (0..disclaimers)
                        .map(|index| SheetRow {
                            number: index + 1,
                            cells: HashMap::from([(
                                "A".to_string(),
                                "[PUBLIC] DISCLAIMER".to_string(),
                            )]),
                        })
                        .collect();
                    preamble.push(header);
                    (columns, preamble)
                })
        }

        #[derive(Debug, Clone)]
        struct Holder {
            ticker: &'static str,
            issuer: &'static str,
            investor: &'static str,
            classification: (&'static str, Option<&'static str>),
            locality: (&'static str, Option<Locality>),
            nationality: &'static str,
            domicile: &'static str,
            scripless: Option<i64>,
            scrip: Option<i64>,
            total: i64,
            percentage_bps: i64,
            noise: i64,
            date: NaiveDate,
            date_as_text: bool,
            controller: &'static str,
        }

        impl Holder {
            fn cells(
                &self,
                columns: &HashMap<&'static str, &'static str>,
            ) -> HashMap<String, String> {
                let shares =
                    |count: Option<i64>| count.map(|count| count.to_string()).unwrap_or_default();
                let percent = self.percentage_bps as f64 / 100.0;
                let noisy = match percent > 0.0 {
                    true => f64::from_bits(percent.to_bits().wrapping_add_signed(self.noise)),
                    false => percent,
                };
                let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
                let date = match self.date_as_text {
                    true => self.date.format("%d-%b-%Y").to_string(),
                    false => (self.date - epoch).num_days().to_string(),
                };
                [
                    ("DATE", date),
                    ("SHARE_CODE", self.ticker.to_string()),
                    ("ISSUER_NAME", self.issuer.to_string()),
                    ("INVESTOR_NAME", self.investor.to_string()),
                    ("INVESTOR_CLASSIFICATION", self.classification.0.to_string()),
                    ("LOCAL_FOREIGN", self.locality.0.to_string()),
                    ("NATIONALITY", self.nationality.to_string()),
                    ("DOMICILE", self.domicile.to_string()),
                    ("HOLDINGS_SCRIPLESS", shares(self.scripless)),
                    ("HOLDINGS_SCRIP", shares(self.scrip)),
                    ("TOTAL_HOLDING_SHARES", self.total.to_string()),
                    ("PERCENTAGE", noisy.to_string()),
                    ("CONTROLLER_OR_AFFILIATE", self.controller.to_string()),
                ]
                .into_iter()
                .filter_map(|(label, value)| {
                    columns.get(label).map(|letter| (letter.to_string(), value))
                })
                .collect()
            }

            fn holding(&self) -> KseiHoldingDraft {
                let text =
                    |value: &str| Some(value.trim().to_string()).filter(|value| !value.is_empty());
                KseiHoldingDraft {
                    ticker_code: self.ticker.trim().to_string(),
                    issuer_name: text(self.issuer),
                    raw_investor_name: self.investor.trim().to_string(),
                    investor_type: self
                        .classification
                        .1
                        .map(|code| InvestorTypeCode(code.to_string())),
                    locality: self.locality.1,
                    nationality: text(self.nationality),
                    domicile: text(self.domicile),
                    holdings_scripless: self.scripless.unwrap_or(0),
                    holdings_scrip: self.scrip.unwrap_or(0),
                    total_shares: self.total,
                    percentage_bps: self.percentage_bps,
                    report_date: self.date,
                }
            }
        }

        fn holder() -> impl Strategy<Value = Holder> {
            let shares = 0..=1_000_000_000_000_000i64;
            let date = (2000..2040i32, 1..=12u32, 1..=28u32)
                .prop_map(|(year, month, day)| NaiveDate::from_ymd_opt(year, month, day).unwrap());
            (
                (
                    prop::sample::select(vec!["BBCA", "TRUE", " ZYRX "]),
                    prop::sample::select(vec!["BANK CENTRAL ASIA Tbk", "", "  "]),
                    prop::sample::select(vec![
                        "PT DWIMURIA INVESTAMA ANDALAN",
                        " TIMOTHY SIDDIK SHU ",
                        "&",
                    ]),
                    prop::sample::select(vec![
                        ("CORPORATE", Some("CORPORATE")),
                        ("cp", Some("CP")),
                        ("", None),
                    ]),
                    prop::sample::select(vec![
                        ("L         ", Some(Locality::Local)),
                        ("a", Some(Locality::Foreign)),
                        ("LOCAL", None),
                        ("", None),
                    ]),
                    prop::sample::select(vec!["INDONESIAN", ""]),
                    prop::sample::select(vec!["INDONESIA", " SINGAPORE", ""]),
                ),
                (
                    proptest::option::of(shares.clone()),
                    proptest::option::of(shares.clone()),
                    shares,
                    0..=10_000i64,
                    -2..=2i64,
                    date,
                    any::<bool>(),
                    prop::sample::select(vec!["CONTROLLER", "AFFILIATE OF THE CONTROLLER", ""]),
                ),
            )
                .prop_map(
                    |(
                        (ticker, issuer, investor, classification, locality, nationality, domicile),
                        (
                            scripless,
                            scrip,
                            total,
                            percentage_bps,
                            noise,
                            date,
                            date_as_text,
                            controller,
                        ),
                    )| Holder {
                        ticker,
                        issuer,
                        investor,
                        classification,
                        locality,
                        nationality,
                        domicile,
                        scripless,
                        scrip,
                        total,
                        percentage_bps,
                        noise,
                        date,
                        date_as_text,
                        controller,
                    },
                )
        }

        fn row_values() -> impl Strategy<Value = Vec<(&'static str, &'static str)>> {
            let typical = |label: &str| -> Vec<&'static str> {
                match label {
                    "DATE" => vec!["46265", "46265.75", "31-Aug-2026", "1", "2958465"],
                    "SHARE_CODE" | "INVESTOR_NAME" => vec!["BBCA", "TRUE", " PT DWIMURIA "],
                    "HOLDINGS_SCRIPLESS" | "HOLDINGS_SCRIP" | "TOTAL_HOLDING_SHARES" => {
                        vec!["0", "454011607", "1,000", "1e3", "100.0"]
                    }
                    "PERCENTAGE" => vec!["0", "54.94", "1.1499999999999999", "100", "99.995"],
                    _ => vec!["CORPORATE", "L", "INDONESIA", ""],
                }
            };
            EXPECTED_HEADER
                .iter()
                .chain(&IGNORED_HEADER)
                .map(|label| {
                    let value = prop_oneof![
                        6 => prop::sample::select(typical(label)),
                        1 => prop::sample::select(CELL_VALUES),
                    ];
                    (Just(*label), value)
                })
                .collect::<Vec<_>>()
        }

        fn holdings_within_the_rules(
            parsed: &Result<Vec<KseiHoldingDraft>, IdxError>,
        ) -> Result<(), TestCaseError> {
            for holding in parsed.iter().flatten() {
                let broken = holding.broken_rule();
                prop_assert!(broken.is_none(), "{:?}: {:?}", broken, holding);
            }
            Ok(())
        }

        proptest! {
            #[test]
            fn any_bytes_are_a_register_or_an_error(
                bytes in prop::collection::vec(any::<u8>(), 0..2048),
                zip_magic in any::<bool>(),
            ) {
                let bytes = match zip_magic {
                    true => [b"PK\x03\x04".as_slice(), &bytes].concat(),
                    false => bytes,
                };
                holdings_within_the_rules(&parse_above1_xlsx_bytes(&bytes))?;
            }

            #[test]
            fn a_corrupted_workbook_is_a_register_or_an_error(
                october in any::<bool>(),
                writes in prop::collection::vec((any::<Index>(), any::<u8>()), 1..8),
                cut in proptest::option::weighted(0.2, any::<Index>()),
            ) {
                let workbook = if october { OCTOBER } else { AUGUST };
                let corrupted = mutation::corrupt(workbook, &writes, cut);
                holdings_within_the_rules(&parse_above1_xlsx_bytes(&corrupted))?;
            }

            #[test]
            fn a_mutated_worksheet_is_a_register_or_an_error(
                october in any::<bool>(),
                sheet_edits in mutation::edits(XML_TOKENS),
                string_edits in proptest::option::weighted(0.3, mutation::edits(XML_TOKENS)),
            ) {
                let (strings, sheet) = unpacked(if october { OCTOBER } else { AUGUST });
                let strings = match &string_edits {
                    Some(edits) => mutation::apply(&strings, edits),
                    None => strings,
                };
                let parsed = parse_shared_strings(&strings)
                    .and_then(|strings| parse_sheet_rows(&mutation::apply(&sheet, &sheet_edits), &strings))
                    .and_then(|rows| drafts_from_rows(&rows));
                holdings_within_the_rules(&parsed)?;
            }

            #[test]
            fn any_cell_values_are_holdings_within_the_rules_or_an_error(
                (columns, mut rows) in layout(),
                values in prop::collection::vec(row_values(), 1..4),
            ) {
                let first = rows.len() + 1;
                rows.extend(values.iter().enumerate().map(|(index, values)| SheetRow {
                    number: first + index,
                    cells: values
                        .iter()
                        .filter_map(|(label, value)| columns.get(label).map(|letter| (letter.to_string(), value.to_string())))
                        .collect(),
                }));
                let parsed = drafts_from_rows(&rows);
                if let Err(err) = &parsed {
                    let message = err.to_string();
                    let names_a_row = (first..first + values.len())
                        .any(|row| message.contains(&format!("row {row}:")) || message.contains(&format!("row {row} ")));
                    prop_assert!(names_a_row || message.contains("no holder rows"), "{}", message);
                }
                holdings_within_the_rules(&parsed)?;
            }

            #[test]
            fn a_register_row_reads_back_as_the_holding_it_describes(
                (columns, mut rows) in layout(),
                holders in prop::collection::vec(holder(), 1..6),
                blank_after in prop::collection::vec(any::<bool>(), 6),
            ) {
                for (holder, blank) in holders.iter().zip(&blank_after) {
                    let number = rows.len() + 1;
                    rows.push(SheetRow { number, cells: holder.cells(&columns) });
                    if *blank {
                        rows.push(SheetRow { number: number + 1, cells: HashMap::new() });
                    }
                }
                let expected: Vec<_> = holders.iter().map(Holder::holding).collect();
                let parsed = drafts_from_rows(&rows);
                prop_assert_eq!(parsed.as_ref().ok(), Some(&expected), "{:?}", parsed.as_ref().err());
                holdings_within_the_rules(&parsed)?;
            }
        }
    }
}
