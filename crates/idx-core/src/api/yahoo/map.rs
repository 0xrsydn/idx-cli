use chrono::NaiveDate;

use crate::api::price::is_idr;
use crate::api::types::{Fundamentals, Interval, Ohlc, Price, PriceDecimals, Quote};
use crate::error::IdxError;

use super::raw_types::{ChartError, ChartMeta, ChartResponse, QuoteSummaryResponse};

fn stated_currency(meta: Option<&ChartMeta>) -> Option<String> {
    let code = meta?.currency.as_deref()?.trim();
    (!code.is_empty()).then(|| code.to_ascii_uppercase())
}

fn chart_decimals(symbol: &str, meta: Option<&ChartMeta>) -> PriceDecimals {
    let price_hint = meta.and_then(|meta| meta.price_hint);
    if crate::api::is_index_symbol(symbol) {
        return price_hint.map_or(PriceDecimals::INDEX_LEVEL, PriceDecimals::at_most);
    }
    let quoted_in_idr = match stated_currency(meta) {
        Some(code) => is_idr(&code),
        None => symbol.ends_with(".JK"),
    };
    if quoted_in_idr {
        return PriceDecimals::WHOLE;
    }
    price_hint.map_or(PriceDecimals::FINEST, PriceDecimals::at_most)
}

fn stated_change_pct(meta: &ChartMeta) -> Option<f64> {
    const PCT_DECIMALS: i32 = 4;
    let scale = 10_f64.powi(PCT_DECIMALS);
    meta.regular_market_change_percent
        .filter(|pct| pct.is_finite() && *pct > -100.0)
        .map(|pct| (pct * scale).round() / scale)
}

/// The close the day's change is measured from. Yahoo's
/// `chartPreviousClose` can be a session behind for an index (`^JKSE` on
/// 2026-11-13 carried the close of two sessions before, beside a correct
/// `regularMarketChangePercent`), so when the two disagree the close is
/// worked back from Yahoo's own percentage.
fn previous_close(price: f64, stated: Option<f64>, change_pct: Option<f64>) -> Option<f64> {
    const TOLERANCE_PCT: f64 = 0.05;
    let Some(pct) = change_pct.filter(|pct| pct.is_finite() && *pct > -100.0) else {
        return stated;
    };
    let agrees = stated
        .filter(|close| *close != 0.0)
        .is_some_and(|close| ((price - close) / close * 100.0 - pct).abs() <= TOLERANCE_PCT);
    if agrees {
        stated
    } else {
        Some(price / (1.0 + pct / 100.0))
    }
}

fn reported_volume(symbol: &str, volume: Option<u64>) -> Option<u64> {
    volume.filter(|volume| *volume > 0 || !crate::api::is_index_symbol(symbol))
}

pub(super) fn parse_quote(symbol: &str, chart: &ChartResponse) -> Result<Quote, IdxError> {
    if let Some(err) = chart.chart.error.as_ref() {
        return Err(map_yahoo_error(symbol, "chart", err));
    }

    let result = chart
        .chart
        .result
        .as_ref()
        .and_then(|r| r.first())
        .ok_or(IdxError::ProviderUnavailable(None))?;
    let meta = result
        .meta
        .as_ref()
        .ok_or(IdxError::ProviderUnavailable(None))?;
    let raw_price = meta
        .regular_market_price
        .ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
    let stated_pct = stated_change_pct(meta);
    let raw_prev_close = previous_close(
        raw_price,
        meta.previous_close.or(meta.chart_previous_close),
        stated_pct,
    );

    let decimals = chart_decimals(symbol, Some(meta));
    let price = Price::quoted(raw_price, decimals).ok_or_else(|| {
        IdxError::ParseError(format!(
            "Yahoo sent an implausible price for {symbol}: {raw_price}"
        ))
    })?;
    let prev_close = raw_prev_close.and_then(|close| Price::quoted(close, decimals));
    let change = prev_close.map(|p| price - p);
    let change_pct = stated_pct.or_else(|| {
        raw_prev_close
            .filter(|p| *p != 0.0)
            .map(|p| ((raw_price - p) / p) * 100.0)
    });

    let (week52_position, range_signal) = match (meta.fifty_two_week_low, meta.fifty_two_week_high)
    {
        (Some(low), Some(high)) if high > low => {
            let pos = (raw_price - low) / (high - low);
            let signal = if pos > 0.66 {
                "upper"
            } else if pos < 0.33 {
                "lower"
            } else {
                "middle"
            };
            (Some(pos), Some(signal.to_string()))
        }
        _ => (None, None),
    };

    Ok(Quote {
        symbol: meta.symbol.clone().unwrap_or_else(|| symbol.to_string()),
        price,
        change,
        change_pct,
        volume: reported_volume(symbol, meta.regular_market_volume),
        market_cap: meta.market_cap,
        week52_high: meta
            .fifty_two_week_high
            .and_then(|high| Price::quoted(high, decimals)),
        week52_low: meta
            .fifty_two_week_low
            .and_then(|low| Price::quoted(low, decimals)),
        week52_position,
        range_signal,
        prev_close,
        avg_volume: reported_volume(symbol, meta.average_daily_volume_3month),
        as_of: meta
            .regular_market_time
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|t| t.with_timezone(&crate::api::idx_offset())),
        behind_session: false,
        bid: None,
        offer: None,
        market_status: None,
        halt: None,
        session_note: None,
        dividend_yield_pct: None,
        currency: stated_currency(Some(meta)).filter(|code| !is_idr(code)),
        market_cap_currency: None,
    })
}

