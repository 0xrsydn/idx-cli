//! Technical analysis report built from daily history.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::signals::{self, Signal, TechnicalSignal};
use super::technical;
use crate::api::types::{Ohlc, Price};
use crate::error::IdxError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicalReport {
    pub symbol: String,
    pub as_of: NaiveDate,
    #[serde(default)]
    pub behind_session: bool,
    pub current_price: Price,
    pub sma20: Option<f64>,
    pub sma50: Option<f64>,
    pub sma200: Option<f64>,
    pub rsi14: Option<f64>,
    pub macd: MacdSnapshot,
    pub volume: VolumeSnapshot,
    pub signals: TechnicalSignal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacdSnapshot {
    pub line: Option<f64>,
    pub signal: Option<f64>,
    pub histogram: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSnapshot {
    pub current: u64,
    pub average20: Option<f64>,
    pub ratio20: Option<f64>,
}

pub fn build_technical_report(symbol: &str, history: &[Ohlc]) -> Result<TechnicalReport, IdxError> {
    let history = traded_sessions(completed_sessions(history));
    let latest = *history
        .last()
        .ok_or_else(|| IdxError::ParseError(format!("no history available for {symbol}")))?;
    let closes: Vec<f64> = history.iter().map(|item| item.close.to_f64()).collect();
    let volumes: Vec<f64> = history.iter().map(|item| item.volume as f64).collect();

    let sma20 = last_value(&technical::sma(&closes, 20));
    let sma50 = last_value(&technical::sma(&closes, 50));
    let sma200 = last_value(&technical::sma(&closes, 200));
    let rsi14 = last_value(&technical::rsi(&closes, 14));
    let macd = technical::macd(&closes, 12, 26, 9);
    let macd_line = last_value(&macd.macd_line);
    let signal_line = last_value(&macd.signal_line);
    let histogram = last_value(&macd.histogram);
    let previous_histogram = previous_value(&macd.histogram);
    let average_volume20 = average_last(&volumes, 20);
    let volume_ratio20 = technical::volume_ratio(&volumes, 20);

    let rsi_signal = rsi14.map_or(Signal::Neutral, signals::interpret_rsi);
    let macd_signal = histogram
        .map(|value| signals::interpret_macd(value, previous_histogram))
        .unwrap_or(Signal::Neutral);
    let trend_signal = signals::interpret_trend(latest.close.to_f64(), sma50, sma200);
    let overall = signals::overall_signal(rsi_signal, macd_signal, trend_signal);

    Ok(TechnicalReport {
        symbol: symbol.to_string(),
        as_of: latest.date,
        behind_session: false,
        current_price: latest.close,
        sma20,
        sma50,
        sma200,
        rsi14,
        macd: MacdSnapshot {
            line: macd_line,
            signal: signal_line,
            histogram,
        },
        volume: VolumeSnapshot {
            current: latest.volume,
            average20: average_volume20,
            ratio20: volume_ratio20,
        },
        signals: TechnicalSignal {
            rsi: rsi_signal,
            macd: macd_signal,
            trend: trend_signal,
            overall,
        },
    })
}

fn completed_sessions(history: &[Ohlc]) -> &[Ohlc] {
    let completed = history
        .iter()
        .rposition(|bar| !bar.partial)
        .map_or(history.len(), |last| last + 1);
    &history[..completed]
}

fn traded_sessions(history: &[Ohlc]) -> Vec<&Ohlc> {
    let series_reports_volume = history.iter().any(|bar| bar.volume > 0);
    history
        .first()
        .into_iter()
        .chain(history.windows(2).filter_map(|pair| {
            let [previous, bar] = pair else {
                return None;
            };
            let filler = series_reports_volume && is_no_trade_filler(bar, previous.close);
            (!filler).then_some(bar)
        }))
        .collect()
}

fn is_no_trade_filler(bar: &Ohlc, previous_close: Price) -> bool {
    bar.volume == 0
        && bar.close == previous_close
        && [bar.open, bar.high, bar.low]
            .iter()
            .all(|price| *price == bar.close)
}

fn last_value(values: &[Option<f64>]) -> Option<f64> {
    values.iter().rev().find_map(|value| *value)
}

fn previous_value(values: &[Option<f64>]) -> Option<f64> {
    let mut seen_latest = false;
    for value in values.iter().rev() {
        if value.is_some() {
            if seen_latest {
                return *value;
            }
            seen_latest = true;
        }
    }
    None
}

fn average_last(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period {
        return None;
    }

    let start = values.len() - period;
    Some(values[start..].iter().sum::<f64>() / period as f64)
}

#[cfg(test)]
mod tests {
    use crate::api::types::Price;
    use chrono::{Days, NaiveDate};

    use super::build_technical_report;
    use crate::analysis::signals::Signal;
    use crate::api::types::Ohlc;

    #[test]
    fn technical_report_uses_latest_values() {
        let start = NaiveDate::from_ymd_opt(2025, 1, 1).expect("valid date");
        let history: Vec<Ohlc> = (0..60)
            .map(|idx| Ohlc {
                date: start
                    .checked_add_days(Days::new(idx as u64))
                    .expect("valid offset"),
                open: Price::whole(100 + idx as i64),
                high: Price::whole(101 + idx as i64),
                low: Price::whole(99 + idx as i64),
                close: Price::whole(100 + idx as i64),
                volume: 1_000 + idx as u64 * 10,
                partial: false,
            })
            .collect();

        let report = build_technical_report("BBCA.JK", &history).expect("report should build");

        assert_eq!(report.symbol, "BBCA.JK");
        assert_eq!(report.current_price, Price::whole(159));
        assert!(report.sma20.is_some());
        assert!(report.sma50.is_some());
        assert_eq!(report.sma200, None);
        assert!(report.rsi14.is_some());
        assert!(report.volume.ratio20.is_some());
        assert_eq!(report.signals.trend, Signal::Neutral);
    }

    fn date(raw: &str) -> NaiveDate {
        raw.parse().expect("valid date")
    }

    fn truk_history() -> Vec<Ohlc> {
        crate::api::yahoo::parse_history_from_str(
            "TRUK.JK",
            include_str!("../../tests/fixtures/chart_truk_suspended_3mo.json"),
        )
        .expect("TRUK chart fixture should parse")
    }

    #[test]
    fn test_build_technical_report_ends_at_the_last_trade_before_yahoo_filler_bars() {
        let history = truk_history();
        assert_eq!(
            history.last().map(|bar| (bar.date, bar.volume)),
            Some((date("2026-12-03"), 0)),
            "the fixture pads TRUK's suspension with zero-volume bars up to 2026-12-03"
        );

        let report = build_technical_report("TRUK.JK", &history).expect("report should build");

        assert_eq!(report.as_of, date("2026-10-21"));
        assert_eq!(report.current_price, Price::whole(6025));
        assert_eq!(report.volume.current, 621_800);
    }

    #[test]
    fn test_traded_sessions_drops_interior_and_trailing_filler_but_keeps_locked_limit_moves() {
        let history = truk_history();
        let sessions: Vec<NaiveDate> = super::traded_sessions(&history)
            .iter()
            .map(|bar| bar.date)
            .collect();

        assert!(
            !sessions.contains(&date("2026-09-28")) && !sessions.contains(&date("2026-10-15")),
            "flat zero-volume bars at the previous close inside a halt are not sessions"
        );
        assert!(
            sessions.contains(&date("2026-09-16")) && sessions.contains(&date("2026-09-25")),
            "a limit-up day with open=high=low=close still traded volume and is a session"
        );
        assert_eq!(sessions.last(), Some(&date("2026-10-21")));
        assert_eq!(
            sessions.len(),
            13,
            "the first bar, 8 sessions in September, 4 in October"
        );
    }

    #[test]
    fn test_build_technical_report_leaves_out_a_trailing_partial_bar() {
        let mut history = truk_history();
        history.retain(|bar| bar.date <= date("2026-10-21"));
        let completed = build_technical_report("TRUK.JK", &history).expect("report should build");
        history.push(Ohlc {
            date: date("2026-10-22"),
            open: Price::whole(6025),
            high: Price::whole(7225),
            low: Price::whole(6025),
            close: Price::whole(7225),
            volume: 1_000,
            partial: true,
        });

        let report = build_technical_report("TRUK.JK", &history).expect("report should build");

        assert_eq!(report.as_of, completed.as_of);
        assert_eq!(report.current_price, completed.current_price);
        assert_eq!(report.volume.current, completed.volume.current);
        assert_eq!(report.rsi14, completed.rsi14);
        assert_eq!(report.macd.histogram, completed.macd.histogram);
    }

    #[test]
    fn test_build_technical_report_keeps_price_only_candles_with_unchanged_closes() {
        let start = date("2026-01-05");
        let closes = [8000, 8000, 8075, 8075, 8075, 8025, 8025];
        let history: Vec<Ohlc> = closes
            .iter()
            .enumerate()
            .map(|(offset, close)| Ohlc {
                date: start
                    .checked_add_days(Days::new(offset as u64))
                    .expect("valid offset"),
                open: Price::whole(*close),
                high: Price::whole(*close),
                low: Price::whole(*close),
                close: Price::whole(*close),
                volume: 0,
                partial: false,
            })
            .collect();

        assert_eq!(
            super::traded_sessions(&history).len(),
            history.len(),
            "a price-only series (MSN) reports no volume, so an unchanged close is still a session"
        );
        let report = build_technical_report("BBCA.JK", &history).expect("report should build");
        assert_eq!(report.as_of, date("2026-01-11"));
        assert_eq!(report.current_price, Price::whole(8025));
    }
}
