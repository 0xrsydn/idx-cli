use std::fs;
use std::io::Cursor;
use std::path::Path;

use chrono::NaiveDate;

use crate::error::IdxError;
use crate::ownership::types::{InvestorTypeCode, KseiHoldingDraft, Locality};

const EXPECTED_HEADER: &[&str] = &[
    "Date",
    "Code",
    "Type",
    "Sec. Num",
    "Price",
    "Local IS",
    "Local CP",
    "Local PF",
    "Local IB",
    "Local ID",
    "Local MF",
    "Local SC",
    "Local FD",
    "Local OT",
    "Total",
    "Foreign IS",
    "Foreign CP",
    "Foreign PF",
    "Foreign IB",
    "Foreign ID",
    "Foreign MF",
    "Foreign SC",
    "Foreign FD",
    "Foreign OT",
    "Total",
];

const LOCAL_BUCKETS: &[(&str, usize)] = &[
    ("IS", 5),
    ("CP", 6),
    ("PF", 7),
    ("IB", 8),
    ("ID", 9),
    ("MF", 10),
    ("SC", 11),
    ("FD", 12),
    ("OT", 13),
];

const FOREIGN_BUCKETS: &[(&str, usize)] = &[
    ("IS", 15),
    ("CP", 16),
    ("PF", 17),
    ("IB", 18),
    ("ID", 19),
    ("MF", 20),
    ("SC", 21),
    ("FD", 22),
    ("OT", 23),
];

pub fn supports_local_archive_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| {
            let ext = value.trim().to_ascii_lowercase();
            ext == "txt" || ext == "zip"
        })
        .unwrap_or(false)
}

pub fn parse_balancepos_file(path: &Path) -> Result<Vec<KseiHoldingDraft>, IdxError> {
    let raw = match path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("txt") => fs::read_to_string(path).map_err(|e| {
            IdxError::Io(format!(
                "failed to read KSEI archive TXT {}: {e}",
                path.display()
            ))
        })?,
        Some("zip") => extract_txt_from_zip(path)?,
        _ => {
            return Err(IdxError::InvalidInput(format!(
                "unsupported local ownership archive file {}; expected .txt or .zip",
                path.display()
            )));
        }
    };

    parse_balancepos_text(&raw)
}

pub fn parse_balancepos_text(raw: &str) -> Result<Vec<KseiHoldingDraft>, IdxError> {
    let mut lines = raw.lines().filter(|line| !line.trim().is_empty());
    let header = lines
        .next()
        .ok_or_else(|| IdxError::ParseError("empty KSEI archive TXT input".to_string()))?;
    validate_header(header)?;

    let mut drafts = Vec::new();
    for (line_number, line) in lines.enumerate() {
        let columns: Vec<&str> = line.split('|').map(str::trim).collect();
        if columns.len() != EXPECTED_HEADER.len() {
            return Err(IdxError::ParseError(format!(
                "invalid KSEI archive TXT row {}: expected {} columns, got {}",
                line_number + 2,
                EXPECTED_HEADER.len(),
                columns.len()
            )));
        }

        if !columns[2].eq_ignore_ascii_case("EQUITY") {
            continue;
        }

        let row = line_number + 2;
        let report_date = parse_archive_date(columns[0])?;
        let ticker_code = columns[1].trim().to_uppercase();
        let sec_num = parse_archive_number(columns[3], row, "Sec. Num")?;
        if sec_num <= 0 {
            continue;
        }
        if ticker_code.is_empty() {
            return Err(IdxError::ParseError(format!(
                "invalid KSEI archive TXT row {row}: missing Code"
            )));
        }

        let issue = ArchiveIssue {
            row,
            ticker_code: &ticker_code,
            report_date,
            sec_num,
        };
        append_bucket_drafts(
            &mut drafts,
            &issue,
            columns.as_slice(),
            Locality::Local,
            LOCAL_BUCKETS,
        )?;
        append_bucket_drafts(
            &mut drafts,
            &issue,
            columns.as_slice(),
            Locality::Foreign,
            FOREIGN_BUCKETS,
        )?;
    }

    if drafts.is_empty() {
        return Err(IdxError::ParseError(
            "no importable EQUITY rows found in KSEI archive TXT".to_string(),
        ));
    }

    Ok(drafts)
}