pub(super) fn parse_history(
    symbol: &str,
    chart: &ChartResponse,
) -> Result<(Vec<Ohlc>, Vec<Option<NaiveDate>>), IdxError> {
    if let Some(err) = chart.chart.error.as_ref() {
        return Err(map_yahoo_error(symbol, "chart", err));
    }

    let result = chart
        .chart
        .result
        .as_ref()
        .and_then(|r| r.first())
        .ok_or(IdxError::ProviderUnavailable(None))?;
    let timestamps = result
        .timestamp
        .as_ref()
        .ok_or(IdxError::ProviderUnavailable(None))?;
    let quote = result
        .indicators
        .as_ref()
        .and_then(|i| i.quote.as_ref())
        .and_then(|q| q.first())
        .ok_or(IdxError::ProviderUnavailable(None))?;
    let exchange_tz = result
        .meta
        .as_ref()
        .and_then(|m| m.gmtoffset)
        .and_then(chrono::FixedOffset::east_opt)
        .unwrap_or_else(crate::api::idx_offset);
    let decimals = chart_decimals(symbol, result.meta.as_ref());
    let price_at = |prices: &Option<Vec<Option<f64>>>, i: usize| {
        prices
            .as_ref()
            .and_then(|v| v.get(i).copied().flatten())
            .and_then(|price| Price::quoted(price, decimals))
    };

    let mut out = Vec::new();
    let mut dropped = Vec::new();
    for (i, ts) in timestamps.iter().enumerate() {
        let open = price_at(&quote.open, i);
        let high = price_at(&quote.high, i);
        let low = price_at(&quote.low, i);
        let close = price_at(&quote.close, i);
        let volume = quote
            .volume
            .as_ref()
            .and_then(|v| v.get(i).copied().flatten());

        if let (Some(open), Some(high), Some(low), Some(close), Some(volume)) =
            (open, high, low, close, volume)
            && let Some(dt) = chrono::DateTime::from_timestamp(*ts, 0)
        {
            out.push(Ohlc {
                date: dt.with_timezone(&exchange_tz).date_naive(),
                open,
                high,
                low,
                close,
                volume,
                partial: false,
            });
        } else {
            let date = chrono::DateTime::from_timestamp(*ts, 0)
                .map(|dt| dt.with_timezone(&exchange_tz).date_naive());
            dropped.push(date);
        }
    }

    Ok((out, dropped))
}

pub(super) fn fold_into_periods(bars: Vec<Ohlc>, interval: &Interval) -> Vec<Ohlc> {
    let mut out: Vec<(NaiveDate, Ohlc)> = Vec::with_capacity(bars.len());
    for bar in bars {
        let session = bar.date;
        let start = interval.period_start(session);
        match out.last_mut() {
            Some((last_session, period)) if period.date == start => {
                if *last_session != session {
                    period.high = period.high.max(bar.high);
                    period.low = period.low.min(bar.low);
                    period.close = bar.close;
                    period.volume = period.volume.saturating_add(bar.volume);
                } else {
                    *period = Ohlc { date: start, ..bar };
                }
                *last_session = session;
            }
            _ => out.push((session, Ohlc { date: start, ..bar })),
        }
    }
    out.into_iter().map(|(_, bar)| bar).collect()
}

