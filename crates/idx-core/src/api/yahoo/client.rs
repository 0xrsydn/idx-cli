use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveTime, Utc, Weekday};

use crate::api::idx_offset;
use crate::api::types::{Interval, Period};
use crate::curl_impersonate;
use crate::error::IdxError;
use crate::market::quote_session;
use crate::runtime;

use super::raw_types::{ChartResponse, QuoteSummaryResponse};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
const BASE_URL: &str = "https://query2.finance.yahoo.com";
const COOKIE_FETCH_URL: &str = "https://fc.yahoo.com";
const CRUMB_FETCH_URL: &str = "https://query1.finance.yahoo.com/v1/test/getcrumb";

pub(super) struct YahooClient {
    agent: ureq::Agent,
    crumb: Mutex<Option<String>>,
    /// One jar per client, paired with its crumb: clients in the same process
    /// (concurrent MCP calls) must not overwrite each other's cookies.
    cookie_jar: PathBuf,
}

impl YahooClient {
    pub(super) fn new() -> Self {
        let agent = crate::http::agent(crate::http::Timeouts::api(Duration::from_secs(30)));

        static NEXT_JAR: AtomicU64 = AtomicU64::new(0);
        let cookie_jar = std::env::temp_dir().join(format!(
            "idx_yf_{}_{}.txt",
            std::process::id(),
            NEXT_JAR.fetch_add(1, Ordering::Relaxed)
        ));
        Self {
            agent,
            crumb: Mutex::new(None),
            cookie_jar,
        }
    }

    fn yahoo_symbol(symbol: &str) -> String {
        match symbol.strip_prefix('^') {
            Some(index) => format!("%5E{index}"),
            None => symbol.to_string(),
        }
    }

    fn chart_url(symbol: &str, period: &Period, interval: &Interval) -> String {
        let symbol = Self::yahoo_symbol(symbol);
        format!(
            "{BASE_URL}/v8/finance/chart/{symbol}?range={}&interval={}",
            period.as_str(),
            interval.as_str()
        )
    }

    fn chart_url_between(symbol: &str, (start, end): (i64, i64), interval: &Interval) -> String {
        let symbol = Self::yahoo_symbol(symbol);
        format!(
            "{BASE_URL}/v8/finance/chart/{symbol}?period1={start}&period2={end}&interval={}",
            interval.as_str()
        )
    }

    fn quote_summary_url(symbol: &str, crumb: &str) -> String {
        let symbol = Self::yahoo_symbol(symbol);
        format!(
            "{BASE_URL}/v10/finance/quoteSummary/{symbol}?modules=summaryDetail,defaultKeyStatistics,financialData,incomeStatementHistory&crumb={crumb}"
        )
    }

    pub(super) fn parse_crumb_body(raw: &str) -> Result<String, IdxError> {
        let crumb = raw.trim();
        if crumb.is_empty() {
            return Err(IdxError::Http("received empty Yahoo crumb".to_string()));
        }

        let normalized = crumb.to_ascii_lowercase();
        if normalized.contains("<html>") || normalized.contains("<!doctype html") {
            return Err(IdxError::Http(
                "received HTML instead of a Yahoo crumb".to_string(),
            ));
        }
        if normalized.contains("too many requests") {
            return Err(IdxError::Http(
                "Yahoo crumb request was rate limited".to_string(),
            ));
        }

        Ok(crumb.to_string())
    }

    fn cookie_header_from_jar(path: &Path) -> Result<String, IdxError> {
        let jar = std::fs::read_to_string(path).map_err(|e| {
            IdxError::Http(format!(
                "failed to read Yahoo cookie jar {}: {e}",
                path.display()
            ))
        })?;

        let cookies: Vec<String> = jar
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return None;
                }

                let candidate = trimmed.strip_prefix("#HttpOnly_").unwrap_or(trimmed);
                if candidate.starts_with('#') {
                    return None;
                }

                let fields: Vec<_> = candidate.split('\t').collect();
                if fields.len() < 7 {
                    return None;
                }

                let name = fields[5].trim();
                let value = fields[6].trim();
                if name.is_empty() {
                    return None;
                }

