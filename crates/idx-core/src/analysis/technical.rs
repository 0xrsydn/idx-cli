use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct MacdResult {
    pub macd_line: Vec<Option<f64>>,
    pub signal_line: Vec<Option<f64>>,
    pub histogram: Vec<Option<f64>>,
}

pub fn sma(data: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut result = vec![None; data.len()];
    if period == 0 || period > data.len() {
        return result;
    }

    let mut window_sum: f64 = data[..period].iter().sum();
    result[period - 1] = Some(window_sum / period as f64);

    for idx in period..data.len() {
        window_sum += data[idx] - data[idx - period];
        result[idx] = Some(window_sum / period as f64);
    }

    result
}

pub fn ema(data: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut result = vec![None; data.len()];
    if period == 0 || period > data.len() {
        return result;
    }

    let multiplier = 2.0 / (period as f64 + 1.0);
    let seed = data[..period].iter().sum::<f64>() / period as f64;
    result[period - 1] = Some(seed);

    let mut prev = seed;
    for idx in period..data.len() {
        let current = ((data[idx] - prev) * multiplier) + prev;
        result[idx] = Some(current);
        prev = current;
    }

    result
}

pub fn rsi(closes: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut result = vec![None; closes.len()];
    if period == 0 || closes.len() <= period {
        return result;
    }

    let mut gains = 0.0;
    let mut losses = 0.0;

    for idx in 1..=period {
        let change = closes[idx] - closes[idx - 1];
        if change >= 0.0 {
            gains += change;
        } else {
            losses += -change;
        }
    }

    let mut avg_gain = gains / period as f64;
    let mut avg_loss = losses / period as f64;

    result[period] = Some(rsi_from_averages(avg_gain, avg_loss));

    for idx in (period + 1)..closes.len() {
        let change = closes[idx] - closes[idx - 1];
        let gain = if change > 0.0 { change } else { 0.0 };
        let loss = if change < 0.0 { -change } else { 0.0 };

        avg_gain = ((avg_gain * (period as f64 - 1.0)) + gain) / period as f64;
        avg_loss = ((avg_loss * (period as f64 - 1.0)) + loss) / period as f64;

        result[idx] = Some(rsi_from_averages(avg_gain, avg_loss));
    }

    result
}

fn rsi_from_averages(avg_gain: f64, avg_loss: f64) -> f64 {
    if avg_loss == 0.0 {
        return 100.0;
    }

    let rs = avg_gain / avg_loss;
    100.0 - (100.0 / (1.0 + rs))
}

pub fn macd(closes: &[f64], fast: usize, slow: usize, signal: usize) -> MacdResult {
    let len = closes.len();
    let mut macd_line = vec![None; len];
    let mut signal_line = vec![None; len];
    let mut histogram = vec![None; len];

    if len == 0 || fast == 0 || slow == 0 || signal == 0 {
        return MacdResult {
            macd_line,
            signal_line,
            histogram,
        };
    }

    let fast_ema = ema(closes, fast);
    let slow_ema = ema(closes, slow);

    for idx in 0..len {
        if let (Some(f), Some(s)) = (fast_ema[idx], slow_ema[idx]) {
            macd_line[idx] = Some(f - s);
        }
    }

    let mut signal_seed = Vec::new();
    let signal_multiplier = 2.0 / (signal as f64 + 1.0);
    let mut prev_signal = None;

    for idx in 0..len {
        if let Some(value) = macd_line[idx] {
            if prev_signal.is_none() {
                signal_seed.push(value);
                if signal_seed.len() == signal {
                    let seed = signal_seed.iter().sum::<f64>() / signal as f64;
                    signal_line[idx] = Some(seed);
                    prev_signal = Some(seed);
                    histogram[idx] = Some(value - seed);
                }
            } else if let Some(prev) = prev_signal {
                let current = ((value - prev) * signal_multiplier) + prev;
                signal_line[idx] = Some(current);
                prev_signal = Some(current);
                histogram[idx] = Some(value - current);
            }
        }
    }

    MacdResult {
        macd_line,
        signal_line,
        histogram,
    }
}