fn extract_txt_from_zip(path: &Path) -> Result<String, IdxError> {
    let bytes = fs::read(path).map_err(|e| {
        IdxError::Io(format!(
            "failed to read KSEI archive ZIP {}: {e}",
            path.display()
        ))
    })?;
    let cursor = Cursor::new(bytes);
    let mut zip = zip::ZipArchive::new(cursor)
        .map_err(|e| IdxError::ParseError(format!("failed to open KSEI archive ZIP: {e}")))?;

    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|e| {
            IdxError::ParseError(format!("failed to read KSEI archive ZIP entry: {e}"))
        })?;
        if file.is_dir() {
            continue;
        }

        let Ok(name) = file.name().map(|name| name.to_ascii_lowercase()) else {
            continue;
        };
        if !name.ends_with(".txt") {
            continue;
        }

        return super::read_zip_entry_bounded(&mut file, "KSEI archive TXT entry");
    }

    Err(IdxError::ParseError(
        "KSEI archive ZIP did not contain a TXT payload".to_string(),
    ))
}

fn validate_header(header: &str) -> Result<(), IdxError> {
    let columns: Vec<&str> = header.split('|').map(str::trim).collect();
    if columns != EXPECTED_HEADER {
        return Err(IdxError::ParseError(
            "KSEI archive TXT header did not match the expected balancepos layout".to_string(),
        ));
    }
    Ok(())
}

fn parse_archive_date(raw: &str) -> Result<NaiveDate, IdxError> {
    let trimmed = raw.trim();
    if trimmed.len() != 11 || !trimmed.is_ascii() {
        return Err(IdxError::ParseError(format!(
            "invalid KSEI archive date `{trimmed}`"
        )));
    }

    let canonical = format!(
        "{}-{}-{}",
        &trimmed[..2],
        titlecase_month(&trimmed[3..6]),
        &trimmed[7..11]
    );

    NaiveDate::parse_from_str(&canonical, "%d-%b-%Y")
        .map_err(|e| IdxError::ParseError(format!("invalid KSEI archive date `{trimmed}`: {e}")))
}

fn titlecase_month(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    let mut chars = upper.chars();
    match chars.next() {
        Some(first) => {
            let mut output = String::new();
            output.push(first.to_ascii_uppercase());
            output.push_str(&chars.as_str().to_ascii_lowercase());
            output
        }
        None => String::new(),
    }
}

fn parse_archive_number(raw: &str, line_number: usize, field: &str) -> Result<i64, IdxError> {
    raw.trim().parse::<i64>().map_err(|e| {
        IdxError::ParseError(format!(
            "invalid KSEI archive TXT value in row {line_number} field `{field}`: {e}"
        ))
    })
}

struct ArchiveIssue<'a> {
    row: usize,
    ticker_code: &'a str,
    report_date: NaiveDate,
    sec_num: i64,
}

fn append_bucket_drafts(
    drafts: &mut Vec<KseiHoldingDraft>,
    issue: &ArchiveIssue<'_>,
    columns: &[&str],
    locality: Locality,
    buckets: &[(&str, usize)],
) -> Result<(), IdxError> {
    let ArchiveIssue {
        row,
        ticker_code,
        report_date,
        sec_num,
    } = *issue;
    for (investor_type, column_index) in buckets {
        let field = format!("{} {investor_type}", synthetic_side(locality));
        let shares = parse_archive_number(columns[*column_index], row, &field)?;
        if shares <= 0 {
            continue;
        }
        let percentage_bps = percentage_of_issue_bps(shares, sec_num).ok_or_else(|| {
            IdxError::ParseError(format!(
                "invalid KSEI archive TXT row {row}: {ticker_code} {field} holds {shares} shares, \
                 more than its Sec. Num {sec_num}"
            ))
        })?;

        drafts.push(KseiHoldingDraft {
            ticker_code: ticker_code.to_string(),
            issuer_name: None,
            raw_investor_name: synthetic_holder_name(locality, investor_type),
            investor_type: Some(InvestorTypeCode((*investor_type).to_string())),
            locality: Some(locality),
            nationality: None,
            domicile: None,
            holdings_scripless: shares,
            holdings_scrip: 0,
            total_shares: shares,
            percentage_bps,
            report_date,
        });
    }

    Ok(())
}