pub(super) fn parse_fundamentals(
    symbol: &str,
    quote_summary: &QuoteSummaryResponse,
) -> Result<Fundamentals, IdxError> {
    if let Some(err) = quote_summary.quote_summary.error.as_ref() {
        return Err(map_yahoo_error(symbol, "quoteSummary", err));
    }

    let result = quote_summary
        .quote_summary
        .result
        .as_ref()
        .and_then(|results| results.first())
        .ok_or(IdxError::ProviderUnavailable(None))?;

    let stats = result.default_key_statistics.as_ref();
    let fin = result.financial_data.as_ref();
    let summary = result.summary_detail.as_ref();

    Ok(Fundamentals {
        trailing_pe: stats
            .and_then(|s| s.trailing_pe.as_ref().and_then(|v| v.raw))
            .or_else(|| fin.and_then(|f| f.trailing_pe.as_ref().and_then(|v| v.raw)))
            .or_else(|| summary.and_then(|s| s.trailing_pe.as_ref().and_then(|v| v.raw))),
        forward_pe: stats
            .and_then(|s| s.forward_pe.as_ref().and_then(|v| v.raw))
            .or_else(|| fin.and_then(|f| f.forward_pe.as_ref().and_then(|v| v.raw)))
            .or_else(|| summary.and_then(|s| s.forward_pe.as_ref().and_then(|v| v.raw))),
        price_to_book: stats
            .and_then(|s| s.price_to_book.as_ref().and_then(|v| v.raw))
            .or_else(|| fin.and_then(|f| f.price_to_book.as_ref().and_then(|v| v.raw)))
            .or_else(|| summary.and_then(|s| s.price_to_book.as_ref().and_then(|v| v.raw))),
        return_on_equity: fin.and_then(|f| f.return_on_equity.as_ref().and_then(|v| v.raw)),
        profit_margins: fin.and_then(|f| f.profit_margins.as_ref().and_then(|v| v.raw)),
        return_on_assets: fin.and_then(|f| f.return_on_assets.as_ref().and_then(|v| v.raw)),
        revenue_growth: fin.and_then(|f| f.revenue_growth.as_ref().and_then(|v| v.raw)),
        earnings_growth: stats
            .and_then(|s| s.earnings_growth.as_ref().and_then(|v| v.raw))
            .or_else(|| fin.and_then(|f| f.earnings_growth.as_ref().and_then(|v| v.raw))),
        debt_to_equity: fin.and_then(|f| f.debt_to_equity.as_ref().and_then(|v| v.raw)),
        current_ratio: fin.and_then(|f| f.current_ratio.as_ref().and_then(|v| v.raw)),
        enterprise_value: stats
            .and_then(|s| s.enterprise_value.as_ref().and_then(|v| v.raw))
            .or_else(|| fin.and_then(|f| f.enterprise_value.as_ref().and_then(|v| v.raw))),
        ebitda: fin
            .and_then(|f| f.ebitda.as_ref().and_then(|v| v.raw))
            .or_else(|| stats.and_then(|s| s.ebitda.as_ref().and_then(|v| v.raw))),
        market_cap: fin
            .and_then(|f| f.market_cap.as_ref().and_then(|v| v.raw))
            .or_else(|| stats.and_then(|s| s.market_cap.as_ref().and_then(|v| v.raw)))
            .or_else(|| {
                summary
                    .and_then(|s| s.market_cap.as_ref().and_then(|v| v.raw))
                    .map(|n| n.round() as u64)
            }),
    })
}

pub(super) fn map_yahoo_error(symbol: &str, endpoint: &str, err: &ChartError) -> IdxError {
    if err.code.eq_ignore_ascii_case("Not Found") {
        return IdxError::SymbolNotFound(symbol.to_string());
    }
    IdxError::Http(format!(
        "yahoo {endpoint} error {}: {}",
        err.code, err.description
    ))
}

#[cfg(test)]
mod tests {
    use crate::api::types::Price;
    use chrono::NaiveDate;
    use proptest::prelude::*;

    use super::{fold_into_periods, parse_history, previous_close};
    use crate::api::types::{Interval, Ohlc};
    use crate::api::yahoo::raw_types::ChartResponse;

    fn day(raw: &str) -> NaiveDate {
        NaiveDate::parse_from_str(raw, "%Y-%m-%d").unwrap()
    }

    fn bars_of(fixture: &str) -> Vec<Ohlc> {
        let chart: ChartResponse = serde_json::from_str(fixture).unwrap();
        parse_history("BBCA.JK", &chart).unwrap().0
    }

    fn bar(date: &str, open: i64, high: i64, low: i64, close: i64, volume: u64) -> Ohlc {
        Ohlc {
            date: day(date),
            open: Price::whole(open),
            high: Price::whole(high),
            low: Price::whole(low),
            close: Price::whole(close),
            volume,
            partial: false,
        }
    }

    #[test]
    fn yahoo_sends_the_live_session_as_its_own_row_after_the_period_bar() {
        let raw = bars_of(include_str!(
            "../../../tests/fixtures/chart_bbca_1wk_live.json"
        ));
        let dates: Vec<_> = raw.iter().rev().take(2).map(|b| b.date).collect();
        assert_eq!(dates, [day("2026-12-03"), day("2026-11-30")]);
    }

