use chrono::{DateTime, Datelike, Days, FixedOffset, Months, NaiveDate, Weekday};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

/// Snapshot quote data normalized from Yahoo Finance `/v8/finance/chart` response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    /// Trading symbol as returned by Yahoo `chart.result[0].meta.symbol`.
    pub symbol: String,
    /// Last traded regular market price in IDR (whole Rupiah), mapped from
    /// `chart.result[0].meta.regularMarketPrice` and rounded to nearest integer.
    #[serde(deserialize_with = "de_i64_from_number")]
    pub price: i64,
    /// Absolute day change in IDR (whole Rupiah), computed as
    /// `regularMarketPrice - previousClose` using rounded integer prices.
    /// `None` when the provider gives neither a previous close nor a change.
    #[serde(default, deserialize_with = "de_opt_i64_from_number")]
    pub change: Option<i64>,
    /// Percentage day change as decimal percent (`0-100` scale), computed from
    /// Yahoo `regularMarketPrice` and `previousClose` raw floats.
    /// `None` when the provider does not report it (never a fake `0.0`).
    #[serde(default)]
    pub change_pct: Option<f64>,
    /// Traded regular market volume (shares), from `regularMarketVolume`.
    /// `None` when the provider does not report it (never a fake `0`).
    #[serde(default, deserialize_with = "de_opt_u64_from_number")]
    pub volume: Option<u64>,
    /// Company market capitalization in IDR, from `marketCap`.
    #[serde(default, deserialize_with = "de_opt_u64_from_number")]
    pub market_cap: Option<u64>,
    /// 52-week high in IDR (whole Rupiah), from `fiftyTwoWeekHigh` rounded.
    #[serde(default, deserialize_with = "de_opt_i64_from_number")]
    pub week52_high: Option<i64>,
    /// 52-week low in IDR (whole Rupiah), from `fiftyTwoWeekLow` rounded.
    #[serde(default, deserialize_with = "de_opt_i64_from_number")]
    pub week52_low: Option<i64>,
    /// Relative position within 52-week range (`0.0..=1.0`), computed from raw
    /// Yahoo `fiftyTwoWeekLow` and `fiftyTwoWeekHigh`.
    pub week52_position: Option<f64>,
    /// Coarse 52-week range bucket derived from `week52_position`.
    pub range_signal: Option<String>,
    /// Previous close in IDR (whole Rupiah), from
    /// `previousClose` or `chartPreviousClose`, rounded.
    #[serde(default, deserialize_with = "de_opt_i64_from_number")]
    pub prev_close: Option<i64>,
    /// Average daily volume for the last 3 months (shares), from
    /// `averageDailyVolume3Month`.
    pub avg_volume: Option<u64>,
    /// Time of the last trade in WIB (UTC+7), from MSN `timeLastTraded` or
    /// Yahoo `regularMarketTime`. `None` when the provider does not say.
    /// Suspended stocks can carry a last trade months in the past.
    #[serde(default)]
    pub as_of: Option<DateTime<FixedOffset>>,
    /// True when `as_of` is before the latest IDX session that has ended: the
    /// provider has not caught up yet (MSN can lag hours after the close), the
    /// stock did not trade, or the day was an exchange holiday. False when
    /// `as_of` is unknown and for non-IDX symbols and regions. Set when the
    /// quote is returned, not when it is cached.
    #[serde(default)]
    pub behind_session: bool,
    /// Best bid in IDR (whole Rupiah). Stockbit only, and only while its
    /// market status is `open`: outside trading it is the closing book, not
    /// a live one. Absent from JSON when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bid: Option<i64>,
    /// Best offer in IDR (whole Rupiah), gated like `bid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<i64>,
    /// Stockbit's market state as its public page words it: `open` while
    /// the regular market trades, `close` otherwise (also the lunch break
    /// and auctions). A logged-in quote maps its session state to the same
    /// two words. Absent for other providers, or when the state is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_status: Option<String>,
    /// What the provider says about this symbol's session: suspended,
    /// delisted, or no trades. Never inferred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dividend_yield_pct: Option<f64>,
}

/// One price of today's session, minute by minute (Stockbit's chart).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntradayPoint {
    /// The minute, in WIB.
    pub time: DateTime<FixedOffset>,
    /// Last price at that minute in IDR; indices carry two decimals.
    pub price: f64,
}

/// The latest session of one IDX symbol: its quote and the price per minute.
/// Stockbit's public page carries no per-minute OHLC or volume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Intraday {
    pub quote: Quote,
    /// Oldest first; empty when the symbol did not trade (suspended,
    /// delisted, or no session yet), never an error.
    pub points: Vec<IntradayPoint>,
}

