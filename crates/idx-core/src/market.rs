//! Market data: quotes, price history, and the screener.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::api::types::{Interval, Intraday, Ohlc, OrderBook, Period, Quote};
use crate::api::{ScreenerScope, ScreenerUniverse, history_source, idx_offset, stockbit};
use crate::client::{CachePolicy, CacheSpec, Fetched, Idx, StaleFallback, cached_fetch};
use crate::config::{HistoryProviderKind, ProviderKind};
use crate::error::IdxError;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum CachedHistory {
    WithWarnings {
        bars: Vec<Ohlc>,
        warnings: Vec<String>,
    },
    Bars(Vec<Ohlc>),
}

impl CachedHistory {
    fn from_parts(bars: Vec<Ohlc>, warnings: Vec<String>) -> Self {
        if warnings.is_empty() {
            Self::Bars(bars)
        } else {
            Self::WithWarnings { bars, warnings }
        }
    }

    fn into_parts(self) -> (Vec<Ohlc>, Vec<String>) {
        match self {
            Self::WithWarnings { bars, warnings } => (bars, warnings),
            Self::Bars(bars) => (bars, Vec::new()),
        }
    }
}

pub struct Market<'a> {
    pub(crate) idx: &'a Idx,
}

/// Which provider serves history, and whether that differs from the selected
/// market provider because `auto` fell back (MSN history is price-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistorySource {
    pub provider: ProviderKind,
    pub mode: HistoryProviderKind,
    pub is_fallback: bool,
}

/// The provider that quotes `resolved` when `selected` is the user's choice.
/// MSN has no indices, so an index ticker (`^JKSE`) asked of it goes to
/// Yahoo; every other symbol and provider stays as chosen.
fn quote_route(selected: ProviderKind, resolved: &str) -> ProviderKind {
    if selected == ProviderKind::Msn && resolved.starts_with('^') {
        ProviderKind::Yahoo
    } else {
        selected
    }
}

pub struct Quotes {
    pub quotes: Vec<Fetched<Quote>>,
    pub failures: Vec<(String, IdxError)>,
}

fn refuses_this_client(err: &IdxError) -> bool {
    matches!(
        err,
        IdxError::UpstreamBlocked(_)
            | IdxError::CloudflareChallenge(_)
            | IdxError::RateLimited
            | IdxError::AuthError(_)
    )
}

const QUOTE_THREADS: usize = 4;

