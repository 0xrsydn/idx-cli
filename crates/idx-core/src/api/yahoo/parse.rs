use chrono::NaiveDate;

use crate::api::types::Ohlc;
#[cfg(any(test, feature = "testing"))]
use crate::api::types::{Fundamentals, Quote};
use crate::error::IdxError;

use super::map::parse_history;
#[cfg(any(test, feature = "testing"))]
use super::map::{parse_fundamentals, parse_quote};
use super::raw_types::ChartResponse;
#[cfg(any(test, feature = "testing"))]
use super::raw_types::QuoteSummaryResponse;

#[cfg(any(test, feature = "testing"))]
pub(crate) fn parse_quote_from_str(symbol: &str, raw: &str) -> Result<Quote, IdxError> {
    let chart: ChartResponse =
        serde_json::from_str(raw).map_err(|e| IdxError::ParseError(e.to_string()))?;
    parse_quote(symbol, &chart)
}

#[cfg(test)]
pub(crate) fn parse_history_from_str(symbol: &str, raw: &str) -> Result<Vec<Ohlc>, IdxError> {
    parse_history_from_str_with_verbose(symbol, raw, false)
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn parse_history_from_str_with_verbose(
    symbol: &str,
    raw: &str,
    verbose: bool,
) -> Result<Vec<Ohlc>, IdxError> {
    let chart: ChartResponse =
        serde_json::from_str(raw).map_err(|e| IdxError::ParseError(e.to_string()))?;
    parse_history_with_verbose(symbol, &chart, verbose)
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn parse_fundamentals_from_str(
    symbol: &str,
    raw: &str,
) -> Result<Fundamentals, IdxError> {
    let quote_summary: QuoteSummaryResponse =
        serde_json::from_str(raw).map_err(|e| IdxError::ParseError(e.to_string()))?;
    parse_fundamentals(symbol, &quote_summary)
}

const DROPPED_DATES_SHOWN: usize = 5;

pub(super) fn parse_history_with_verbose(
    symbol: &str,
    chart: &ChartResponse,
    verbose: bool,
) -> Result<Vec<Ohlc>, IdxError> {
    parse_history_reporting(symbol, chart, verbose, crate::api::today_wib())
}

fn parse_history_reporting(
    symbol: &str,
    chart: &ChartResponse,
    verbose: bool,
    today: NaiveDate,
) -> Result<Vec<Ohlc>, IdxError> {
    let (history, mut dropped) = parse_history(symbol, chart)?;
    let traded_today = history.last().is_some_and(|bar| bar.date >= today);
    if !verbose && !traded_today && dropped.last() == Some(&Some(today)) {
        dropped.pop();
    }
    if let Some(warning) = dropped_rows_warning(symbol, &dropped) {
        crate::runtime::warn(warning);
    }
    Ok(history)
}

fn dropped_rows_warning(symbol: &str, dropped: &[Option<NaiveDate>]) -> Option<String> {
    if dropped.is_empty() {
        return None;
    }
    let dates: Vec<String> = dropped.iter().flatten().map(|d| d.to_string()).collect();
    let mut named = dates
        .iter()
        .take(DROPPED_DATES_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if dates.len() > DROPPED_DATES_SHOWN {
        named.push_str(&format!(" and {} more", dates.len() - DROPPED_DATES_SHOWN));
    }
    let count = dropped.len();
    Some(match named.is_empty() {
        true => format!(
            "dropped {count} OHLC row(s) of {symbol} that Yahoo served without prices; \
             the history skips them"
        ),
        false => format!(
            "dropped {count} OHLC row(s) of {symbol} that Yahoo served without prices \
             ({named}); the history skips those sessions"
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ChartResponse, parse_fundamentals_from_str, parse_history_from_str,
        parse_history_from_str_with_verbose, parse_history_with_verbose, parse_quote,
        parse_quote_from_str,
    };
    use crate::api::types::{Price, PriceDecimals};

    const SAMPLE: &str = r#"{
      "chart": {
        "result": [{
          "meta": {
            "symbol": "BBCA.JK",
            "regularMarketPrice": 9875.0,
            "previousClose": 9758.0,
            "regularMarketVolume": 12300000,
            "marketCap": 1215200000000000,
            "fiftyTwoWeekHigh": 10250.0,
            "fiftyTwoWeekLow": 7800.0,
            "averageDailyVolume3Month": 10000000
          },
          "timestamp": [1709251200,1709337600],
          "indicators": {"quote":[{
            "open":[9800.0,9850.0],
            "high":[9900.0,9900.0],
            "low":[9750.0,9800.0],
            "close":[9875.0,9880.0],
            "volume":[12300000,11000000]
          }]}
        }]
      }
    }"#;

    fn index_chart(first: &str, closes: &[Option<f64>]) -> ChartResponse {
        let start = first
            .parse::<chrono::NaiveDate>()
            .unwrap()
            .and_hms_opt(2, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        let timestamps: Vec<i64> = (0..closes.len() as i64)
            .map(|day| start + day * 86_400)
            .collect();
        let volumes: Vec<Option<u64>> = closes.iter().map(|c| c.map(|_| 1_000)).collect();
        serde_json::from_value(serde_json::json!({
            "chart": {"result": [{
                "meta": {"symbol": "^JKSE", "gmtoffset": 25200},
                "timestamp": timestamps,
                "indicators": {"quote": [{
                    "open": closes, "high": closes, "low": closes, "close": closes,
                    "volume": volumes
                }]}
            }]}
        }))
        .unwrap()
    }

    fn parsed_with_warnings(
        chart: &ChartResponse,
        verbose: bool,
        today: &str,
    ) -> (usize, Vec<String>) {
        let warnings = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = {
            let warnings = warnings.clone();
            crate::runtime::on_warning(move |m| warnings.borrow_mut().push(m.to_string()))
        };
        let history =
            super::parse_history_reporting("^JKSE", chart, verbose, today.parse().unwrap())
                .expect("history parsed");
        drop(sink);
        (history.len(), warnings.take())
    }

    #[test]
    fn a_session_yahoo_served_without_prices_is_named_even_when_not_verbose() {
        let chart = index_chart("2026-12-08", &[Some(7100.0), None, Some(7150.0)]);
        let (bars, warnings) = parsed_with_warnings(&chart, false, "2026-12-11");
        assert_eq!(bars, 2);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("dropped 1 OHLC row(s)")
                && warnings[0].contains("^JKSE")
                && warnings[0].contains("2026-12-09"),
            "{warnings:?}"
        );
    }

    #[test]
    fn the_empty_row_of_a_session_not_yet_traded_is_reported_only_when_verbose() {
        let chart = index_chart("2026-12-08", &[Some(7100.0), Some(7150.0), None]);
        let (bars, quiet) = parsed_with_warnings(&chart, false, "2026-12-10");
        assert_eq!(bars, 2);
        assert!(
            quiet.is_empty(),
            "today's placeholder loses nothing: {quiet:?}"
        );
        let (_, verbose) = parsed_with_warnings(&chart, true, "2026-12-10");
        assert!(
            verbose.len() == 1 && verbose[0].contains("2026-12-10"),
            "{verbose:?}"
        );
        let (_, a_day_later) = parsed_with_warnings(&chart, false, "2026-12-11");
        assert!(
            a_day_later.len() == 1 && a_day_later[0].contains("2026-12-10"),
            "a closed session without prices is lost data: {a_day_later:?}"
        );
    }

    #[test]
    fn a_long_gap_names_its_first_sessions_and_counts_the_rest() {
        let mut closes = vec![Some(7100.0)];
        closes.extend([None; 8]);
        closes.push(Some(7150.0));
        let chart = index_chart("2026-11-30", &closes);
        let (bars, warnings) = parsed_with_warnings(&chart, false, "2026-12-20");
        assert_eq!(bars, 2);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let warning = &warnings[0];
        assert!(warning.contains("dropped 8 OHLC row(s)"), "{warning}");
        assert!(
            warning.contains("2026-12-01") && warning.contains("2026-12-05"),
            "{warning}"
        );
        assert!(!warning.contains("2026-12-06"), "{warning}");
        assert!(warning.contains("and 3 more"), "{warning}");
    }

    #[test]
    fn parses_quote_and_history() {
        let chart: ChartResponse = serde_json::from_str(SAMPLE).expect("valid chart fixture");
        let quote = parse_quote("BBCA.JK", &chart).expect("quote parsed");
        assert_eq!(quote.symbol, "BBCA.JK");
        assert_eq!(quote.price, Price::whole(9875));
        let history = parse_history_with_verbose("BBCA.JK", &chart, false).expect("history parsed");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].close, Price::whole(9875));
    }

    #[test]
    fn a_singapore_quote_keeps_its_cents_and_names_its_currency() {
        let raw = include_str!("../../../tests/fixtures/chart_d05_si_5d.json");
        let cents = PriceDecimals::at_most(2);
        let quote = parse_quote_from_str("D05.SI", raw).expect("quote parsed");
        assert_eq!(quote.price, Price::quoted(67.01, cents).unwrap());
        assert_eq!(quote.prev_close, Price::quoted(66.65, cents));
        assert_eq!(quote.change, Price::difference(0.36, cents));
        assert_eq!(quote.week52_low, Price::quoted(53.5, cents));
        assert_eq!(quote.currency.as_deref(), Some("SGD"));

        let closes: Vec<String> = parse_history_from_str("D05.SI", raw)
            .expect("history parsed")
            .iter()
            .map(|bar| serde_json::to_value(bar.close).unwrap().to_string())
            .collect();
        assert_eq!(
            closes,
            ["66.2", "66.6", "66.55", "66.65", "67.01"],
            "Yahoo's single-precision candles round to the priceHint, not to whole dollars"
        );
    }

    #[test]
    fn an_index_keeps_two_decimals_though_yahoo_quotes_it_in_idr() {
        let level = PriceDecimals::INDEX_LEVEL;
        let raw = include_str!("../../../tests/fixtures/chart_jkse_1d.json");
        let quote = parse_quote_from_str("^JKSE", raw).expect("quote parsed");
        assert_eq!(quote.symbol, "^JKSE");
        assert_eq!(quote.price, Price::quoted(5387.24, level).unwrap());
        assert_eq!(quote.prev_close, Price::quoted(5413.11, level));
        assert_eq!(quote.change, Price::difference(-25.87, level));
        assert_eq!(quote.week52_high, Price::quoted(9174.47, level));
        assert_eq!(quote.week52_low, Price::quoted(4824.36, level));
        assert_eq!(
            quote.change_pct,
            Some(-0.478),
            "Yahoo's own percentage, not one worked back through the derived close"
        );
        let json = serde_json::to_value(&quote).unwrap();
        assert_eq!(json["price"], serde_json::json!(5387.24));
        assert!(json.get("currency").is_none(), "{json}");

        let raw = include_str!("../../../tests/fixtures/chart_jkse_5d.json");
        let closes: Vec<String> = parse_history_from_str("^JKSE", raw)
            .expect("history parsed")
            .iter()
            .map(|bar| serde_json::to_value(bar.close).unwrap().to_string())
            .collect();
        assert_eq!(
            closes,
            ["5394.3", "5476.18", "5434.58", "5413.14", "5390.81"],
            "index candles keep the level's cents and drop single-precision noise"
        );
    }

    #[test]
    fn an_index_quote_without_a_volume_reports_none_instead_of_zero() {
        let raw = include_str!("../../../tests/fixtures/chart_jkse_1d.json");
        assert!(raw.contains(r#""regularMarketVolume":0"#));
        let quote = parse_quote_from_str("^JKSE", raw).expect("quote parsed");
        assert_eq!(
            quote.volume, None,
            "Yahoo sends 0 for ^JKSE while billions of shares trade"
        );
        let json = serde_json::to_value(&quote).unwrap();
        assert!(json["volume"].is_null(), "{json}");

        let with_volume = raw.replace(
            r#""regularMarketVolume":0"#,
            r#""regularMarketVolume":2981000000"#,
        );
        let quote = parse_quote_from_str("^JKSE", &with_volume).expect("quote parsed");
        assert_eq!(quote.volume, Some(2_981_000_000));

        let stock = include_str!("../../../tests/fixtures/chart_bbca_1d.json");
        assert!(stock.contains(r#""regularMarketVolume": 12300000"#));
        let untraded = stock.replace(
            r#""regularMarketVolume": 12300000"#,
            r#""regularMarketVolume": 0"#,
        );
        let quote = parse_quote_from_str("BBCA.JK", &untraded).expect("quote parsed");
        assert_eq!(quote.volume, Some(0), "a stock that has not traded reads 0");
    }

    #[test]
    fn a_stock_quote_stays_whole_and_takes_yahoos_percentage() {
        let raw = include_str!("../../../tests/fixtures/chart_bbca_1wk_live.json");
        let quote = parse_quote_from_str("BBCA.JK", raw).expect("quote parsed");
        assert_eq!(quote.price, Price::whole(5950));
        assert_eq!(quote.change_pct, Some(-3.644));
        let json = serde_json::to_value(&quote).unwrap();
        assert!(json["price"].is_i64(), "{json}");
        assert!(json["prev_close"].is_i64(), "{json}");
        assert!(json["change"].is_i64(), "{json}");
    }

    #[test]
    fn an_idx_quote_carries_no_currency_field() {
        let raw = std::fs::read_to_string("tests/fixtures/chart_bbca_1mo_live.json")
            .expect("fixture exists");
        let quote = parse_quote_from_str("BBCA.JK", &raw).expect("quote parsed");
        let json = serde_json::to_value(&quote).unwrap();
        assert!(json["price"].is_i64(), "{json}");
        assert!(json.get("currency").is_none(), "{json}");
    }

    #[test]
    fn history_dates_use_exchange_offset_not_utc() {
        let raw = r#"{"chart":{"error":null,"result":[{
            "meta":{"gmtoffset":25200},
            "timestamp":[1790528400],
            "indicators":{"quote":[{"open":[6000],"high":[6150],"low":[5975],"close":[6100],"volume":[1000]}]}
        }]}}"#;
        let history = parse_history_from_str("BBCA.JK", raw).expect("history parsed");
        assert_eq!(
            history[0].date.to_string(),
            "2026-09-28",
            "a weekly bar stamped Sunday 17:00Z is Monday 00:00 WIB"
        );

        let without_offset = raw.replace(r#""gmtoffset":25200"#, r#""symbol":"BBCA.JK""#);
        let history = parse_history_from_str("BBCA.JK", &without_offset).expect("history parsed");
        assert_eq!(history[0].date.to_string(), "2026-09-28");
    }

    #[test]
    fn parses_realistic_fixture_json() {
        let quote_raw =
            std::fs::read_to_string("tests/fixtures/chart_bbca_1d.json").expect("fixture exists");
        let history_raw =
            std::fs::read_to_string("tests/fixtures/chart_bbca_3mo.json").expect("fixture exists");
        let fundamentals_raw = std::fs::read_to_string("tests/fixtures/quotesummary_bbca.json")
            .expect("fixture exists");

        let quote = parse_quote_from_str("BBCA.JK", &quote_raw).expect("fixture quote parsed");
        assert_eq!(quote.symbol, "BBCA.JK");
        assert_eq!(quote.market_cap, Some(1_215_200_000_000_000));
        assert_eq!(quote.avg_volume, Some(10_000_000));

        let history =
            parse_history_from_str("BBCA.JK", &history_raw).expect("fixture history parsed");
        assert!(!history.is_empty());

        let verbose_history = parse_history_from_str_with_verbose("BBCA.JK", &history_raw, true)
            .expect("fixture history parsed in verbose mode");
        assert_eq!(verbose_history.len(), history.len());
        assert_eq!(verbose_history[0].close, history[0].close);

        let fundamentals = parse_fundamentals_from_str("BBCA.JK", &fundamentals_raw)
            .expect("fixture fundamentals parsed");
        assert_eq!(fundamentals.trailing_pe, Some(25.4));
        assert_eq!(fundamentals.forward_pe, Some(23.1));
        assert_eq!(fundamentals.price_to_book, Some(4.6));
        assert_eq!(fundamentals.earnings_growth, Some(0.121));
        assert_eq!(fundamentals.enterprise_value, Some(1_245_000_000_000_000));
        assert_eq!(fundamentals.ebitda, Some(58_500_000_000_000));
        assert_eq!(fundamentals.market_cap, Some(1_215_200_000_000_000));
    }

    #[test]
    fn maps_not_found_chart_error_to_symbol_not_found() {
        let raw = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}"#;
        let err = parse_quote_from_str("INVALID.JK", raw).expect_err("expected symbol error");
        assert!(matches!(err, crate::error::IdxError::SymbolNotFound(_)));
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;
        use crate::mutation;

        const CHARTS: &[&str] = &[
            include_str!("../../../tests/fixtures/chart_bbca_1d.json"),
            include_str!("../../../tests/fixtures/chart_bbca_3mo.json"),
            include_str!("../../../tests/fixtures/chart_bbca_with_gap.json"),
        ];
        const QUOTE_SUMMARY: &str = include_str!("../../../tests/fixtures/quotesummary_bbca.json");

        proptest! {
            #[test]
            fn a_mutated_chart_is_a_quote_and_candles_within_bounds_or_an_error(
                fixture in prop::sample::select(CHARTS),
                edits in mutation::json_edits(),
            ) {
                let raw = mutation::apply_json(fixture, &edits);
                if let Ok(quote) = parse_quote_from_str("BBCA.JK", &raw) {
                    let broken = quote.broken_rule();
                    prop_assert!(broken.is_none(), "{:?}: {:?}", broken, quote);
                }
                for candle in parse_history_from_str("BBCA.JK", &raw).iter().flatten() {
                    let broken = candle.broken_rule();
                    prop_assert!(broken.is_none(), "{:?}: {:?}", broken, candle);
                }
            }

            #[test]
            fn a_mutated_quote_summary_is_finite_fundamentals_or_an_error(edits in mutation::json_edits()) {
                let raw = mutation::apply_json(QUOTE_SUMMARY, &edits);
                if let Ok(fundamentals) = parse_fundamentals_from_str("BBCA.JK", &raw) {
                    let broken = fundamentals.broken_rule();
                    prop_assert!(broken.is_none(), "{:?}: {:?}", broken, fundamentals);
                }
            }
        }
    }
}