pub fn volume_ratio(volumes: &[f64], period: usize) -> Option<f64> {
    if period == 0 || volumes.len() < period {
        return None;
    }

    let start = volumes.len() - period;
    let avg = volumes[start..].iter().sum::<f64>() / period as f64;
    if avg == 0.0 {
        return None;
    }

    volumes.last().map(|last| *last / avg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(left: f64, right: f64, eps: f64) {
        assert!((left - right).abs() <= eps, "left={left}, right={right}");
    }

    #[test]
    fn sma_returns_expected_values() {
        let data = [1.0, 2.0, 3.0, 4.0, 5.0];
        let values = sma(&data, 3);
        assert_eq!(values, vec![None, None, Some(2.0), Some(3.0), Some(4.0)]);
    }

    #[test]
    fn rsi_returns_seeded_none_and_known_value() {
        let wilder_example_closes = [
            44.34, 44.09, 44.15, 43.61, 44.33, 44.83, 45.10, 45.42, 45.84, 46.08, 45.89, 46.03,
            45.61, 46.28, 46.28,
        ];
        let period = 14;
        let values = rsi(&wilder_example_closes, period);

        assert_eq!(values.len(), wilder_example_closes.len());
        assert!(values.iter().take(period).all(Option::is_none));

        let rsi_14 = values[period].expect("expected first RSI value");
        approx_eq(rsi_14, 70.46, 0.05);
    }

    #[test]
    fn macd_shapes_are_correct() {
        let closes: Vec<f64> = (1..=60).map(|n| n as f64).collect();
        let result = macd(&closes, 12, 26, 9);

        assert_eq!(result.macd_line.len(), closes.len());

        let macd_nones = result.macd_line.iter().filter(|v| v.is_none()).count();
        let signal_nones = result.signal_line.iter().filter(|v| v.is_none()).count();
        assert!(signal_nones > macd_nones);
    }

    #[test]
    fn volume_ratio_checks() {
        let volumes = [100.0, 120.0, 130.0, 150.0];
        let ratio = volume_ratio(&volumes, 3).expect("ratio should exist");
        approx_eq(ratio, 150.0 / ((120.0 + 130.0 + 150.0) / 3.0), 1e-10);

        assert_eq!(volume_ratio(&volumes, 5), None);
    }

    mod properties {
        use chrono::{Days, NaiveDate};
        use proptest::prelude::*;

        use crate::analysis::report::{TechnicalReport, build_technical_report};
        use crate::api::types::{Ohlc, Price};

        fn bar() -> impl Strategy<Value = (i64, i64, i64, i64, u64)> {
            (
                1..100_000i64,
                0..2_000i64,
                any::<prop::sample::Index>(),
                any::<prop::sample::Index>(),
                0..2_000_000_000u64,
            )
                .prop_map(|(low, span, open_at, close_at, volume)| {
                    let within_span =
                        |at: prop::sample::Index| low + at.index(span as usize + 1) as i64;
                    (
                        within_span(open_at),
                        low + span,
                        low,
                        within_span(close_at),
                        volume,
                    )
                })
        }

        fn history() -> impl Strategy<Value = Vec<Ohlc>> {
            prop::collection::vec(
                prop_oneof![
                    4 => bar(),
                    1 => (1..100_000i64).prop_map(|price| (price, price, price, price, 0u64)),
                ],
                1..120,
            )
            .prop_map(|bars| {
                let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
                bars.into_iter()
                    .enumerate()
                    .map(|(i, (open, high, low, close, volume))| Ohlc {
                        date: start.checked_add_days(Days::new(i as u64)).unwrap(),
                        open: Price::whole(open),
                        high: Price::whole(high),
                        low: Price::whole(low),
                        close: Price::whole(close),
                        volume,
                        partial: false,
                    })
                    .collect()
            })
        }

        fn within(value: Option<f64>, low: f64, high: f64) -> bool {
            value.is_none_or(|value| {
                value.is_finite() && value >= low - 1e-6 && value <= high + 1e-6
            })
        }

        fn as_json(report: &TechnicalReport) -> serde_json::Value {
            serde_json::to_value(report).unwrap()
        }

        proptest! {
            #[test]
            fn indicators_stay_within_their_ranges(history in history()) {
                let report = build_technical_report("BBCA.JK", &history).unwrap();
                let closes: Vec<f64> = history.iter().map(|bar| bar.close.to_f64()).collect();
                let low = closes.iter().copied().fold(f64::INFINITY, f64::min);
                let high = closes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                prop_assert!(within(report.rsi14, 0.0, 100.0), "rsi14 {:?}", report.rsi14);
                for (name, value) in [("sma20", report.sma20), ("sma50", report.sma50), ("sma200", report.sma200)] {
                    prop_assert!(within(value, low, high), "{} {:?} outside closes [{}, {}]", name, value, low, high);
                }
                prop_assert!(
                    within(report.volume.ratio20, 0.0, 20.0),
                    "the latest volume is at most the 20 summed: {:?}",
                    report.volume.ratio20
                );
                if let (Some(line), Some(signal), Some(histogram)) =
                    (report.macd.line, report.macd.signal, report.macd.histogram)
                {
                    prop_assert!(
                        (histogram - (line - signal)).abs() <= 1e-9 * line.abs().max(signal.abs()).max(1.0),
                        "histogram {} is not line {} less signal {}",
                        histogram,
                        line,
                        signal
                    );
                    prop_assert!(line.abs() <= high - low + 1e-6, "macd line {} wider than the close range", line);
                }
            }

            #[test]
            fn moving_averages_stay_within_the_closes(
                closes in prop::collection::vec(1.0..100_000.0f64, 1..80),
                period in 1usize..40,
            ) {
                let low = closes.iter().copied().fold(f64::INFINITY, f64::min);
                let high = closes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                for (name, values) in [("sma", super::sma(&closes, period)), ("ema", super::ema(&closes, period))] {
                    prop_assert_eq!(values.len(), closes.len());
                    for value in values {
                        prop_assert!(within(value, low, high), "{}({}) {:?} outside [{}, {}]", name, period, value, low, high);
                    }
                }
                for value in super::rsi(&closes, period) {
                    prop_assert!(within(value, 0.0, 100.0), "rsi({}) {:?}", period, value);
                }
            }

            #[test]
            fn an_unclosed_bar_changes_nothing_while_completed_bars_exist(
                history in history(),
                (open, high, low, close, volume) in bar(),
            ) {
                let completed = build_technical_report("BBCA.JK", &history).unwrap();
                let mut with_partial = history.clone();
                let next = history.last().unwrap().date.checked_add_days(Days::new(1)).unwrap();
                with_partial.push(Ohlc {
                    date: next,
                    open: Price::whole(open),
                    high: Price::whole(high),
                    low: Price::whole(low),
                    close: Price::whole(close),
                    volume,
                    partial: true,
                });
                let report = build_technical_report("BBCA.JK", &with_partial).unwrap();
                prop_assert_eq!(report.as_of, completed.as_of);
                prop_assert_eq!(as_json(&report), as_json(&completed), "the unclosed bar leaked into the report");
            }
        }
    }
}
