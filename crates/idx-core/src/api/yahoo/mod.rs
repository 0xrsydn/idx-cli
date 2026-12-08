mod client;
mod map;
mod parse;
mod raw_types;

use crate::api::types::{Bar, Fundamentals, Interval, Period, Quote};
use crate::api::{FundamentalsProvider, HistoryProvider, QuoteProvider};
use crate::error::IdxError;

use client::{YahooClient, whole_period_bounds};
use map::{fold_into_periods, parse_fundamentals, parse_quote};
use parse::parse_history_with_verbose;
use raw_types::ChartResponse;

#[cfg(test)]
pub(crate) use parse::parse_history_from_str;
#[cfg(feature = "testing")]
pub(crate) use parse::{
    parse_fundamentals_from_str, parse_history_from_str_with_verbose, parse_quote_from_str,
};

pub struct YahooProvider {
    client: YahooClient,
    verbose: bool,
}

impl YahooProvider {
    pub fn new(verbose: bool) -> Self {
        Self {
            client: YahooClient::new(),
            verbose,
        }
    }
}

impl QuoteProvider for YahooProvider {
    fn quote(&self, symbol: &str) -> Result<Quote, IdxError> {
        let chart = self
            .client
            .fetch_chart(symbol, &Period::OneDay, &Interval::Day)?;
        parse_quote(symbol, &chart)
    }
}

impl FundamentalsProvider for YahooProvider {
    fn fundamentals(&self, symbol: &str) -> Result<Fundamentals, IdxError> {
        let quote_summary = self.client.fetch_quote_summary(symbol)?;
        parse_fundamentals(symbol, &quote_summary)
    }
}

impl HistoryProvider for YahooProvider {
    fn history(
        &self,
        symbol: &str,
        period: &Period,
        interval: &Interval,
    ) -> Result<Vec<Bar>, IdxError> {
        let chart = match whole_period_bounds(period, interval, chrono::Utc::now()) {
            Some(bounds) => {
                let whole = self.client.fetch_chart_between(symbol, bounds, interval)?;
                if has_no_sessions(&whole) {
                    self.client.fetch_chart(symbol, period, interval)?
                } else {
                    whole
                }
            }
            None => self.client.fetch_chart(symbol, period, interval)?,
        };
        let bars = parse_history_with_verbose(symbol, &chart, self.verbose)?;
        Ok(fold_into_periods(bars, interval))
    }
}

fn has_no_sessions(chart: &ChartResponse) -> bool {
    chart.chart.error.is_none()
        && chart
            .chart
            .result
            .as_ref()
            .and_then(|results| results.first())
            .and_then(|result| result.timestamp.as_ref())
            .is_none_or(Vec::is_empty)
}

#[cfg(test)]
mod tests {
    use super::has_no_sessions;
    use super::raw_types::ChartResponse;

    fn chart(raw: &str) -> ChartResponse {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn a_window_without_trading_days_has_no_sessions() {
        let empty = chart(
            r#"{"chart":{"result":[{"meta":{"currency":"IDR","symbol":"BBCA.JK"},"indicators":{"quote":[{}]}}],"error":null}}"#,
        );
        assert!(
            has_no_sessions(&empty),
            "BBCA over the weekend of 2026-12-05; Yahoo's own range reaches further back"
        );
        let traded = chart(
            r#"{"chart":{"result":[{"timestamp":[1796403600],"indicators":{"quote":[{}]}}],"error":null}}"#,
        );
        assert!(!has_no_sessions(&traded));
        let failed = chart(
            r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}"#,
        );
        assert!(
            !has_no_sessions(&failed),
            "an error is reported, not retried"
        );
    }
}