fn synthetic_side(locality: Locality) -> &'static str {
    match locality {
        Locality::Local => "Local",
        Locality::Foreign => "Foreign",
    }
}

fn synthetic_holder_name(locality: Locality, investor_type: &str) -> String {
    let prefix = match locality {
        Locality::Local => "LOCAL",
        Locality::Foreign => "FOREIGN",
    };
    format!("KSEI AGGREGATE {prefix} {investor_type}")
}

fn percentage_of_issue_bps(shares: i64, sec_num: i64) -> Option<i64> {
    if shares > sec_num {
        return None;
    }
    let rounded = (i128::from(shares) * 10_000 + i128::from(sec_num) / 2) / i128::from(sec_num);
    i64::try_from(rounded).ok()
}

#[cfg(test)]
mod tests {
    use super::parse_balancepos_text;
    use crate::ownership::entities::normalize_ksei_row;
    use crate::ownership::parser::parse_stext_xml;
    use crate::ownership::types::Locality;

    #[test]
    fn parses_balancepos_excerpt_into_bucket_holders() {
        let raw = include_str!("../../tests/fixtures/ksei_balancepos_20260227_excerpt.txt");
        let drafts = parse_balancepos_text(raw).expect("balancepos excerpt parses");

        let local_cp = drafts
            .iter()
            .find(|draft| {
                draft.ticker_code == "AADI"
                    && draft.investor_type.as_ref().map(|code| code.0.as_str()) == Some("CP")
                    && draft.locality == Some(Locality::Local)
            })
            .expect("AADI local CP bucket");

        assert_eq!(local_cp.raw_investor_name, "KSEI AGGREGATE LOCAL CP");
        assert_eq!(local_cp.total_shares, 5_035_745_466);
        assert_eq!(local_cp.percentage_bps, 6467);
    }

    #[test]
    fn balancepos_cross_check_contains_pdf_holder_bucket() {
        let pdf_rows = parse_stext_xml(include_str!(
            "../../tests/fixtures/ksei_above1_stext_excerpt.xml"
        ))
        .expect("pdf fixture rows");
        let pdf_drafts: Vec<_> = pdf_rows
            .iter()
            .map(normalize_ksei_row)
            .collect::<Result<_, _>>()
            .expect("normalized pdf drafts");
        let archive_drafts = parse_balancepos_text(include_str!(
            "../../tests/fixtures/ksei_balancepos_20260227_excerpt.txt"
        ))
        .expect("archive drafts");

        let pdf_local_cp = pdf_drafts
            .iter()
            .find(|draft| {
                draft.ticker_code == "AADI"
                    && draft.investor_type.as_ref().map(|code| code.0.as_str()) == Some("CP")
                    && draft.locality == Some(Locality::Local)
            })
            .expect("pdf local cp");
        let archive_local_cp = archive_drafts
            .iter()
            .find(|draft| {
                draft.ticker_code == "AADI"
                    && draft.investor_type.as_ref().map(|code| code.0.as_str()) == Some("CP")
                    && draft.locality == Some(Locality::Local)
            })
            .expect("archive local cp");

        assert_eq!(pdf_local_cp.report_date, archive_local_cp.report_date);
        assert!(pdf_local_cp.total_shares <= archive_local_cp.total_shares);
        assert!(pdf_local_cp.percentage_bps <= archive_local_cp.percentage_bps);
    }

    #[test]
    fn rejects_a_bucket_above_its_issue_and_a_blank_code() {
        let header = super::EXPECTED_HEADER.join("|");
        let archive = |code: &str, foreign_sc: &str| {
            format!(
                "{header}\n27-FEB-2026|{code}|EQUITY|1|9250|0|0|0|0|0|0|0|0|0|0|0|0|0|0|0|0|{foreign_sc}|0|0|{foreign_sc}"
            )
        };
        for (code, foreign_sc, rule) in [
            (
                "AADI",
                "2",
                "Foreign SC holds 2 shares, more than its Sec. Num 1",
            ),
            ("AADI", "922337203685477580", "more than its Sec. Num 1"),
            ("  ", "1", "missing Code"),
        ] {
            let err = parse_balancepos_text(&archive(code, foreign_sc))
                .expect_err("an impossible holding fails the import");
            assert!(err.to_string().contains("row 2"), "{err}");
            assert!(err.to_string().contains(rule), "{err}");
        }
        assert_eq!(
            parse_balancepos_text(&archive("AADI", "1")).unwrap()[0].percentage_bps,
            10_000,
            "a bucket holding the whole issue is 100%"
        );
    }