                Some(format!("{name}={value}"))
            })
            .collect();

        if cookies.is_empty() {
            return Err(IdxError::Http(format!(
                "Yahoo cookie jar {} did not contain any cookies",
                path.display()
            )));
        }

        Ok(cookies.join("; "))
    }

    fn fetch_crumb_via_curl(&self) -> Result<String, IdxError> {
        let binary = curl_impersonate::chrome_curl_binary()?;

        let cookie_jar = &self.cookie_jar;
        let cookie_jar_str = cookie_jar.to_str().ok_or_else(|| {
            IdxError::Io(format!(
                "failed to encode Yahoo cookie jar path {}",
                cookie_jar.display()
            ))
        })?;

        // Step 1: fetch fc.yahoo.com to set A3 cookie (returns 404 but writes cookie jar).
        // We allow non-zero exit here since 404 still writes the cookie.
        let _ = Command::new(binary)
            .args([
                "--silent",
                "--max-time",
                "30",
                "--cookie-jar",
                cookie_jar_str,
                COOKIE_FETCH_URL,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output();

        let output = curl_impersonate::run(
            "Yahoo crumb fetch",
            &["--silent", "--cookie", cookie_jar_str, CRUMB_FETCH_URL],
        )?;

        let body = String::from_utf8_lossy(&output.stdout);
        Self::parse_crumb_body(&body)
    }

    fn get_or_init_crumb(&self) -> Result<String, IdxError> {
        let mut guard = self
            .crumb
            .lock()
            .map_err(|e| IdxError::Io(format!("crumb lock poisoned: {e}")))?;

        if let Some(crumb) = guard.as_ref() {
            return Ok(crumb.clone());
        }

        let crumb = self.fetch_crumb_via_curl()?;
        *guard = Some(crumb.clone());
        Ok(crumb)
    }

    fn clear_crumb(&self) -> Result<(), IdxError> {
        let mut guard = self
            .crumb
            .lock()
            .map_err(|e| IdxError::Io(format!("crumb lock poisoned: {e}")))?;
        *guard = None;
        Ok(())
    }

    fn retry_rate_limited<T, F>(&self, request: F) -> Result<Result<T, ureq::Error>, IdxError>
    where
        F: FnMut() -> Result<T, ureq::Error>,
    {
        Self::retry_rate_limited_with(request, std::thread::sleep, jitter)
    }

    fn retry_rate_limited_with<T, F, S, J>(
        mut request: F,
        mut sleeper: S,
        mut jitter_fn: J,
    ) -> Result<Result<T, ureq::Error>, IdxError>
    where
        F: FnMut() -> Result<T, ureq::Error>,
        S: FnMut(Duration),
        J: FnMut() -> Duration,
    {
        let mut wait = Duration::from_millis(250);

        for attempt in 0..3 {
            match request() {
                Err(ureq::Error::StatusCode(429)) => {
                    crate::telemetry::rate_limited_response("yahoo");
                    if attempt < 2 {
                        sleeper(wait + jitter_fn());
                        wait *= 2;
                        continue;
                    }
                    return Err(IdxError::RateLimited);
                }
                other => return Ok(other),
            }
        }

        Err(IdxError::RateLimited)
    }

    pub(super) fn fetch_chart(
        &self,
        symbol: &str,
        period: &Period,
        interval: &Interval,
    ) -> Result<ChartResponse, IdxError> {
        self.fetch_chart_url(symbol, &Self::chart_url(symbol, period, interval))
    }

    pub(super) fn fetch_chart_between(
        &self,
        symbol: &str,
        bounds: (i64, i64),
        interval: &Interval,
    ) -> Result<ChartResponse, IdxError> {
        self.fetch_chart_url(symbol, &Self::chart_url_between(symbol, bounds, interval))
    }

    fn fetch_chart_url(&self, symbol: &str, url: &str) -> Result<ChartResponse, IdxError> {
        let response = self
            .retry_rate_limited(|| self.agent.get(url).header("User-Agent", USER_AGENT).call())?;

        match response {
            Ok(ok) => ok
                .into_body()
                .read_json::<ChartResponse>()
                .map_err(|e| IdxError::ParseError(e.to_string())),
            Err(ureq::Error::StatusCode(404)) => Err(IdxError::SymbolNotFound(symbol.to_string())),
            Err(e) => Err(IdxError::Http(e.to_string())),
        }
    }

    pub(super) fn fetch_quote_summary(
        &self,
        symbol: &str,
    ) -> Result<QuoteSummaryResponse, IdxError> {
        for auth_attempt in 0..2 {
            let crumb = self.get_or_init_crumb()?;
            let cookie_header = match Self::cookie_header_from_jar(&self.cookie_jar) {
                Ok(header) => header,
                Err(err) => {
                    runtime::warn(format!("failed to parse Yahoo cookie jar: {err}"));
                    return Err(IdxError::AuthError(format!(
                        "failed to parse Yahoo cookies: {err}"
                    )));
                }
            };
            let url = Self::quote_summary_url(symbol, &crumb);
            let response = self.retry_rate_limited(|| {
                let mut req = self.agent.get(&url).header("User-Agent", USER_AGENT);
                if !cookie_header.is_empty() {
                    req = req.header("Cookie", &cookie_header);
                }
                req.call()
            })?;

            match response {
                Ok(ok) => {
                    return ok
                        .into_body()
                        .read_json::<QuoteSummaryResponse>()
                        .map_err(|e| IdxError::ParseError(e.to_string()));
                }
                Err(ureq::Error::StatusCode(401)) => {
                    if auth_attempt == 0 {
                        self.clear_crumb()?;
                        continue;
                    }
                    return Err(IdxError::Http(
                        "yahoo quoteSummary returned unauthorized (401)".to_string(),
                    ));
                }
                Err(ureq::Error::StatusCode(404)) => {
                    return Err(IdxError::SymbolNotFound(symbol.to_string()));
                }
                Err(e) => return Err(IdxError::Http(e.to_string())),
            }
        }

        Err(IdxError::RateLimited)
    }
}

pub(super) fn whole_period_bounds(
    period: &Period,
    interval: &Interval,
    now: DateTime<Utc>,
) -> Option<(i64, i64)> {
    if matches!(interval, Interval::Day) {
        return None;
    }
    let start = interval
        .period_start(first_day_of(period, now))
        .and_time(NaiveTime::MIN)
        .and_local_timezone(idx_offset())
        .single()?;
    Some((start.timestamp(), now.timestamp()))
}

fn first_day_of(period: &Period, now: DateTime<Utc>) -> NaiveDate {
    let months = match period {
        Period::OneDay => return quote_session(now),
        Period::FiveDays => return weekdays_before(quote_session(now), 4),
        Period::OneMonth => 1,
        Period::ThreeMonths => 3,
        Period::SixMonths => 6,
        Period::OneYear => 12,
        Period::TwoYears => 24,
        Period::FiveYears => 60,
    };
    let today = now.with_timezone(&idx_offset()).date_naive();
    let mut day = today
        .checked_sub_months(Months::new(months))
        .unwrap_or(today);
    while is_weekend(day) {
        day = day + Days::new(1);
    }
    day
}

fn weekdays_before(mut day: NaiveDate, count: usize) -> NaiveDate {
    for _ in 0..count {
        day = day - Days::new(1);
        while is_weekend(day) {
            day = day - Days::new(1);
        }
    }
    day
}

fn is_weekend(day: NaiveDate) -> bool {
    matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
}

fn jitter() -> Duration {
    Duration::from_millis(fastrand::u64(0..100))
}

impl Drop for YahooClient {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.cookie_jar);
    }
}