    #[test]
    fn the_live_row_folds_into_its_week_dated_by_the_monday() {
        let raw = bars_of(include_str!(
            "../../../tests/fixtures/chart_bbca_1wk_live.json"
        ));
        let folded = fold_into_periods(raw.clone(), &Interval::Week);
        assert_eq!(folded.len(), raw.len() - 1);
        assert!(
            folded
                .iter()
                .all(|b| b.date == Interval::Week.period_start(b.date)),
            "every weekly bar is dated by its Monday: {folded:?}"
        );
        let week = folded.last().unwrap();
        assert_eq!(week.date, day("2026-11-30"));
        assert_eq!(
            (week.open, week.high, week.low, week.close),
            (
                Price::whole(6000),
                Price::whole(6200),
                Price::whole(5900),
                Price::whole(5950)
            ),
            "the week opens with Monday's bar and closes with the live session"
        );
        assert_eq!(week.volume, 730_293_700 + 237_366_500);
        assert_eq!(folded[..folded.len() - 1], raw[..raw.len() - 2]);
    }

    #[test]
    fn the_live_row_folds_into_its_month_dated_by_the_first() {
        let raw = bars_of(include_str!(
            "../../../tests/fixtures/chart_bbca_1mo_live.json"
        ));
        let folded = fold_into_periods(raw.clone(), &Interval::Month);
        assert_eq!(folded.len(), raw.len() - 1);
        let month = folded.last().unwrap();
        assert_eq!(month.date, day("2026-12-01"));
        assert_eq!(
            (month.open, month.close, month.volume),
            (
                Price::whole(6050),
                Price::whole(5950),
                331_868_900 + 237_366_500
            )
        );
    }

    #[test]
    fn a_live_row_that_opens_a_new_period_is_redated_not_merged() {
        let folded = fold_into_periods(
            vec![
                bar("2026-11-23", 10, 12, 9, 11, 100),
                bar("2026-11-30", 11, 13, 10, 12, 50),
            ],
            &Interval::Week,
        );
        assert_eq!(folded.len(), 2);
        let midweek_live = fold_into_periods(
            vec![
                bar("2026-11-23", 10, 12, 9, 11, 100),
                bar("2026-12-02", 11, 13, 10, 12, 50),
            ],
            &Interval::Week,
        );
        assert_eq!(midweek_live[1].date, day("2026-11-30"));
        assert_eq!(midweek_live[1].volume, 50);
    }

    #[test]
    fn a_second_row_for_the_same_session_replaces_the_first_instead_of_doubling_it() {
        let folded = fold_into_periods(
            vec![
                bar("2026-11-30", 11, 13, 10, 12, 50),
                bar("2026-11-30", 11, 14, 10, 13, 60),
            ],
            &Interval::Week,
        );
        assert_eq!(folded, [bar("2026-11-30", 11, 14, 10, 13, 60)]);
    }

    #[test]
    fn daily_bars_pass_through_untouched() {
        let raw = bars_of(include_str!("../../../tests/fixtures/chart_bbca_3mo.json"));
        assert_eq!(fold_into_periods(raw.clone(), &Interval::Day), raw);
    }

    proptest! {
        #[test]
        fn folding_leaves_one_bar_per_period_and_keeps_every_share_traded(
            offsets in prop::collection::vec(0u64..70, 0..30),
            monthly in any::<bool>(),
        ) {
            let interval = if monthly { Interval::Month } else { Interval::Week };
            let mut dates: Vec<_> = offsets
                .iter()
                .map(|offset| day("2026-10-28") + chrono::Days::new(*offset))
                .collect();
            dates.sort();
            dates.dedup();
            let bars: Vec<_> = dates
                .iter()
                .enumerate()
                .map(|(i, date)| Ohlc { date: *date, ..bar("2026-01-01", 10, 20, 5, 15, i as u64 + 1) })
                .collect();
            let folded = fold_into_periods(bars.clone(), &interval);
            prop_assert_eq!(
                folded.iter().map(|b| b.volume).sum::<u64>(),
                bars.iter().map(|b| b.volume).sum::<u64>()
            );
            for pair in folded.windows(2) {
                prop_assert!(pair[0].date < pair[1].date, "{:?}", folded);
            }
            for b in &folded {
                prop_assert_eq!(b.date, interval.period_start(b.date));
            }
        }
    }

    /// A stated close that matches Yahoo's percentage stands; a stale one
    /// (the index on 2026-11-13) gives way to the close the percentage implies.
    #[test]
    fn a_stale_previous_close_gives_way_to_the_change_percent() {
        assert_eq!(
            previous_close(5500.0, Some(5475.0), Some(0.457)),
            Some(5475.0)
        );
        let index = previous_close(5344.406, Some(5115.04), Some(1.783)).unwrap();
        assert!((index - 5250.79).abs() < 0.5, "{index}");
        assert_eq!(previous_close(5500.0, Some(5475.0), None), Some(5475.0));
        assert_eq!(previous_close(5500.0, None, None), None);
        let derived = previous_close(5500.0, None, Some(0.457)).unwrap();
        assert!((derived - 5475.0).abs() < 0.5, "{derived}");
    }
}