impl Market<'_> {
    pub fn quotes<S: AsRef<str>>(
        &self,
        symbols: &[S],
        policy: CachePolicy,
    ) -> Result<Quotes, IdxError> {
        let idx = self.idx;
        let base_bucket = idx.bucket("quote");
        let ttl_secs = match idx.provider.kind() {
            ProviderKind::Stockbit => idx.config.quote_ttl.min(stockbit::CACHE_TTL_SECS),
            _ => idx.config.quote_ttl,
        };
        let session = quote_session(Utc::now());
        let mut seen = std::collections::HashSet::with_capacity(symbols.len());
        let mut unique = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            let resolved = idx.resolve(symbol.as_ref())?;
            if seen.insert(resolved.clone()) {
                unique.push(resolved);
            }
        }
        let threads = match idx.provider.kind() {
            ProviderKind::Stockbit => 1,
            _ => QUOTE_THREADS,
        };
        let refused = AtomicBool::new(false);
        let answers = crate::runtime::fan_out(&unique, threads, |resolved| {
            if refused.load(AtomicOrdering::Relaxed) {
                return None;
            }
            let (provider, bucket) = match quote_route(idx.provider.kind(), resolved) {
                ProviderKind::Yahoo if idx.provider.kind() != ProviderKind::Yahoo => {
                    (idx.yahoo_quotes(), "yahoo-quote".to_string())
                }
                _ => (&idx.provider, base_bucket.clone()),
            };
            let fetched = cached_fetch(
                &idx.cache,
                CacheSpec {
                    bucket: &bucket,
                    key: resolved,
                    ttl_secs,
                    stale_fallback: StaleFallback::LIVE_SESSION,
                    subject: resolved,
                    source: provider.kind().as_str(),
                },
                policy,
                || provider.market().quote(resolved),
                Ok,
            );
            let outcome = match fetched {
                Ok(mut quote) => {
                    if on_idx_clock(resolved) {
                        mark_behind_session(&mut quote.data, session);
                    }
                    if policy != CachePolicy::Offline
                        && provider.kind() == ProviderKind::Msn
                        && on_idx_clock(resolved)
                    {
                        quote = catch_up_from(quote, session, || {
                            let yahoo = idx.yahoo_quotes();
                            cached_fetch(
                                &idx.cache,
                                CacheSpec {
                                    bucket: "yahoo-quote",
                                    key: resolved,
                                    ttl_secs,
                                    stale_fallback: StaleFallback::LIVE_SESSION,
                                    subject: resolved,
                                    source: yahoo.kind().as_str(),
                                },
                                policy,
                                || yahoo.market().quote(resolved),
                                Ok,
                            )
                        });
                    }
                    Ok(quote)
                }
                Err(err) => {
                    if refuses_this_client(&err) {
                        refused.store(true, AtomicOrdering::Relaxed);
                    }
                    Err(err)
                }
            };
            Some(outcome)
        });
        let mut quotes = Vec::with_capacity(unique.len());
        let mut failures = Vec::new();
        for (resolved, outcome) in unique.into_iter().zip(answers) {
            match outcome {
                Some(Ok(quote)) => quotes.push(quote),
                Some(Err(err)) if refuses_this_client(&err) => return Err(err),
                Some(Err(err)) => failures.push((resolved, err)),
                None => {}
            }
        }
        if quotes.is_empty() {
            return Err(failures
                .pop()
                .map(|(_, err)| err)
                .unwrap_or_else(|| IdxError::InvalidInput("no symbols to quote".to_string())));
        }
        Ok(Quotes { quotes, failures })
    }

    /// Today's session of one IDX symbol from Stockbit's public page,
    /// whichever market provider is selected: the quote (bid/offer only while
    /// the market is open) and the price per minute.
    pub fn intraday(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<Intraday>, IdxError> {
        let idx = self.idx;
        let resolved = idx.resolve(symbol)?;
        let provider = idx.stockbit_client();
        let mut day = cached_fetch(
            &idx.cache,
            CacheSpec {
                bucket: "stockbit-intraday",
                key: &resolved,
                ttl_secs: idx.config.quote_ttl.min(stockbit::CACHE_TTL_SECS),
                stale_fallback: StaleFallback::LIVE_SESSION,
                subject: &resolved,
                source: stockbit::SOURCE,
            },
            policy,
            || provider.intraday(&resolved),
            Ok,
        )?;
        // Stockbit's page keeps the last session's chart up after the close,
        // so a cached or lagging day reads as current unless it is marked.
        mark_intraday_session(&mut day.data, quote_session(Utc::now()));
        Ok(day)
    }

    /// Resolves the history source for an optional `--history-provider`
    /// override and the window asked for, without fetching.
    pub fn history_source(
        &self,
        mode: Option<HistoryProviderKind>,
        period: &Period,
        interval: &Interval,
    ) -> HistorySource {
        let mode = mode.unwrap_or(self.idx.config.history_provider);
        let selected = self.idx.provider.kind();
        let session = mode == HistoryProviderKind::Auto
            && selected == ProviderKind::Stockbit
            && stockbit::has_session();
        let provider = history_source(selected, mode, period, interval, session);
        HistorySource {
            provider,
            mode,
            is_fallback: mode == HistoryProviderKind::Auto && provider != selected,
        }
    }

    pub fn history(
        &self,
        symbol: &str,
        period: &Period,
        interval: &Interval,
        source: HistorySource,
        policy: CachePolicy,
    ) -> Result<Fetched<Vec<Ohlc>>, IdxError> {
        let idx = self.idx;
        let resolved = idx.resolve(symbol)?;
        let key = format!("{resolved}-{}-{}", period.as_str(), interval.as_str());
        self.with_history_fallback(source, |source| {
            let provider = idx.history_client(source.provider);
            let bucket = format!("{}-history", source.provider.as_str());
            let fetched = cached_fetch(
                &idx.cache,
                CacheSpec {
                    bucket: &bucket,
                    key: &key,
                    ttl_secs: idx.config.quote_ttl,
                    stale_fallback: StaleFallback::PRICE_HISTORY,
                    subject: &resolved,
                    source: source.provider.as_str(),
                },
                policy,
                || {
                    let (result, warnings) = crate::runtime::capture_warnings(|| {
                        provider.history(&resolved, period, interval)
                    });
                    match result {
                        Ok(bars) => Ok((bars, warnings)),
                        Err(err) => {
                            warnings.into_iter().for_each(crate::runtime::warn);
                            Err(err)
                        }
                    }
                },
                |(bars, warnings)| {
                    Ok(CachedHistory::from_parts(
                        mark_unclosed_bars(&resolved, bars, interval, Utc::now()),
                        warnings,
                    ))
                },
            )?;
            let (bars, warnings) = fetched.data.into_parts();
            warnings.into_iter().for_each(crate::runtime::warn);
            Ok(Fetched {
                data: bars,
                source: fetched.source,
                fetched_at: fetched.fetched_at,
                stale: fetched.stale,
            })
        })
    }

    /// Runs `fetch` on `source`; when `auto` picked Stockbit because a
    /// session file exists and Stockbit then refuses that session, runs it
    /// again on Yahoo instead of failing (`has_session` sees only the file).
    pub(crate) fn with_history_fallback<T>(
        &self,
        source: HistorySource,
        fetch: impl Fn(HistorySource) -> Result<Fetched<T>, IdxError>,
    ) -> Result<Fetched<T>, IdxError> {
        match fetch(source) {
            Err(IdxError::AuthError(reason))
                if source.mode == HistoryProviderKind::Auto
                    && source.provider == ProviderKind::Stockbit =>
            {
                crate::runtime::warn(format!("{reason}; history falls back to yahoo meanwhile"));
                fetch(HistorySource {
                    provider: ProviderKind::Yahoo,
                    is_fallback: self.idx.provider.kind() != ProviderKind::Yahoo,
                    ..source
                })
            }
            other => other,
        }
    }

    /// The order book of one IDX stock from the user's Stockbit session,
    /// whichever market provider is selected.
    pub fn orderbook(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<OrderBook>, IdxError> {
        let idx = self.idx;
        let resolved = idx.resolve(symbol)?;
        let provider = idx.stockbit_client();
        cached_fetch(
            &idx.cache,
            CacheSpec {
                bucket: "stockbit-orderbook",
                key: &resolved,
                ttl_secs: idx.config.quote_ttl.min(stockbit::CACHE_TTL_SECS),
                stale_fallback: StaleFallback::LIVE_SESSION,
                subject: &resolved,
                source: stockbit::SOURCE,
            },
            policy,
            || provider.orderbook(&resolved),
            Ok,
        )
    }

    /// `orderbook`, warning when the market is not trading: outside a
    /// session the book reads like a live one, in JSON above all.
    pub fn orderbook_for_reader(
        &self,
        symbol: &str,
        policy: CachePolicy,
    ) -> Result<Fetched<OrderBook>, IdxError> {
        let fetched = self.orderbook(symbol, policy)?;
        if let Some(notice) =
            stockbit::exodus::not_trading_notice(fetched.data.market_status.as_deref())
        {
            crate::runtime::warn(notice);
        }
        Ok(fetched)
    }

    /// Screener results, ranked locally and truncated to `query.limit`.
    pub fn screen(
        &self,
        query: &ScreenQuery,
        policy: CachePolicy,
    ) -> Result<Fetched<Vec<Quote>>, IdxError> {
        let idx = self.idx;
        let ScreenQuery { filter, limit } = *query;
        let scope = ScreenerScope {
            universe: filter.universe(),
            limit: (!filter.needs_full_list()).then_some(limit),
            with_dividend_yield: filter == ScreenFilter::HighDividend,
        };
        let bucket = idx.bucket("screen-v2");
        let universe = match scope.universe {
            ScreenerUniverse::List(list) => list,
            ScreenerUniverse::EveryListedStock => "every-listed-stock",
        };
        let key = match scope.limit {
            Some(limit) => format!("{universe}:{limit}"),
            None => format!("{universe}:all"),
        };
        let screener = idx.provider.screener_provider("screen")?;
        let mut fetched = cached_fetch(
            &idx.cache,
            CacheSpec {
                bucket: &bucket,
                key: &key,
                ttl_secs: idx.config.quote_ttl,
                stale_fallback: StaleFallback::LIVE_SESSION,
                subject: "screen",
                source: idx.provider.kind().as_str(),
            },
            policy,
            || screener.screener(&scope),
            Ok,
        )?;
        let now = Utc::now();
        let session = quote_session(now);
        for quote in &mut fetched.data {
            mark_behind_session(quote, session);
        }
        fetched.data.retain(|quote| filter.admits(quote));
        if filter == ScreenFilter::LargeCap
            && let Some(notice) = keep_market_caps_in_currency(&mut fetched.data, "IDR")
        {
            crate::runtime::warn(notice);
        }
        if let Some(notice) = empty_screen_notice(filter, &fetched.data) {
            crate::runtime::warn(notice);
        }
        rank_screener_quotes(&mut fetched.data, filter, now);
        fetched.data.truncate(limit);
        if let Some(notice) = stale_screen_notice(filter, &fetched.data, now) {
            crate::runtime::warn(notice);
        }
        Ok(fetched)
    }
}

fn catch_up_from(
    lagging: Fetched<Quote>,
    session: NaiveDate,
    fallback: impl FnOnce() -> Result<Fetched<Quote>, IdxError>,
) -> Fetched<Quote> {
    if !lagging.data.behind_session || lagging.data.halt.is_some() {
        return lagging;
    }
    match fallback() {
        Ok(mut candidate) => {
            mark_behind_session(&mut candidate.data, session);
            if catches_up(&lagging.data, &candidate.data) {
                fill_missing_metadata(&mut candidate.data, &lagging.data);
                candidate
            } else {
                lagging
            }
        }
        Err(_) => lagging,
    }
}

fn fill_missing_metadata(quote: &mut Quote, fallback: &Quote) {
    if quote.market_cap.is_none() {
        quote.market_cap = fallback.market_cap;
        if quote.market_cap_currency.is_none() {
            quote.market_cap_currency = fallback.market_cap_currency.clone();
        }
    }
    if quote.avg_volume.is_none() {
        quote.avg_volume = fallback.avg_volume;
    }
    if quote.dividend_yield_pct.is_none() {
        quote.dividend_yield_pct = fallback.dividend_yield_pct;
    }
    if quote.week52_high.is_none() {
        quote.week52_high = fallback.week52_high;
    }
    if quote.week52_low.is_none() {
        quote.week52_low = fallback.week52_low;
    }
}

fn catches_up(lagging: &Quote, candidate: &Quote) -> bool {
    !candidate.behind_session && candidate.as_of.is_some() && candidate.as_of > lagging.as_of
}

fn stale_screen_notice(
    filter: ScreenFilter,
    quotes: &[Quote],
    now: DateTime<Utc>,
) -> Option<String> {
    if quotes.is_empty() || !quotes.iter().all(|q| q.last_traded_over_a_week_before(now)) {
        return None;
    }
    let newest = quotes.iter().filter_map(|q| q.as_of).max()?;
    Some(format!(
        "every stock in the {filter} screen last traded over a week ago (the newest quote is \
         from {}): MSN's list is out of date, so these rows do not reflect the market now",
        newest.with_timezone(&idx_offset()).date_naive()
    ))
}

fn empty_screen_notice(filter: ScreenFilter, quotes: &[Quote]) -> Option<&'static str> {
    (filter == ScreenFilter::LowPe && quotes.is_empty())
        .then_some("MSN's low-pe list currently has no IDX entries")
}