#[cfg(test)]
mod tests {
    use super::{YahooClient, whole_period_bounds};
    use crate::api::types::{Interval, Period};
    use std::time::Duration;

    fn wib(raw: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(&format!("{raw}+07:00"))
            .unwrap()
            .to_utc()
    }

    fn start_in_wib(period: &Period, interval: &Interval, now: &str) -> Option<String> {
        whole_period_bounds(period, interval, wib(now)).map(|(start, end)| {
            assert_eq!(end, wib(now).timestamp(), "the window runs up to now");
            chrono::DateTime::from_timestamp(start, 0)
                .unwrap()
                .with_timezone(&crate::api::idx_offset())
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        })
    }

    #[test]
    fn weekly_and_monthly_windows_start_on_a_monday_or_the_first() {
        let now = "2026-12-08T12:00:00";
        for (period, week, month) in [
            (Period::OneDay, "2026-12-07", "2026-12-01"),
            (Period::FiveDays, "2026-11-30", "2026-12-01"),
            (Period::OneMonth, "2026-11-09", "2026-11-01"),
            (Period::ThreeMonths, "2026-09-07", "2026-09-01"),
            (Period::SixMonths, "2026-06-08", "2026-06-01"),
            (Period::OneYear, "2025-12-08", "2025-12-01"),
            (Period::TwoYears, "2024-12-09", "2024-12-01"),
            (Period::FiveYears, "2021-12-06", "2021-12-01"),
        ] {
            for (interval, start) in [(Interval::Week, week), (Interval::Month, month)] {
                assert_eq!(
                    start_in_wib(&period, &interval, now).as_deref(),
                    Some(format!("{start}T00:00:00").as_str()),
                    "{period:?} of {interval:?} bars at {now} WIB: Yahoo's range=5d&interval=1wk summed \
                     the week of 2026-11-30 only from Wednesday, range=1y&interval=1mo left out 2025-12"
                );
            }
        }
    }

    #[test]
    fn daily_bars_keep_yahoo_range() {
        for period in Period::ALL {
            assert_eq!(
                whole_period_bounds(&period, &Interval::Day, wib("2026-12-08T12:00:00")),
                None
            );
        }
    }

