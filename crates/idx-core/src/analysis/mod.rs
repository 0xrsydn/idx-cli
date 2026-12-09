pub mod bandar;
pub mod fundamental;
pub mod report;
pub mod signals;
pub mod technical;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::api::types::{Fundamentals, Interval, Ohlc, Period};
use crate::broker::types::{BrokerBoard, BrokerInvestor, BrokerRange};
use crate::client::{CachePolicy, CacheSpec, Fetched, Idx, StaleFallback, cached_fetch};
use crate::config::HistoryProviderKind;
use crate::error::IdxError;
use crate::market::{
    HistorySource, is_behind_session, latest_session, mark_unclosed_bars, on_idx_clock,
};
use bandar::{BandarReport, analyze_bandar, check_top};
use fundamental::{
    FundamentalReport, GrowthReport, RiskReport, ValuationReport, analyze_fundamental,
    analyze_growth, analyze_risk, analyze_valuation,
};
use report::{TechnicalReport, build_technical_report};

const COMPARE_THREADS: usize = 4;

/// Analysis reports. Reports are cached as computed, not their inputs.
pub struct Analysis<'a> {
    pub(crate) idx: &'a Idx,
}

/// Comparison results; symbols that failed are listed with their error.
pub struct Comparison {
    pub reports: Vec<Fetched<FundamentalReport>>,
    pub failures: Vec<(String, IdxError)>,
}

/// One investor side is weighed against its own selling, which the source
/// gives only across all boards.
fn check_scope(investor: BrokerInvestor, board: BrokerBoard) -> Result<(), IdxError> {
    if investor == BrokerInvestor::All || board == BrokerBoard::All {
        Ok(())
    } else {
        Err(IdxError::InvalidInput(format!(
            "bandar for {} investors needs board all: the broker summary gives one side's \
selling only across all boards",
            investor.as_str()
        )))
    }
}

/// Bandar readings for several symbols, strongest accumulation first;
/// symbols that failed are listed with their error.
pub struct BandarScreen {
    pub reports: Vec<Fetched<BandarReport>>,
    pub failures: Vec<(String, IdxError)>,
}

/// The sessions and trades a bandar reading covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BandarQuery {
    pub range: BrokerRange,
    pub investor: BrokerInvestor,
    pub board: BrokerBoard,
    /// Headline tier, one of `bandar::TIERS`.
    pub top: u8,
}