/// One price level of an order book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookLevel {
    /// Limit price in IDR (whole Rupiah).
    pub price: i64,
    /// Size resting at this price, in shares (1 lot = 100 shares).
    pub shares: u64,
    /// Orders queued at this price.
    pub orders: u64,
}

/// The order book of one IDX stock from the user's Stockbit session, with
/// the session's figures and foreign flow. Outside trading it is the book as
/// the market left it; `market_status` says which.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderBook {
    pub symbol: String,
    pub name: Option<String>,
    /// Last price in IDR (whole Rupiah).
    pub price: i64,
    pub change: Option<i64>,
    pub change_pct: Option<f64>,
    pub prev_close: Option<i64>,
    pub open: Option<i64>,
    pub high: Option<i64>,
    pub low: Option<i64>,
    /// Session volume in shares.
    pub volume: Option<u64>,
    /// Session value traded in IDR.
    pub value: Option<u64>,
    /// Trades in the session.
    pub frequency: Option<u64>,
    /// Foreign buy, sell and net value over the session, IDR; `None` while
    /// Stockbit marks them not current (in session they lag a day).
    pub foreign_buy: Option<i64>,
    pub foreign_sell: Option<i64>,
    pub foreign_net: Option<i64>,
    /// Best price first.
    pub bids: Vec<BookLevel>,
    /// Best price first.
    pub offers: Vec<BookLevel>,
    /// Stockbit's session state, verbatim (e.g. `STATE_NAME_SESSION_2`,
    /// `STATE_NAME_BREAK`, `STATE_NAME_MARKET_CLOSED`).
    pub market_status: Option<String>,
    /// Stockbit's listing status when it is not active (e.g. suspended).
    pub session_note: Option<String>,
}

/// OHLC candle data normalized from Yahoo Finance chart indicators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ohlc {
    /// Candle date (exchange-local day boundary from Yahoo timestamp).
    pub date: NaiveDate,
    /// Opening price in IDR (whole Rupiah), from `indicators.quote[0].open` rounded.
    #[serde(deserialize_with = "de_i64_from_number")]
    pub open: i64,
    /// Highest traded price in IDR (whole Rupiah), from `indicators.quote[0].high` rounded.
    #[serde(deserialize_with = "de_i64_from_number")]
    pub high: i64,
    /// Lowest traded price in IDR (whole Rupiah), from `indicators.quote[0].low` rounded.
    #[serde(deserialize_with = "de_i64_from_number")]
    pub low: i64,
    /// Closing price in IDR (whole Rupiah), from `indicators.quote[0].close` rounded.
    #[serde(deserialize_with = "de_i64_from_number")]
    pub close: i64,
    /// Traded volume (shares), from `indicators.quote[0].volume`.
    pub volume: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

/// Fundamental metrics normalized from Yahoo Finance `/v10/finance/quoteSummary`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Fundamentals {
    pub trailing_pe: Option<f64>,
    pub forward_pe: Option<f64>,
    pub price_to_book: Option<f64>,
    pub return_on_equity: Option<f64>,
    pub profit_margins: Option<f64>,
    pub return_on_assets: Option<f64>,
    pub revenue_growth: Option<f64>,
    pub earnings_growth: Option<f64>,
    pub debt_to_equity: Option<f64>,
    pub current_ratio: Option<f64>,
    pub enterprise_value: Option<i64>,
    pub ebitda: Option<i64>,
    pub market_cap: Option<u64>,
}

