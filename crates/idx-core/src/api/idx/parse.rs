//! Pure parser for IDX's `GetStockSummary` JSON, tested against
//! `tests/fixtures/idx_stocksummary_*.json`.

use chrono::NaiveDate;
use serde::Deserialize;

use crate::error::IdxError;
use crate::flow::types::StockDay;

#[derive(Deserialize)]
struct StockSummaryResponse {
    data: Vec<StockSummaryRawRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StockSummaryRawRow {
    date: String,
    stock_code: String,
    previous: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    value: Option<f64>,
    frequency: Option<f64>,
    foreign_buy: Option<f64>,
    foreign_sell: Option<f64>,
    non_regular_volume: Option<f64>,
    non_regular_value: Option<f64>,
}

fn whole(value: Option<f64>) -> Option<i64> {
    value
        .filter(|value| (0.0..i64::MAX as f64).contains(value))
        .map(|value| value.round() as i64)
}

/// The rows of one session. A day without trading (weekend, holiday) is
/// empty; rows dated other than `date` are dropped, so another session's
/// figures never pass as this one's. Rows for other days only are an error,
/// not an empty session, so they are never cached as one.
pub fn parse_stock_summary(raw: &str, date: NaiveDate) -> Result<Vec<StockDay>, IdxError> {
    let response: StockSummaryResponse = serde_json::from_str(raw)
        .map_err(|e| IdxError::ParseError(format!("idx stock summary: {e}")))?;
    let answered = response.data.len();
    let rows: Vec<StockDay> = response
        .data
        .into_iter()
        .filter(|row| {
            row.date
                .get(..10)
                .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
                == Some(date)
        })
        .map(|row| StockDay {
            code: row.stock_code.trim().to_ascii_uppercase(),
            date,
            previous: whole(row.previous),
            high: whole(row.high),
            low: whole(row.low),
            close: whole(row.close),
            volume: whole(row.volume),
            value: whole(row.value),
            frequency: whole(row.frequency),
            foreign_buy: whole(row.foreign_buy),
            foreign_sell: whole(row.foreign_sell),
            non_regular_volume: whole(row.non_regular_volume),
            non_regular_value: whole(row.non_regular_value),
        })
        .collect();
    if rows.is_empty() && answered > 0 {
        return Err(IdxError::ParseError(format!(
            "idx stock summary: asked for {date}, got {answered} rows for other days"
        )));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: &str = include_str!("../../../tests/fixtures/idx_stocksummary_20261016.json");
    const SATURDAY: &str = include_str!("../../../tests/fixtures/idx_stocksummary_20261017.json");

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn test_parse_stock_summary_reads_foreign_and_non_regular_figures() {
        let rows = parse_stock_summary(DAY, date(2026, 10, 16)).unwrap();
        let bbca = rows.iter().find(|row| row.code == "BBCA").unwrap();
        assert_eq!((bbca.previous, bbca.close), (Some(6075), Some(5175)));
        assert_eq!(bbca.volume, Some(1_241_098_200));
        assert_eq!(bbca.value, Some(6_474_934_315_000));
        assert_eq!(
            (bbca.foreign_buy, bbca.foreign_sell),
            (Some(309_392_800), Some(757_227_900))
        );
        assert_eq!(bbca.non_regular_value, Some(100_183_151_475));
    }

    #[test]
    fn test_parse_stock_summary_reads_negative_or_overflowing_figures_as_missing() {
        let raw = r#"{"data":[{"Date":"2026-10-16T00:00:00","StockCode":"bbca ","Close":-1,"Volume":1e300,"Value":5.6,"High":-0.0}]}"#;
        let rows = parse_stock_summary(raw, date(2026, 10, 16)).unwrap();
        assert_eq!(rows[0].code, "BBCA");
        assert_eq!(rows[0].close, None, "no stock closes below zero");
        assert_eq!(rows[0].volume, None, "1e300 shares is not i64::MAX shares");
        assert_eq!((rows[0].value, rows[0].high), (Some(6), Some(0)));
    }

    #[test]
    fn test_parse_stock_summary_keeps_only_the_requested_session() {
        assert!(
            parse_stock_summary(SATURDAY, date(2026, 10, 17))
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            parse_stock_summary(DAY, date(2026, 10, 15)),
            Err(IdxError::ParseError(_))
        ));
        assert!(matches!(
            parse_stock_summary("<html>Just a moment...</html>", date(2026, 10, 16)),
            Err(IdxError::ParseError(_))
        ));
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;
        use crate::mutation;

        const SESSIONS: &[(&str, (i32, u32, u32))] = &[
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261012.json"),
                (2026, 10, 12),
            ),
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261013.json"),
                (2026, 10, 13),
            ),
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261014.json"),
                (2026, 10, 14),
            ),
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261015.json"),
                (2026, 10, 15),
            ),
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261016.json"),
                (2026, 10, 16),
            ),
            (
                include_str!("../../../tests/fixtures/idx_stocksummary_20261017.json"),
                (2026, 10, 17),
            ),
        ];

        proptest! {
            #[test]
            fn a_mutated_stock_summary_is_that_sessions_rows_within_bounds_or_an_error(
                (fixture, (y, m, d)) in prop::sample::select(SESSIONS),
                edits in mutation::json_edits(),
            ) {
                let date = NaiveDate::from_ymd_opt(y, m, d).unwrap();
                let Ok(rows) = parse_stock_summary(&mutation::apply_json(fixture, &edits), date) else {
                    return Ok(());
                };
                for row in rows {
                    prop_assert_eq!(row.date, date, "another session's row passed as this one's");
                    prop_assert_eq!(&row.code, &row.code.trim().to_ascii_uppercase(), "codes are trimmed and upper case");
                    for (name, figure) in [
                        ("previous", row.previous),
                        ("high", row.high),
                        ("low", row.low),
                        ("close", row.close),
                        ("volume", row.volume),
                        ("value", row.value),
                        ("frequency", row.frequency),
                        ("foreign_buy", row.foreign_buy),
                        ("foreign_sell", row.foreign_sell),
                        ("non_regular_volume", row.non_regular_volume),
                        ("non_regular_value", row.non_regular_value),
                    ] {
                        prop_assert!(
                            figure.is_none_or(|figure| (0..i64::MAX).contains(&figure)),
                            "{} {} {:?} is negative or saturated",
                            row.code,
                            name,
                            figure
                        );
                    }
                }
            }
        }
    }
}