    #[test]
    fn short_windows_count_sessions_and_long_ones_skip_a_starting_weekend() {
        for (period, interval, now, start) in [
            (
                Period::OneDay,
                Interval::Week,
                "2026-12-07T08:59:59",
                "2026-11-30",
            ),
            (
                Period::OneDay,
                Interval::Week,
                "2026-12-07T09:00:00",
                "2026-12-07",
            ),
            (
                Period::FiveDays,
                Interval::Week,
                "2026-12-05T10:00:00",
                "2026-11-30",
            ),
            (
                Period::FiveDays,
                Interval::Week,
                "2026-12-04T17:00:00",
                "2026-11-30",
            ),
            (
                Period::FiveDays,
                Interval::Week,
                "2026-12-03T17:00:00",
                "2026-11-23",
            ),
            (
                Period::FiveDays,
                Interval::Month,
                "2026-12-03T17:00:00",
                "2026-11-01",
            ),
            (
                Period::OneDay,
                Interval::Month,
                "2026-12-01T08:00:00",
                "2026-11-01",
            ),
            (
                Period::OneMonth,
                Interval::Month,
                "2026-03-31T12:00:00",
                "2026-03-01",
            ),
            (
                Period::OneMonth,
                Interval::Week,
                "2026-03-31T12:00:00",
                "2026-03-02",
            ),
            (
                Period::OneMonth,
                Interval::Month,
                "2026-03-27T12:00:00",
                "2026-02-01",
            ),
        ] {
            assert_eq!(
                start_in_wib(&period, &interval, now).as_deref(),
                Some(format!("{start}T00:00:00").as_str()),
                "{period:?} of {interval:?} bars at {now} WIB (2026-12-04 is a Friday, 2026-02-28 a Saturday)"
            );
        }
    }

    #[test]
    fn chart_urls_name_a_range_or_explicit_bounds() {
        assert_eq!(
            YahooClient::chart_url("BBCA.JK", &Period::FiveDays, &Interval::Day),
            "https://query2.finance.yahoo.com/v8/finance/chart/BBCA.JK?range=5d&interval=1d"
        );
        assert_eq!(
            YahooClient::chart_url_between(
                "^JKSE",
                (1_796_403_600, 1_796_709_600),
                &Interval::Week
            ),
            "https://query2.finance.yahoo.com/v8/finance/chart/%5EJKSE?period1=1796403600&period2=1796709600&interval=1wk"
        );
    }

    /// Yahoo lists an index without the exchange suffix idx resolves it to.
    #[test]
    fn index_tickers_drop_the_exchange_suffix() {
        assert_eq!(YahooClient::yahoo_symbol("^JKSE"), "%5EJKSE");
        assert_eq!(YahooClient::yahoo_symbol("^GSPC"), "%5EGSPC");
        assert_eq!(YahooClient::yahoo_symbol("BBCA.JK"), "BBCA.JK");
    }

    #[test]
    fn parses_crumb_body_trimmed() {
        let crumb = YahooClient::parse_crumb_body("  abc123xyz\n").expect("crumb should parse");
        assert_eq!(crumb, "abc123xyz");

        let empty = YahooClient::parse_crumb_body(" \n").expect_err("empty crumb must fail");
        assert!(matches!(empty, crate::error::IdxError::Http(_)));

        let html = YahooClient::parse_crumb_body("<html>blocked</html>")
            .expect_err("html crumb must fail");
        assert!(matches!(html, crate::error::IdxError::Http(_)));

        let rate_limited = YahooClient::parse_crumb_body("Too Many Requests")
            .expect_err("rate limited crumb must fail");
        assert!(matches!(rate_limited, crate::error::IdxError::Http(_)));
    }

    #[test]
    fn retry_rate_limited_succeeds_after_retry() {
        let mut attempts = 0;
        let mut sleeps = Vec::new();

        let result = YahooClient::retry_rate_limited_with(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(ureq::Error::StatusCode(429))
                } else {
                    Ok("ok")
                }
            },
            |duration| sleeps.push(duration),
            || Duration::ZERO,
        )
        .expect("retry helper should not fail")
        .expect("third attempt should succeed");

        assert_eq!(result, "ok");
        assert_eq!(attempts, 3);
        assert_eq!(
            sleeps,
            vec![Duration::from_millis(250), Duration::from_millis(500)]
        );
    }

    #[test]
    fn retry_rate_limited_returns_rate_limited_after_exhaustion() {
        let mut attempts = 0;
        let mut sleeps = Vec::new();

        let err = YahooClient::retry_rate_limited_with(
            || {
                attempts += 1;
                Err::<(), ureq::Error>(ureq::Error::StatusCode(429))
            },
            |duration| sleeps.push(duration),
            || Duration::ZERO,
        )
        .expect_err("rate-limited helper should fail after three attempts");

        assert!(matches!(err, crate::error::IdxError::RateLimited));
        assert_eq!(attempts, 3);
        assert_eq!(
            sleeps,
            vec![Duration::from_millis(250), Duration::from_millis(500)]
        );
    }
}