const SESSION_OPEN: NaiveTime = NaiveTime::from_hms_opt(9, 0, 0).expect("valid time");
/// When IDX's post-trading session ends, in WIB; MSN stamps a day's closing
/// quote with this time.
const SESSION_END: NaiveTime = NaiveTime::from_hms_opt(16, 15, 0).expect("valid time");

fn session_as_of(now: DateTime<Utc>, cutoff: NaiveTime) -> NaiveDate {
    let now = now.with_timezone(&idx_offset());
    let mut day = now.date_naive();
    if now.time() < cutoff {
        day -= Duration::days(1);
    }
    while matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
        day -= Duration::days(1);
    }
    day
}

/// The latest weekday whose IDX session has ended by `now`. Exchange holidays
/// are not known offline, so on a weekday holiday this is the holiday itself.
pub(crate) fn latest_session(now: DateTime<Utc>) -> NaiveDate {
    session_as_of(now, SESSION_END)
}

pub(crate) fn quote_session(now: DateTime<Utc>) -> NaiveDate {
    session_as_of(now, SESSION_OPEN)
}

pub(crate) fn on_idx_clock(resolved: &str) -> bool {
    resolved.ends_with(".JK") || resolved.starts_with(IDX_INDEX_PREFIX)
}

const IDX_INDEX_PREFIX: &str = "^JK";

pub(crate) fn mark_unclosed_bars(
    resolved: &str,
    bars: Vec<Ohlc>,
    interval: &Interval,
    now: DateTime<Utc>,
) -> Vec<Ohlc> {
    if on_idx_clock(resolved) {
        mark_partial(bars, interval, latest_session(now))
    } else {
        bars
    }
}