impl Analysis<'_> {
    /// Bandarmology over the broker summary `query` selects.
    pub fn bandar(
        &self,
        symbol: &str,
        query: &BandarQuery,
        policy: CachePolicy,
    ) -> Result<Fetched<BandarReport>, IdxError> {
        let top = check_top(query.top)?;
        check_scope(query.investor, query.board)?;
        let summary =
            self.idx
                .broker()
                .fetch(symbol, query.range, query.investor, query.board, policy)?;
        Ok(summary.map(|summary| analyze_bandar(&summary, top)))
    }

    /// [`Self::bandar`] for each symbol, ranked by the headline imbalance.
    /// Invalid input fails the screen; an upstream-wide error fails every symbol after it.
    pub fn bandar_screen<S: AsRef<str>>(
        &self,
        symbols: &[S],
        query: &BandarQuery,
        policy: CachePolicy,
    ) -> Result<BandarScreen, IdxError> {
        check_top(query.top)?;
        check_scope(query.investor, query.board)?;
        let mut seen = std::collections::HashSet::with_capacity(symbols.len());
        let mut reports = Vec::new();
        let mut failures = Vec::new();
        let mut outage: Option<IdxError> = None;
        for symbol in symbols {
            let resolved = self.idx.resolve(symbol.as_ref())?;
            if !seen.insert(resolved.clone()) {
                continue;
            }
            if let Some(err) = &outage {
                failures.push((resolved, err.clone()));
                continue;
            }
            match self.bandar(&resolved, query, policy) {
                Ok(report) => reports.push(report),
                Err(err @ IdxError::InvalidInput(_)) => return Err(err),
                Err(err) => {
                    if err.is_upstream_wide() {
                        outage = Some(err.clone());
                    }
                    failures.push((resolved, err));
                }
            }
        }
        if reports.is_empty() {
            return Err(outage
                .or_else(|| failures.pop().map(|(_, err)| err))
                .unwrap_or_else(|| IdxError::InvalidInput("no symbols to screen".to_string())));
        }
        // Strongest accumulation first; readings without an imbalance last.
        reports.sort_by_key(|report| std::cmp::Reverse(report.data.imbalance_bps));
        Ok(BandarScreen { reports, failures })
    }

    /// Where `technical` reads its year of daily history from, for an
    /// optional `--history-provider` override.
    pub fn technical_source(&self, mode: Option<HistoryProviderKind>) -> HistorySource {
        self.idx
            .market()
            .history_source(mode, &Period::OneYear, &Interval::Day)
    }

    /// Technical analysis over one year of daily history from `source`
    /// (see `technical_source`).
    pub fn technical(
        &self,
        symbol: &str,
        source: HistorySource,
        policy: CachePolicy,
    ) -> Result<Fetched<TechnicalReport>, IdxError> {
        let idx = self.idx;
        let resolved = idx.resolve(symbol)?;
        let mut report = idx.market().with_history_fallback(source, |source| {
            let provider = idx.history_client(source.provider);
            let bucket = format!("{}-technical-v3", source.provider.as_str());
            cached_fetch(
                &idx.cache,
                CacheSpec {
                    bucket: &bucket,
                    key: &resolved,
                    ttl_secs: idx.config.quote_ttl,
                    stale_fallback: StaleFallback::PRICE_HISTORY,
                    subject: &resolved,
                    source: source.provider.as_str(),
                },
                policy,
                || provider.history(&resolved, &Period::OneYear, &Interval::Day),
                |history| completed_day_report(&resolved, history, Utc::now()),
            )
        })?;
        if on_idx_clock(&resolved) {
            report.data.behind_session =
                is_behind_session(report.data.as_of, latest_session(Utc::now()));
        }
        Ok(report)
    }

    pub fn growth(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<GrowthReport>, IdxError> {
        self.fundamental_report(symbol, "growth", policy, |_, f| analyze_growth(f))
    }

    pub fn valuation(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<ValuationReport>, IdxError> {
        self.fundamental_report(symbol, "valuation", policy, |_, f| analyze_valuation(f))
    }

    pub fn risk(&self, symbol: &str, policy: CachePolicy) -> Result<Fetched<RiskReport>, IdxError> {
        self.fundamental_report(symbol, "risk-v2", policy, |_, f| analyze_risk(f))
    }

    pub fn fundamental(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<FundamentalReport>, IdxError> {
        self.fundamental_report(symbol, "fundamental-v2", policy, analyze_fundamental)
    }

    /// Fundamental reports for each symbol. Fails only if every symbol fails
    /// (with the last error) or a symbol cannot be resolved.
    pub fn compare<S: AsRef<str>>(
        &self,
        symbols: &[S],
        policy: CachePolicy,
    ) -> Result<Comparison, IdxError> {
        let mut seen = std::collections::HashSet::with_capacity(symbols.len());
        let mut resolved = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            let symbol = self.idx.resolve(symbol.as_ref())?;
            if seen.insert(symbol.clone()) {
                resolved.push(symbol);
            }
        }
        let answers = crate::runtime::fan_out(&resolved, COMPARE_THREADS, |symbol| {
            self.fundamental(symbol, policy)
        });
        let mut reports = Vec::new();
        let mut failures = Vec::new();
        for (symbol, answer) in resolved.into_iter().zip(answers) {
            match answer {
                Ok(report) => reports.push(report),
                Err(err) => failures.push((symbol, err)),
            }
        }

        if reports.is_empty() {
            return Err(failures.pop().map(|(_, err)| err).unwrap_or_else(|| {
                IdxError::CacheMiss("fundamental/no symbols could be compared".to_string())
            }));
        }
        Ok(Comparison { reports, failures })
    }

    fn fundamental_report<T>(
        &self,
        symbol: &str,
        bucket: &str,
        policy: CachePolicy,
        analyzer: impl FnOnce(&str, &Fundamentals) -> T,
    ) -> Result<Fetched<T>, IdxError>
    where
        T: Serialize + DeserializeOwned,
    {
        let idx = self.idx;
        let resolved = idx.resolve_company(symbol, "fundamentals")?;
        let bucket = idx.bucket(bucket);
        cached_fetch(
            &idx.cache,
            CacheSpec {
                bucket: &bucket,
                key: &resolved,
                ttl_secs: idx.config.fundamental_ttl,
                stale_fallback: StaleFallback::AnyAge,
                subject: &resolved,
                source: idx.provider.kind().as_str(),
            },
            policy,
            || idx.provider.market().fundamentals(&resolved),
            |fundamentals| Ok(analyzer(&resolved, &fundamentals)),
        )
    }
}

fn completed_day_report(
    resolved: &str,
    history: Vec<Ohlc>,
    now: DateTime<Utc>,
) -> Result<TechnicalReport, IdxError> {
    build_technical_report(
        resolved,
        &mark_unclosed_bars(resolved, history, &Interval::Day, now),
    )
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Datelike, Days, NaiveDate, Utc, Weekday};

    use super::completed_day_report;
    use super::report::{TechnicalReport, build_technical_report};
    use crate::api::types::{Ohlc, Price};
    use crate::market::{is_behind_session, latest_session};

    const FRIDAY: &str = "2026-12-04";
    const MONDAY: &str = "2026-12-07";

    fn wib(raw: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("{raw}+07:00"))
            .expect("valid WIB time")
            .to_utc()
    }

    fn day(raw: &str) -> NaiveDate {
        raw.parse().expect("valid date")
    }

    fn completed_weekdays_until_friday() -> Vec<Ohlc> {
        let mut dates = Vec::new();
        let mut date = day(FRIDAY);
        while dates.len() < 60 {
            if !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
                dates.push(date);
            }
            date = date - Days::new(1);
        }
        dates.reverse();
        dates
            .into_iter()
            .enumerate()
            .map(|(i, date)| {
                let close = 9000 + 25 * (i as i64 % 7) + 10 * i as i64;
                Ohlc {
                    date,
                    open: Price::whole(close - 25),
                    high: Price::whole(close + 50),
                    low: Price::whole(close - 50),
                    close: Price::whole(close),
                    volume: 216_000_000 + (i as u64 % 5) * 1_000_000,
                    partial: false,
                }
            })
            .collect()
    }

    fn with_monday_bar(completed: &[Ohlc]) -> Vec<Ohlc> {
        let mut history = completed.to_vec();
        history.push(Ohlc {
            date: day(MONDAY),
            open: Price::whole(9500),
            high: Price::whole(9525),
            low: Price::whole(8900),
            close: Price::whole(8925),
            volume: 9_000_000,
            partial: false,
        });
        history
    }

    fn indicators(report: &TechnicalReport) -> [Option<f64>; 5] {
        [
            report.rsi14,
            report.macd.line,
            report.macd.signal,
            report.macd.histogram,
            report.volume.ratio20,
        ]
    }

    #[test]
    fn todays_unfinished_bar_is_left_out_while_idx_is_trading() {
        let completed = completed_weekdays_until_friday();
        let up_to_friday =
            build_technical_report("BBCA.JK", &completed).expect("report on completed sessions");
        let now = wib(&format!("{MONDAY}T09:26:00"));

        let report = completed_day_report("BBCA.JK", with_monday_bar(&completed), now)
            .expect("report during Monday's session");

        assert_eq!(report.as_of, day(FRIDAY), "Monday's session has not closed");
        assert!(
            !is_behind_session(report.as_of, latest_session(now)),
            "Friday is the latest completed session at 09:26 WIB on Monday"
        );
        assert_eq!(report.current_price, up_to_friday.current_price);
        assert_eq!(report.volume.current, up_to_friday.volume.current);
        assert_eq!(
            indicators(&report),
            indicators(&up_to_friday),
            "RSI, MACD and the volume ratio run over completed sessions only"
        );
        let ratio = report.volume.ratio20.expect("20 sessions of volume");
        assert!(
            ratio > 0.9,
            "9M traded by 09:26 against a 216M daily average is not a volume collapse: {ratio}"
        );
    }

    #[test]
    fn todays_bar_counts_once_the_session_has_closed() {
        let completed = completed_weekdays_until_friday();
        let up_to_friday =
            build_technical_report("BBCA.JK", &completed).expect("report on completed sessions");
        let now = wib(&format!("{MONDAY}T16:15:00"));

        let report = completed_day_report("BBCA.JK", with_monday_bar(&completed), now)
            .expect("report after Monday's close");

        assert_eq!(report.as_of, day(MONDAY));
        assert_eq!(report.current_price, Price::whole(8925));
        assert_eq!(report.volume.current, 9_000_000);
        assert!(!is_behind_session(report.as_of, latest_session(now)));
        assert!(
            report.volume.ratio20.is_some_and(|ratio| ratio < 0.1),
            "{:?}",
            report.volume.ratio20
        );
        assert_ne!(report.rsi14, up_to_friday.rsi14);
        assert_ne!(report.macd.histogram, up_to_friday.macd.histogram);
    }

    #[test]
    fn an_index_on_the_idx_clock_leaves_out_its_unfinished_bar_too() {
        let completed = completed_weekdays_until_friday();
        let report = completed_day_report(
            "^JKSE",
            with_monday_bar(&completed),
            wib(&format!("{MONDAY}T11:00:00")),
        )
        .expect("index report");
        assert_eq!(report.as_of, day(FRIDAY));
    }

    #[test]
    fn a_symbol_off_the_idx_clock_keeps_every_bar() {
        let completed = completed_weekdays_until_friday();
        let report = completed_day_report(
            "^GSPC",
            with_monday_bar(&completed),
            wib(&format!("{MONDAY}T09:26:00")),
        )
        .expect("non-IDX report");
        assert_eq!(report.as_of, day(MONDAY));
    }

    #[test]
    fn a_series_of_only_todays_unfinished_bar_still_reports_it() {
        let only_today = with_monday_bar(&[]);
        let report =
            completed_day_report("NEWS.JK", only_today, wib(&format!("{MONDAY}T09:26:00")))
                .expect("a first day of trading has no completed session to fall back on");
        assert_eq!(report.as_of, day(MONDAY));
        assert_eq!(report.current_price, Price::whole(8925));
        assert_eq!(indicators(&report), [None; 5]);
    }
}