    #[test]
    fn non_ascii_archive_dates_are_parse_errors_not_panics() {
        assert!(
            super::parse_archive_date("1éJan-2026").is_err(),
            "11 bytes, but byte offsets would split the 'é'"
        );
        assert_eq!(
            super::parse_archive_date("27-FEB-2026").unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 2, 27).unwrap()
        );
    }

    mod properties {
        use chrono::NaiveDate;
        use proptest::prelude::*;

        use super::super::{EXPECTED_HEADER, FOREIGN_BUCKETS, LOCAL_BUCKETS};
        use super::*;
        use crate::error::IdxError;
        use crate::mutation;
        use crate::ownership::types::{InvestorTypeCode, KseiHoldingDraft};

        const FIXTURE: &str =
            include_str!("../../tests/fixtures/ksei_balancepos_20260227_excerpt.txt");
        const TOKENS: &[&str] = &[
            "|",
            "||",
            "\n",
            "\r\n",
            "EQUITY",
            "CORPORATE BOND",
            "0",
            "-1",
            "-7786891760",
            "9223372036854775807",
            "99999999999999999999",
            "27-FEB-2026",
            "30-FEB-2026",
            "1\u{e9}Jan-2026",
            " ",
            "",
        ];

        #[derive(Debug, Clone)]
        struct Row {
            date: (&'static str, NaiveDate),
            code: &'static str,
            kind: &'static str,
            sec_num: i64,
            local: Vec<i64>,
            foreign: Vec<i64>,
        }

        impl Row {
            fn line(&self) -> String {
                let total = |buckets: &[i64]| {
                    buckets
                        .iter()
                        .map(|shares| i128::from(*shares))
                        .sum::<i128>()
                };
                let mut columns = vec![
                    self.date.0.to_string(),
                    self.code.to_string(),
                    self.kind.to_string(),
                    self.sec_num.to_string(),
                    "9250".to_string(),
                ];
                columns.extend(self.local.iter().map(i64::to_string));
                columns.push(total(&self.local).to_string());
                columns.extend(self.foreign.iter().map(i64::to_string));
                columns.push(total(&self.foreign).to_string());
                columns.join("|")
            }

            fn holdings(&self) -> Option<Vec<KseiHoldingDraft>> {
                if !self.kind.eq_ignore_ascii_case("EQUITY") || self.sec_num <= 0 {
                    return Some(Vec::new());
                }
                let oversized = self
                    .local
                    .iter()
                    .chain(&self.foreign)
                    .any(|shares| *shares > self.sec_num);
                if self.code.trim().is_empty() || oversized {
                    return None;
                }
                let side =
                    |locality: Locality, name: &str, buckets: &[i64], codes: &[(&str, usize)]| {
                        buckets
                            .iter()
                            .zip(codes)
                            .filter(|(shares, _)| **shares > 0)
                            .map(|(shares, (code, _))| KseiHoldingDraft {
                                ticker_code: self.code.trim().to_uppercase(),
                                issuer_name: None,
                                raw_investor_name: format!("KSEI AGGREGATE {name} {code}"),
                                investor_type: Some(InvestorTypeCode(code.to_string())),
                                locality: Some(locality),
                                nationality: None,
                                domicile: None,
                                holdings_scripless: *shares,
                                holdings_scrip: 0,
                                total_shares: *shares,
                                percentage_bps: ((i128::from(*shares) * 10_000
                                    + i128::from(self.sec_num) / 2)
                                    / i128::from(self.sec_num))
                                    as i64,
                                report_date: self.date.1,
                            })
                            .collect::<Vec<_>>()
                    };
                let mut holdings = side(Locality::Local, "LOCAL", &self.local, LOCAL_BUCKETS);
                holdings.extend(side(
                    Locality::Foreign,
                    "FOREIGN",
                    &self.foreign,
                    FOREIGN_BUCKETS,
                ));
                Some(holdings)
            }
        }

        fn date() -> impl Strategy<Value = (&'static str, NaiveDate)> {
            prop::sample::select(vec![
                ("27-FEB-2026", (2026, 2, 27)),
                ("30-jan-2026", (2026, 1, 30)),
                ("31-Dec-2025", (2025, 12, 31)),
            ])
            .prop_map(|(text, (year, month, day))| {
                (text, NaiveDate::from_ymd_opt(year, month, day).unwrap())
            })
        }

        fn issue() -> impl Strategy<Value = Row> {
            let sec_num = prop_oneof![
                4 => 1..=10_000_000_000i64,
                1 => prop::sample::select(vec![0i64, -1, 1, i64::MAX]),
            ];
            (
                date(),
                prop::sample::select(vec!["AADI", "bbca", " TLKM ", " "]),
                prop::sample::select(vec!["EQUITY", "equity", "CORPORATE BOND", "WARRANT"]),
                sec_num,
            )
                .prop_flat_map(|(date, code, kind, sec_num)| {
                    let bucket = prop_oneof![
                        2 => Just(0i64),
                        1 => -5..0i64,
                        8 => 0..=sec_num.max(0),
                        1 => sec_num.max(0).saturating_add(1)..=i64::MAX,
                    ];
                    (
                        Just((date, code, kind, sec_num)),
                        prop::collection::vec(bucket.clone(), 9),
                        prop::collection::vec(bucket, 9),
                    )
                })
                .prop_map(|((date, code, kind, sec_num), local, foreign)| Row {
                    date,
                    code,
                    kind,
                    sec_num,
                    local,
                    foreign,
                })
        }

        fn any_issue() -> impl Strategy<Value = Row> {
            let shares = prop_oneof![
                3 => 0..=10_000_000_000i64,
                1 => any::<i64>(),
            ];
            (
                date(),
                prop::sample::select(vec!["AADI", "", " "]),
                shares.clone(),
                prop::collection::vec(shares.clone(), 9),
                prop::collection::vec(shares, 9),
            )
                .prop_map(|(date, code, sec_num, local, foreign)| Row {
                    date,
                    code,
                    kind: "EQUITY",
                    sec_num,
                    local,
                    foreign,
                })
        }

        fn archive(rows: &[Row]) -> String {
            std::iter::once(EXPECTED_HEADER.join("|"))
                .chain(rows.iter().map(Row::line))
                .collect::<Vec<_>>()
                .join("\n")
        }

        fn holdings_within_the_rules(
            parsed: Result<Vec<KseiHoldingDraft>, IdxError>,
        ) -> Result<(), TestCaseError> {
            for holding in parsed.iter().flatten() {
                let broken = holding.broken_rule();
                prop_assert!(broken.is_none(), "{:?}: {:?}", broken, holding);
            }
            Ok(())
        }

        proptest! {
            #[test]
            fn any_text_is_bucket_holdings_or_an_error(
                body in "(\\PC{0,60}\n){0,4}",
                with_header in any::<bool>(),
            ) {
                let text = match with_header {
                    true => format!("{}\n{body}", EXPECTED_HEADER.join("|")),
                    false => body,
                };
                holdings_within_the_rules(parse_balancepos_text(&text))?;
            }

            #[test]
            fn a_mutated_archive_is_bucket_holdings_or_an_error(
                edits in mutation::edits(TOKENS),
            ) {
                holdings_within_the_rules(parse_balancepos_text(&mutation::apply(FIXTURE, &edits)))?;
            }

            #[test]
            fn any_numbers_give_holdings_within_the_rules_or_an_error(
                rows in prop::collection::vec(any_issue(), 1..4),
            ) {
                holdings_within_the_rules(parse_balancepos_text(&archive(&rows)))?;
            }

            #[test]
            fn each_positive_equity_bucket_is_one_holding_of_its_share_of_the_issue(
                rows in prop::collection::vec(issue(), 1..5),
            ) {
                let expected = rows
                    .iter()
                    .map(Row::holdings)
                    .collect::<Option<Vec<_>>>()
                    .map(|holdings| holdings.concat())
                    .filter(|holdings| !holdings.is_empty());
                let parsed = parse_balancepos_text(&archive(&rows));
                prop_assert_eq!(
                    parsed.as_ref().ok(),
                    expected.as_ref(),
                    "a blank Code or a bucket above Sec. Num fails the import, and so does an archive without holdings: {:?}",
                    parsed.as_ref().err()
                );
                holdings_within_the_rules(parsed)?;
            }
        }
    }
}