fn mark_partial(mut bars: Vec<Ohlc>, interval: &Interval, session: NaiveDate) -> Vec<Ohlc> {
    for bar in &mut bars {
        bar.partial = interval.last_weekday_of_period(bar.date) > session;
    }
    bars
}

fn mark_behind_session(quote: &mut Quote, session: NaiveDate) {
    let last_trade_is_behind = quote.as_of.is_some_and(|as_of| {
        is_behind_session(as_of.with_timezone(&idx_offset()).date_naive(), session)
    });
    quote.behind_session = last_trade_is_behind || quote.halt.is_some();
}

fn mark_intraday_session(day: &mut Intraday, session: NaiveDate) {
    mark_behind_session(&mut day.quote, session);
    if day.points.is_empty() && day.quote.as_of.is_none() {
        day.quote.behind_session = true;
    }
}

pub(crate) fn is_behind_session(last_trade: NaiveDate, session: NaiveDate) -> bool {
    last_trade < session
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenQuery {
    pub filter: ScreenFilter,
    pub limit: usize,
}

pub const AT_52W_HIGH_MIN_POSITION: f64 = 0.95;
pub const AT_52W_LOW_MAX_POSITION: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenFilter {
    TopPerformers,
    WorstPerformers,
    HighDividend,
    LowPe,
    Week52High,
    Week52Low,
    HighVolume,
    LargeCap,
}

impl ScreenFilter {
    pub const ALL: [Self; 8] = [
        Self::TopPerformers,
        Self::WorstPerformers,
        Self::HighDividend,
        Self::LowPe,
        Self::Week52High,
        Self::Week52Low,
        Self::HighVolume,
        Self::LargeCap,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopPerformers => "top-performers",
            Self::WorstPerformers => "worst-performers",
            Self::HighDividend => "high-dividend",
            Self::LowPe => "low-pe",
            Self::Week52High => "52w-high",
            Self::Week52Low => "52w-low",
            Self::HighVolume => "high-volume",
            Self::LargeCap => "large-cap",
        }
    }

    fn universe(self) -> ScreenerUniverse {
        match self {
            Self::TopPerformers => ScreenerUniverse::List("st_list_topperfs"),
            Self::WorstPerformers => ScreenerUniverse::List("st_list_poorperfs"),
            Self::HighDividend => ScreenerUniverse::List("st_list_highdividend"),
            Self::LowPe => ScreenerUniverse::List("st_list_lowpe"),
            Self::Week52High | Self::Week52Low | Self::HighVolume | Self::LargeCap => {
                ScreenerUniverse::EveryListedStock
            }
        }
    }

    fn admits(self, quote: &Quote) -> bool {
        match self {
            Self::Week52High => quote
                .week52_position
                .is_some_and(|position| position >= AT_52W_HIGH_MIN_POSITION),
            Self::Week52Low => quote
                .week52_position
                .is_some_and(|position| position <= AT_52W_LOW_MAX_POSITION),
            _ => true,
        }
    }

    /// Filters ranked locally need every candidate before `limit` applies.
    fn needs_full_list(self) -> bool {
        self != Self::LowPe
    }
}

impl fmt::Display for ScreenFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScreenFilter {
    type Err = IdxError;

    fn from_str(value: &str) -> Result<Self, IdxError> {
        Self::ALL
            .into_iter()
            .find(|filter| filter.as_str() == value)
            .ok_or_else(|| {
                let names: Vec<_> = Self::ALL.iter().map(|f| f.as_str()).collect();
                IdxError::InvalidInput(format!(
                    "invalid screener filter '{value}' (expected one of: {})",
                    names.join(", ")
                ))
            })
    }
}