pub type Bar = Ohlc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyProfile {
    pub id: String,
    pub symbol: String,
    pub short_name: String,
    pub long_name: String,
    pub description: String,
    pub sector: String,
    pub industry: String,
    pub website: String,
    pub employees: i64,
    pub address: String,
    pub city: String,
    pub country: String,
    pub phone: String,
    pub officers: Vec<Officer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Officer {
    pub name: String,
    pub title: String,
    pub age: Option<i32>,
    pub year_born: Option<i32>,
    pub total_pay: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinancialStatements {
    pub instrument: InstrumentInfo,
    pub balance_sheet: Option<StatementSection>,
    pub cash_flow: Option<StatementSection>,
    pub income_statement: Option<StatementSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstrumentInfo {
    pub id: String,
    pub symbol: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatementSection {
    pub values: std::collections::BTreeMap<String, f64>,
    pub currency: String,
    pub report_date: String,
    pub end_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    BalanceSheet,
    CashFlow,
    Income,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementUnit {
    CurrencyAmount,
    CurrencyPerShare,
    Count,
    Percent,
    Ratio,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningsReport {
    #[serde(default)]
    pub symbol: String,
    pub eps_last_year: f64,
    pub revenue_last_year: f64,
    pub forecast: Vec<EarningsData>,
    pub history: Vec<EarningsData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningsData {
    pub eps_actual: Option<f64>,
    pub eps_forecast: Option<f64>,
    pub eps_surprise: Option<f64>,
    pub eps_surprise_pct: Option<f64>,
    pub revenue_actual: Option<f64>,
    pub revenue_forecast: Option<f64>,
    pub revenue_surprise: Option<f64>,
    pub earning_release_date: Option<String>,
    pub period_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentimentData {
    pub symbol: String,
    pub statistics: Vec<SentimentPeriod>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentimentPeriod {
    pub time_range: String,
    pub bullish: i32,
    pub bearish: i32,
    pub neutral: i32,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsightData {
    pub id: String,
    #[serde(default)]
    pub symbol: String,
    pub summary: String,
    pub highlights: Vec<String>,
    pub risks: Vec<String>,
    pub last_updated: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewsItem {
    pub id: String,
    #[serde(default)]
    pub symbol: String,
    pub title: String,
    pub url: String,
    pub description: String,
    pub provider: String,
    pub published_at: String,
    pub read_time_min: Option<i32>,
    /// Whether the item is about this company or general market news; the
    /// provider's feed for a stock can be mostly the latter.
    #[serde(default)]
    pub relevance: NewsRelevance,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewsRelevance {
    Company,
    #[default]
    Market,
}

impl NewsRelevance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::Market => "market",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum NumberLike {
    I64(i64),
    U64(u64),
    F64(f64),
}

fn de_i64_from_number<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = NumberLike::deserialize(deserializer)?;
    Ok(match value {
        NumberLike::I64(v) => v,
        NumberLike::U64(v) => i64::try_from(v).map_err(D::Error::custom)?,
        NumberLike::F64(v) => v.round() as i64,
    })
}

fn de_opt_i64_from_number<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<NumberLike>::deserialize(deserializer).and_then(|v| {
        v.map(|n| match n {
            NumberLike::I64(x) => Ok(x),
            NumberLike::U64(x) => i64::try_from(x).map_err(D::Error::custom),
            NumberLike::F64(x) => Ok(x.round() as i64),
        })
        .transpose()
    })
}

fn de_opt_u64_from_number<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<NumberLike>::deserialize(deserializer).and_then(|v| {
        v.map(|n| match n {
            NumberLike::I64(x) => u64::try_from(x).map_err(D::Error::custom),
            NumberLike::U64(x) => Ok(x),
            NumberLike::F64(x) => {
                if x.is_sign_negative() {
                    Err(D::Error::custom(
                        "negative value cannot be converted to u64",
                    ))
                } else {
                    Ok(x.round() as u64)
                }
            }
        })
        .transpose()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum Period {
    #[cfg_attr(feature = "clap", value(name = "1d"))]
    OneDay,
    #[cfg_attr(feature = "clap", value(name = "5d"))]
    FiveDays,
    #[cfg_attr(feature = "clap", value(name = "1mo"))]
    OneMonth,
    #[cfg_attr(feature = "clap", value(name = "3mo"))]
    ThreeMonths,
    #[cfg_attr(feature = "clap", value(name = "6mo"))]
    SixMonths,
    #[cfg_attr(feature = "clap", value(name = "1y"))]
    OneYear,
    #[cfg_attr(feature = "clap", value(name = "2y"))]
    TwoYears,
    #[cfg_attr(feature = "clap", value(name = "5y"))]
    FiveYears,
}

impl Period {
    pub const ALL: [Self; 8] = [
        Self::OneDay,
        Self::FiveDays,
        Self::OneMonth,
        Self::ThreeMonths,
        Self::SixMonths,
        Self::OneYear,
        Self::TwoYears,
        Self::FiveYears,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OneDay => "1d",
            Self::FiveDays => "5d",
            Self::OneMonth => "1mo",
            Self::ThreeMonths => "3mo",
            Self::SixMonths => "6mo",
            Self::OneYear => "1y",
            Self::TwoYears => "2y",
            Self::FiveYears => "5y",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum Interval {
    #[cfg_attr(feature = "clap", value(name = "1d"))]
    Day,
    #[cfg_attr(feature = "clap", value(name = "1wk"))]
    Week,
    #[cfg_attr(feature = "clap", value(name = "1mo"))]
    Month,
}

impl Interval {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub fn period_start(&self, day: NaiveDate) -> NaiveDate {
        match self {
            Self::Day => day,
            Self::Week => day - Days::new(u64::from(day.weekday().num_days_from_monday())),
            Self::Month => day.with_day(1).unwrap_or(day),
        }
    }

    pub fn last_weekday_of_period(&self, day: NaiveDate) -> NaiveDate {
        let start = self.period_start(day);
        let mut last = match self {
            Self::Day => start,
            Self::Week => start + Days::new(6),
            Self::Month => start + Months::new(1) - Days::new(1),
        };
        while matches!(last.weekday(), Weekday::Sat | Weekday::Sun) && last > start {
            last = last - Days::new(1);
        }
        last
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Day => "1d",
            Self::Week => "1wk",
            Self::Month => "1mo",
        }
    }
}

impl std::str::FromStr for Period {
    type Err = crate::error::IdxError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_named(value, "period", &Self::ALL, Self::as_str)
    }
}

impl std::str::FromStr for Interval {
    type Err = crate::error::IdxError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_named(value, "interval", &Self::ALL, Self::as_str)
    }
}

fn parse_named<T: Clone>(
    value: &str,
    what: &str,
    all: &[T],
    name: fn(&T) -> &'static str,
) -> Result<T, crate::error::IdxError> {
    all.iter()
        .find(|item| name(item) == value)
        .cloned()
        .ok_or_else(|| {
            let names: Vec<_> = all.iter().map(name).collect();
            crate::error::IdxError::InvalidInput(format!(
                "invalid {what} '{value}' (expected one of: {})",
                names.join(", ")
            ))
        })
}

#[cfg(test)]
const PRICE_CEILING: i64 = crate::api::MAX_PRICE_IDR as i64;

#[cfg(test)]
fn price_out_of_range(price: Option<i64>) -> bool {
    price.is_some_and(|price| !(0..=PRICE_CEILING).contains(&price))
}

#[cfg(test)]
fn not_finite(value: Option<f64>) -> bool {
    value.is_some_and(|value| !value.is_finite())
}

#[cfg(test)]
impl Quote {
    pub(crate) fn broken_rule(&self) -> Option<&'static str> {
        if price_out_of_range(Some(self.price)) {
            return Some("the price is negative or above the price ceiling");
        }
        if [
            self.prev_close,
            self.week52_high,
            self.week52_low,
            self.bid,
            self.offer,
        ]
        .into_iter()
        .any(price_out_of_range)
        {
            return Some("a reference price is negative or above the price ceiling");
        }
        if not_finite(self.change_pct) || not_finite(self.week52_position) {
            return Some("a ratio is not a finite number");
        }
        if self
            .dividend_yield_pct
            .is_some_and(|pct| !(pct.is_finite() && pct >= 0.0))
        {
            return Some("a dividend yield is negative or not a finite number");
        }
        None
    }
}

#[cfg(test)]
impl Ohlc {
    pub(crate) fn broken_rule(&self) -> Option<&'static str> {
        [self.open, self.high, self.low, self.close]
            .into_iter()
            .any(|price| price_out_of_range(Some(price)))
            .then_some("a candle price is negative or above the price ceiling")
    }
}

#[cfg(test)]
impl OrderBook {
    pub(crate) fn broken_rule(&self) -> Option<&'static str> {
        if price_out_of_range(Some(self.price))
            || [self.prev_close, self.open, self.high, self.low]
                .into_iter()
                .any(price_out_of_range)
        {
            return Some("a book price is negative or above the price ceiling");
        }
        if self
            .bids
            .iter()
            .chain(&self.offers)
            .any(|level| price_out_of_range(Some(level.price)))
        {
            return Some("a book level price is negative or above the price ceiling");
        }
        not_finite(self.change_pct).then_some("a ratio is not a finite number")
    }
}

#[cfg(test)]
impl Intraday {
    pub(crate) fn broken_rule(&self) -> Option<&'static str> {
        self.quote.broken_rule().or_else(|| {
            self.points
                .iter()
                .any(|point| !point.price.is_finite() || point.price < 0.0)
                .then_some("an intraday price is negative or not finite")
        })
    }
}

#[cfg(test)]
impl Fundamentals {
    pub(crate) fn broken_rule(&self) -> Option<&'static str> {
        [
            self.trailing_pe,
            self.forward_pe,
            self.price_to_book,
            self.return_on_equity,
            self.profit_margins,
            self.return_on_assets,
            self.revenue_growth,
            self.earnings_growth,
            self.debt_to_equity,
            self.current_ratio,
        ]
        .into_iter()
        .any(not_finite)
        .then_some("a ratio is not a finite number")
    }
}