fn keep_market_caps_in_currency(quotes: &mut Vec<Quote>, currency: &str) -> Option<String> {
    let screened = quotes.len();
    let mut left_out = std::collections::BTreeSet::new();
    quotes.retain(|quote| {
        let unit = quote.market_cap_currency_or_idr();
        let comparable = quote.market_cap.is_none() || unit == currency;
        if !comparable {
            left_out.insert(unit.to_string());
        }
        comparable
    });
    let dropped = screened - quotes.len();
    (dropped > 0).then(|| {
        let currencies: Vec<_> = left_out.into_iter().collect();
        format!(
            "large-cap leaves out {dropped} of {screened} stocks whose market cap MSN states in a \
             currency other than {currency} ({}): MSN gives no exchange rate to compare them",
            currencies.join(", ")
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Recency {
    Current,
    BehindSession,
    OverAWeekOld,
}

impl Recency {
    fn of(quote: &Quote, now: DateTime<Utc>) -> Self {
        if quote.last_traded_over_a_week_before(now) {
            Self::OverAWeekOld
        } else if quote.behind_session {
            Self::BehindSession
        } else {
            Self::Current
        }
    }
}

fn rank_screener_quotes(quotes: &mut [Quote], filter: ScreenFilter, now: DateTime<Utc>) {
    sort_screener_quotes(quotes, filter);
    quotes.sort_by_key(|quote| Recency::of(quote, now));
}

fn sort_screener_quotes(quotes: &mut [Quote], filter: ScreenFilter) {
    match filter {
        ScreenFilter::TopPerformers => {
            quotes.sort_by(|a, b| {
                let pa = a.change_pct.unwrap_or(f64::MIN);
                let pb = b.change_pct.unwrap_or(f64::MIN);
                pb.partial_cmp(&pa).unwrap_or(Ordering::Equal)
            });
        }
        ScreenFilter::WorstPerformers => {
            quotes.sort_by(|a, b| {
                let pa = a.change_pct.unwrap_or(f64::MAX);
                let pb = b.change_pct.unwrap_or(f64::MAX);
                pa.partial_cmp(&pb).unwrap_or(Ordering::Equal)
            });
        }
        ScreenFilter::Week52High => {
            quotes.sort_by(|a, b| {
                let pa = a.week52_position.unwrap_or(f64::MIN);
                let pb = b.week52_position.unwrap_or(f64::MIN);
                pb.partial_cmp(&pa).unwrap_or(Ordering::Equal)
            });
        }
        ScreenFilter::Week52Low => {
            quotes.sort_by(|a, b| {
                let pa = a.week52_position.unwrap_or(f64::MAX);
                let pb = b.week52_position.unwrap_or(f64::MAX);
                pa.partial_cmp(&pb).unwrap_or(Ordering::Equal)
            });
        }
        ScreenFilter::HighVolume => {
            quotes.sort_by_key(|quote| std::cmp::Reverse(quote.volume));
        }
        ScreenFilter::LargeCap => {
            quotes.sort_by_key(|quote| std::cmp::Reverse(quote.market_cap.unwrap_or(0)));
        }
        ScreenFilter::HighDividend => {
            quotes.sort_by(|a, b| {
                let ya = a.dividend_yield_pct.unwrap_or(f64::MIN);
                let yb = b.dividend_yield_pct.unwrap_or(f64::MIN);
                yb.partial_cmp(&ya).unwrap_or(Ordering::Equal)
            });
        }
        ScreenFilter::LowPe => {}
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn only_an_empty_low_pe_screen_blames_msn_list() {
        assert_eq!(
            empty_screen_notice(ScreenFilter::LowPe, &[]),
            Some("MSN's low-pe list currently has no IDX entries"),
            "on 2026-12-08 MSN's low-pe list held no IDX stock and 60 US ones, and no P/E range \
             key was found for its screener"
        );
        for filter in ScreenFilter::ALL {
            if filter != ScreenFilter::LowPe {
                assert_eq!(empty_screen_notice(filter, &[]), None, "{filter}");
            }
        }
        assert_eq!(
            empty_screen_notice(ScreenFilter::LowPe, &[sample_quote("BBCA.JK", None)]),
            None
        );
    }

    #[test]
    fn only_idx_stocks_and_idx_indices_run_on_the_idx_clock() {
        for symbol in ["BBCA.JK", "^JKSE", "^JKLQ45"] {
            assert!(on_idx_clock(symbol), "{symbol}");
        }
        for symbol in ["^GSPC", "^N225", "D05.SI", "AAPL"] {
            assert!(!on_idx_clock(symbol), "{symbol}");
        }
    }

    use super::{
        AT_52W_HIGH_MIN_POSITION, AT_52W_LOW_MAX_POSITION, ScreenFilter, empty_screen_notice,
        latest_session, mark_behind_session, mark_intraday_session, on_idx_clock, quote_session,
        rank_screener_quotes, sort_screener_quotes,
    };
    use crate::api::types::{Price, Quote};
    use crate::error::IdxError;

    /// Only an index asked of MSN changes provider.
    #[test]
    fn an_index_asked_of_msn_goes_to_yahoo() {
        use super::quote_route;
        use crate::config::ProviderKind::{Msn, Stockbit, Yahoo};
        assert_eq!(quote_route(Msn, "^JKSE"), Yahoo);
        assert_eq!(quote_route(Msn, "BBCA.JK"), Msn);
        assert_eq!(quote_route(Stockbit, "^JKSE"), Stockbit);
        assert_eq!(quote_route(Yahoo, "^JKSE"), Yahoo);
    }

    fn sample_quote(symbol: &str, change_pct: Option<f64>) -> Quote {
        Quote {
            symbol: symbol.into(),
            price: Price::whole(100),
            change: None,
            change_pct,
            volume: None,
            market_cap: None,
            week52_high: None,
            week52_low: None,
            week52_position: None,
            range_signal: None,
            prev_close: None,
            avg_volume: None,
            as_of: None,
            behind_session: false,
            bid: None,
            offer: None,
            market_status: None,
            halt: None,
            session_note: None,
            dividend_yield_pct: None,
            currency: None,
            market_cap_currency: None,
        }
    }

    fn wib(raw: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(&format!("{raw}+07:00"))
            .unwrap()
            .to_utc()
    }

    fn day(raw: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn latest_session_is_the_last_weekday_past_the_post_trading_close() {
        for (now, session) in [
            ("2026-10-16T16:53:00", "2026-10-16"),
            ("2026-10-16T16:15:00", "2026-10-16"),
            ("2026-10-16T16:14:59", "2026-10-15"),
            ("2026-10-16T00:30:00", "2026-10-15"),
            ("2026-10-17T12:00:00", "2026-10-16"),
            ("2026-10-18T23:59:59", "2026-10-16"),
            ("2026-10-19T10:00:00", "2026-10-16"),
            ("2026-10-19T16:15:00", "2026-10-19"),
        ] {
            assert_eq!(
                latest_session(wib(now)),
                day(session),
                "now {now} (2026-10-16 is a Friday)"
            );
        }
    }

    #[test]
    fn a_bar_is_partial_until_the_last_session_of_its_period_closes() {
        use super::mark_partial;
        use crate::api::types::{Interval, Ohlc};
        let bar = |date: &str| Ohlc {
            date: day(date),
            open: Price::whole(1),
            high: Price::whole(1),
            low: Price::whole(1),
            close: Price::whole(1),
            volume: 1,
            partial: false,
        };
        for (interval, date, now, partial) in [
            (Interval::Week, "2026-11-30", "2026-12-03T17:00:00", true),
            (Interval::Week, "2026-11-30", "2026-12-04T16:14:59", true),
            (Interval::Week, "2026-11-30", "2026-12-04T16:15:00", false),
            (Interval::Week, "2026-11-30", "2026-12-05T09:00:00", false),
            (Interval::Week, "2026-11-23", "2026-12-03T17:00:00", false),
            (Interval::Month, "2026-12-01", "2026-12-03T17:00:00", true),
            (Interval::Month, "2026-11-01", "2026-12-01T09:00:00", false),
            (Interval::Month, "2027-01-01", "2027-01-29T16:15:00", false),
            (Interval::Month, "2027-01-01", "2027-01-29T16:00:00", true),
            (Interval::Day, "2026-12-03", "2026-12-03T10:00:00", true),
            (Interval::Day, "2026-12-03", "2026-12-03T16:15:00", false),
        ] {
            let marked = mark_partial(vec![bar(date)], &interval, latest_session(wib(now)));
            assert_eq!(
                marked[0].partial, partial,
                "{interval:?} bar of {date} at {now} WIB (2026-12-04 and 2027-01-29 are Fridays)"
            );
        }
    }

    #[test]
    fn quote_session_advances_at_market_open() {
        for (now, session) in [
            ("2026-12-07T08:59:59", "2026-12-04"),
            ("2026-12-07T09:00:00", "2026-12-07"),
            ("2026-12-07T11:06:00", "2026-12-07"),
            ("2026-12-07T16:15:00", "2026-12-07"),
            ("2026-12-05T12:00:00", "2026-12-04"),
            ("2026-12-06T23:59:59", "2026-12-04"),
        ] {
            assert_eq!(
                quote_session(wib(now)),
                day(session),
                "now {now} WIB (2026-12-04 is Friday, 2026-12-07 is Monday)"
            );
        }
        let mut friday_close = sample_quote("BBCA.JK", None);
        friday_close.as_of =
            Some(chrono::DateTime::parse_from_rfc3339("2026-12-04T16:15:00+07:00").unwrap());
        mark_behind_session(&mut friday_close, quote_session(wib("2026-12-07T11:06:00")));
        assert!(
            friday_close.behind_session,
            "Friday's close is behind once Monday's IDX session is open"
        );
        mark_behind_session(&mut friday_close, quote_session(wib("2026-12-07T08:59:00")));
        assert!(
            !friday_close.behind_session,
            "Friday's close is still current before Monday's session opens"
        );
    }

    #[test]
    fn quote_from_before_the_latest_session_is_behind_it() {
        let session = latest_session(wib("2026-10-16T16:53:00"));
        for (as_of, behind) in [
            (Some("2026-10-15T16:15:00+07:00"), true),
            (Some("2026-10-16T16:15:00+07:00"), false),
            (Some("2026-10-16T09:15:00Z"), false),
            (Some("2026-10-15T17:30:00Z"), false),
            (Some("2025-02-17T16:14:58+07:00"), true),
            (None, false),
        ] {
            let mut quote = sample_quote("BBCA.JK", None);
            quote.as_of = as_of.map(|t| chrono::DateTime::parse_from_rfc3339(t).unwrap());
            mark_behind_session(&mut quote, session);
            assert_eq!(
                quote.behind_session, behind,
                "as_of {as_of:?} (issue #50: at 16:53 WIB on the 16th, MSN still served the 15th)"
            );
        }
    }

    #[test]
    fn a_suspended_or_delisted_page_with_no_last_trade_time_is_behind_the_session() {
        let session = latest_session(wib("2026-12-04T17:00:00"));
        for (symbol, html) in [
            (
                "MABA.JK",
                include_str!("../tests/fixtures/stockbit_symbol_maba.html"),
            ),
            (
                "MYRX.JK",
                include_str!("../tests/fixtures/stockbit_symbol_myrx.html"),
            ),
        ] {
            let day = crate::api::stockbit::parse_symbol_page(symbol, html).unwrap();
            assert!(day.points.is_empty(), "{symbol}");
            assert!(day.quote.as_of.is_none(), "{symbol}");
            let mut quote = day.quote;
            mark_behind_session(&mut quote, session);
            assert!(
                quote.behind_session,
                "{symbol} is halted and has no last-trade time, so the price is not the latest session (issue #107)"
            );
        }
    }

    #[test]
    fn an_empty_chart_with_no_timestamp_is_behind_even_without_a_halt() {
        let mut day = crate::api::stockbit::parse_symbol_page(
            "MABA.JK",
            include_str!("../tests/fixtures/stockbit_symbol_maba.html"),
        )
        .unwrap();
        day.quote.halt = None;
        day.quote.session_note = None;
        mark_intraday_session(&mut day, latest_session(wib("2026-12-04T17:00:00")));
        assert!(
            day.quote.behind_session,
            "an intraday with no trades and no last-trade time is not the latest session (issue #107)"
        );
    }

    #[test]
    fn a_chart_of_an_untraded_session_is_not_behind_just_because_the_timestamp_is_missing() {
        let page = include_str!("../tests/fixtures/stockbit_symbol_bbca.html")
            .replace(r#""volume":"286928500""#, r#""volume":"0""#);
        let mut day = crate::api::stockbit::parse_symbol_page("BBCA.JK", &page).unwrap();
        assert!(!day.points.is_empty());
        assert_eq!(
            day.quote.session_note.as_deref(),
            Some("no trades this session")
        );
        mark_intraday_session(&mut day, latest_session(wib("2026-10-22T17:00:00")));
        assert!(
            !day.quote.behind_session,
            "no trades yet this session still quotes the latest close"
        );
    }

    #[test]
    fn sort_screener_top_performers_descending() {
        let mut quotes = vec![
            sample_quote("A", Some(1.0)),
            sample_quote("B", Some(5.0)),
            sample_quote("C", Some(3.0)),
        ];
        sort_screener_quotes(&mut quotes, ScreenFilter::TopPerformers);
        let pcts: Vec<f64> = quotes.iter().filter_map(|q| q.change_pct).collect();
        assert_eq!(pcts, vec![5.0, 3.0, 1.0]);
    }

    #[test]
    fn week52_screens_admit_only_rows_at_the_extreme_of_their_range() {
        let at = |position: Option<f64>| Quote {
            week52_position: position,
            ..sample_quote("A", None)
        };
        for (filter, admitted, refused) in [
            (
                ScreenFilter::Week52High,
                [AT_52W_HIGH_MIN_POSITION, 1.0],
                [0.949, 0.43],
            ),
            (
                ScreenFilter::Week52Low,
                [0.0, AT_52W_LOW_MAX_POSITION],
                [0.051, 0.43],
            ),
        ] {
            for position in admitted {
                assert!(filter.admits(&at(Some(position))), "{filter} {position}");
            }
            for position in refused {
                assert!(!filter.admits(&at(Some(position))), "{filter} {position}");
            }
            assert!(
                !filter.admits(&at(None)),
                "{filter}: a stock with no 52-week range is at neither end of it"
            );
        }
        assert!(ScreenFilter::LargeCap.admits(&at(None)));
    }

    #[test]
    fn high_dividend_ranks_by_yield_with_unknown_yield_last() {
        let paying = |symbol: &str, dividend_yield_pct: Option<f64>| Quote {
            dividend_yield_pct,
            ..sample_quote(symbol, None)
        };
        let mut quotes = vec![
            paying("WIIM", Some(6.6)),
            paying("NONE", None),
            paying("PSAB", Some(36.6)),
            paying("TOTL", Some(12.9)),
        ];
        rank_screener_quotes(
            &mut quotes,
            ScreenFilter::HighDividend,
            wib("2026-12-08T09:26:00"),
        );
        let symbols: Vec<_> = quotes.iter().map(|q| q.symbol.as_str()).collect();
        assert_eq!(symbols, ["PSAB", "TOTL", "WIIM", "NONE"]);
    }

    #[test]
    fn rows_behind_the_session_rank_after_every_current_row() {
        let row = |symbol: &str, market_cap: u64, behind_session: bool| Quote {
            market_cap: Some(market_cap),
            behind_session,
            ..sample_quote(symbol, None)
        };
        let mut quotes = vec![
            row("MPRO", 113, true),
            row("BBCA", 753, false),
            row("SRAJ", 128, false),
            row("MORA", 47, true),
            row("BUMI", 54, false),
        ];
        rank_screener_quotes(
            &mut quotes,
            ScreenFilter::LargeCap,
            wib("2026-12-08T09:26:00"),
        );
        let symbols: Vec<_> = quotes.iter().map(|q| q.symbol.as_str()).collect();
        assert_eq!(
            symbols,
            ["BBCA", "SRAJ", "BUMI", "MPRO", "MORA"],
            "a quote MSN has not updated since an earlier session must not outrank a current one"
        );
    }

    #[test]
    fn a_row_over_a_week_old_ranks_after_rows_one_session_behind() {
        let now = wib("2026-12-08T09:26:00");
        let session = quote_session(now);
        let row = |symbol: &str, change_pct: f64, as_of: &str| {
            let mut quote = Quote {
                as_of: Some(
                    chrono::DateTime::parse_from_rfc3339(&format!("{as_of}T16:15:00+07:00"))
                        .unwrap(),
                ),
                ..sample_quote(symbol, Some(change_pct))
            };
            mark_behind_session(&mut quote, session);
            quote
        };
        let mut quotes = vec![
            row("TRUK", 19.9, "2026-10-21"),
            row("BUMI", 1.0, "2026-12-07"),
            row("ADRO", 0.5, "2026-12-08"),
            row("BBRI", 3.5, "2026-12-07"),
            row("SLOW", 25.0, "2026-12-01"),
        ];
        assert!(
            quotes
                .iter()
                .filter(|q| q.symbol != "ADRO")
                .all(|q| q.behind_session),
            "during Tuesday's session every row but ADRO is behind it"
        );
        rank_screener_quotes(&mut quotes, ScreenFilter::TopPerformers, now);
        let symbols: Vec<_> = quotes.iter().map(|q| q.symbol.as_str()).collect();
        assert_eq!(
            symbols,
            ["ADRO", "SLOW", "BBRI", "BUMI", "TRUK"],
            "TRUK's +19.9% from seven weeks ago must not outrank yesterday's +1% (issue #6); \
             SLOW, from last Tuesday's close, is under seven days old"
        );

        rank_screener_quotes(&mut quotes, ScreenFilter::WorstPerformers, now);
        assert_eq!(quotes.last().map(|q| q.symbol.as_str()), Some("TRUK"));
    }

    #[test]
    fn a_screen_whose_every_row_is_over_a_week_old_is_flagged() {
        use super::stale_screen_notice;
        let now = wib("2026-12-08T09:26:00");
        let row = |symbol: &str, as_of: Option<&str>| Quote {
            as_of: as_of.map(|as_of| {
                chrono::DateTime::parse_from_rfc3339(&format!("{as_of}T16:15:00+07:00")).unwrap()
            }),
            ..sample_quote(symbol, None)
        };

        let notice = stale_screen_notice(
            ScreenFilter::Week52High,
            &[
                row("TRUK", Some("2026-10-21")),
                row("SLOW", Some("2026-11-30")),
            ],
            now,
        )
        .expect("both rows are over a week old");
        assert!(
            notice.contains("52w-high") && notice.contains("2026-11-30"),
            "{notice}"
        );

        for quiet in [
            vec![],
            vec![
                row("TRUK", Some("2026-10-21")),
                row("SLOW", Some("2026-12-01")),
            ],
            vec![row("TRUK", Some("2026-10-21")), row("HALT", None)],
        ] {
            assert_eq!(
                stale_screen_notice(ScreenFilter::Week52High, &quiet, now),
                None,
                "one row under a week old, or one with no trade time, is not all stale: {quiet:?}"
            );
        }
    }

    #[test]
    fn large_cap_compares_market_caps_only_in_the_region_currency() {
        use super::keep_market_caps_in_currency;
        let row = |symbol: &str, market_cap: u64, market_cap_currency: Option<&str>| Quote {
            market_cap: Some(market_cap),
            currency: Some("USD".into()),
            market_cap_currency: market_cap_currency.map(str::to_string),
            ..sample_quote(symbol, None)
        };
        let mut quotes = vec![
            row("LTM", 13_654_250_000_000, Some("CLP")),
            row("AAPL", 5_040_486_633_000, None),
            row("RY", 371_802_800_000, Some("CAD")),
            row("NVDA", 3_628_737_000_000, None),
            Quote {
                currency: Some("USD".into()),
                ..sample_quote("SUZ", None)
            },
        ];
        let notice = keep_market_caps_in_currency(&mut quotes, "USD").expect("a notice");
        rank_screener_quotes(
            &mut quotes,
            ScreenFilter::LargeCap,
            wib("2026-12-08T09:26:00"),
        );
        let symbols: Vec<_> = quotes.iter().map(|q| q.symbol.as_str()).collect();
        assert_eq!(
            symbols,
            ["AAPL", "NVDA", "SUZ"],
            "a market cap in pesos must not outrank one in dollars"
        );
        assert!(notice.contains("2 of 5"), "{notice}");
        assert!(notice.contains("(CAD, CLP)"), "{notice}");

        let mut idx = vec![
            Quote {
                market_cap: Some(753),
                ..sample_quote("BBCA", None)
            },
            sample_quote("NONE", None),
        ];
        assert_eq!(keep_market_caps_in_currency(&mut idx, "IDR"), None);
        assert_eq!(idx.len(), 2);
    }

    #[test]
    fn sort_screener_worst_performers_ascending() {
        let mut quotes = vec![
            sample_quote("A", Some(1.0)),
            sample_quote("B", Some(-5.0)),
            sample_quote("C", Some(-2.0)),
        ];
        sort_screener_quotes(&mut quotes, ScreenFilter::WorstPerformers);
        let pcts: Vec<f64> = quotes.iter().filter_map(|q| q.change_pct).collect();
        assert_eq!(pcts, vec![-5.0, -2.0, 1.0]);
    }

    #[test]
    fn sort_screener_puts_unknown_change_last_both_ways() {
        let mut quotes = vec![
            sample_quote("U", None),
            sample_quote("A", Some(1.0)),
            sample_quote("B", Some(-5.0)),
        ];
        sort_screener_quotes(&mut quotes, ScreenFilter::WorstPerformers);
        assert_eq!(quotes.last().unwrap().symbol, "U");
        sort_screener_quotes(&mut quotes, ScreenFilter::TopPerformers);
        assert_eq!(quotes.last().unwrap().symbol, "U");
    }

    #[test]
    fn invalid_screener_filter_returns_error() {
        let err = "bogus"
            .parse::<ScreenFilter>()
            .expect_err("invalid filter should fail");
        assert!(matches!(err, IdxError::InvalidInput(_)));
        assert!(err.to_string().contains("invalid screener filter"));
    }

    #[test]
    fn screen_names_round_trip() {
        for filter in ScreenFilter::ALL {
            assert_eq!(filter.as_str().parse::<ScreenFilter>().unwrap(), filter);
        }
    }

    #[test]
    fn lagging_msn_quote_catches_up_from_fresher_yahoo_quote() {
        use std::cell::Cell;

        use super::catch_up_from;
        use crate::api::types::Halt;
        use crate::client::Fetched;

        let session = day("2026-12-10");
        let make = |source: &'static str, price: i64, as_of: &str, behind: bool| Fetched {
            data: Quote {
                price: Price::whole(price),
                as_of: Some(wib(as_of).into()),
                behind_session: behind,
                ..sample_quote("BBCA.JK", Some(1.0))
            },
            source,
            fetched_at: chrono::Utc::now(),
            stale: false,
        };

        let mut lagging = make("msn", 5875, "2026-12-09T16:00:00", true);
        lagging.data.market_cap = Some(739_000_000_000_000);
        lagging.data.market_cap_currency = Some("IDR".into());
        lagging.data.avg_volume = Some(82_000_000);
        lagging.data.dividend_yield_pct = Some(3.8);
        let fresher = make("yahoo", 5950, "2026-12-10T11:30:00", false);
        let got = catch_up_from(lagging, session, || Ok(fresher));
        assert_eq!(got.source, "yahoo");
        assert!(!got.data.behind_session);
        assert_eq!(got.data.price, Price::whole(5950));
        assert_eq!(got.data.market_cap, Some(739_000_000_000_000));
        assert_eq!(got.data.market_cap_currency.as_deref(), Some("IDR"));
        assert_eq!(got.data.avg_volume, Some(82_000_000));
        assert_eq!(got.data.dividend_yield_pct, Some(3.8));

        let holiday_msn = make("msn", 5875, "2026-12-09T16:00:00", true);
        let holiday_yahoo = make("yahoo", 5875, "2026-12-09T16:00:00", false);
        let kept = catch_up_from(holiday_msn, session, || Ok(holiday_yahoo));
        assert_eq!(kept.source, "msn");
        assert!(kept.data.behind_session);

        let err_msn = make("msn", 5875, "2026-12-09T16:00:00", true);
        let kept_on_err = catch_up_from(err_msn, session, || Err(IdxError::RateLimited));
        assert_eq!(kept_on_err.source, "msn");

        let called = Cell::new(false);
        let current = make("msn", 5950, "2026-12-10T11:30:00", false);
        let untouched = catch_up_from(current, session, || {
            called.set(true);
            Err(IdxError::RateLimited)
        });
        assert!(!called.get());
        assert_eq!(untouched.source, "msn");

        let mut halted = make("msn", 5875, "2026-12-09T16:00:00", true);
        halted.data.halt = Some(Halt::Suspended);
        let kept_halted = catch_up_from(halted, session, || {
            called.set(true);
            Ok(make("yahoo", 5950, "2026-12-10T11:30:00", false))
        });
        assert!(!called.get());
        assert_eq!(kept_halted.source, "msn");
    }
}
