//! Fixture-backed provider for tests, enabled by the `testing` feature and
//! `IDX_USE_MOCK_PROVIDER`. Release builds do not contain it.

use super::stockbit::{corpaction, exodus, movement};
use super::types::{Bar, Fundamentals, Interval, Intraday, OrderBook, Period, Quote};
use super::{
    BrokerSummaryProvider, CorporateActionProvider, FundamentalsProvider, HistoryProvider,
    IntradayProvider, OrderBookProvider, QuoteProvider, ShareholderMovementProvider,
    TradingSummaryProvider, idx, ipot, msn, stockbit, yahoo,
};
use crate::broker::types::{BrokerBoard, BrokerInvestor, BrokerQuery};
use crate::config::ProviderKind;
use crate::corporate::types::{ActionKind, CorporateAction};
use crate::error::IdxError;
use crate::movements::types::{MovementPage, MovementQuery};

pub(crate) fn enabled() -> bool {
    std::env::var("IDX_USE_MOCK_PROVIDER").is_ok()
}

/// `IDX_MOCK_TODAY` (YYYY-MM-DD) pins today's date under the mock provider.
pub(crate) fn today() -> Option<chrono::NaiveDate> {
    if !enabled() {
        return None;
    }
    let raw = std::env::var("IDX_MOCK_TODAY").ok()?;
    chrono::NaiveDate::parse_from_str(&raw, "%Y-%m-%d").ok()
}

pub struct MockProvider {
    quote: Result<Quote, IdxError>,
    fundamentals: Result<Fundamentals, IdxError>,
    history: HistoryFixture,
    index: Option<IndexFixtures>,
}

struct IndexFixtures {
    quote: Result<Quote, IdxError>,
    history: HistoryFixture,
}

enum HistoryFixture {
    Parsed(Result<Vec<Bar>, IdxError>),
    Yahoo {
        symbol: &'static str,
        raw: String,
        verbose: bool,
    },
}

impl HistoryFixture {
    fn bars(&self) -> Result<Vec<Bar>, IdxError> {
        match self {
            Self::Parsed(bars) => bars.clone(),
            Self::Yahoo {
                symbol,
                raw,
                verbose,
            } => yahoo::parse_history_from_str_with_verbose(symbol, raw, *verbose)
                .map_err(|e| IdxError::ParseError(e.to_string())),
        }
    }
}

impl IndexFixtures {
    fn from_yahoo_fixtures(history_verbose: bool) -> Self {
        let read = |path: &str| std::fs::read_to_string(path).unwrap_or_else(|_| "{}".to_string());
        let quote =
            yahoo::parse_quote_from_str("^JKSE", &read("tests/fixtures/chart_jkse_1d.json"))
                .map_err(|e| IdxError::ParseError(e.to_string()));
        let history = HistoryFixture::Yahoo {
            symbol: "^JKSE",
            raw: read("tests/fixtures/chart_jkse_5d.json"),
            verbose: history_verbose,
        };
        Self { quote, history }
    }
}

impl MockProvider {
    pub fn from_fixtures(provider: ProviderKind) -> Self {
        Self::from_fixtures_with_history_verbose(provider, false)
    }

    pub fn from_fixtures_with_history_verbose(
        provider: ProviderKind,
        history_verbose: bool,
    ) -> Self {
        if std::env::var("IDX_MOCK_ERROR").is_ok() {
            return Self::with_error(IdxError::ProviderUnavailable(None));
        }

        match provider {
            ProviderKind::Yahoo => Self::from_yahoo_fixtures(history_verbose),
            ProviderKind::Msn => Self::from_msn_fixtures(),
            ProviderKind::Stockbit => Self::with_error(IdxError::Unsupported(
                "Stockbit serves no price history".to_string(),
            )),
        }
    }

    fn from_yahoo_fixtures(history_verbose: bool) -> Self {
        let quote_raw = std::fs::read_to_string("tests/fixtures/chart_bbca_1d.json")
            .unwrap_or_else(|_| "{}".to_string());
        let history_path = std::env::var("IDX_MOCK_YAHOO_HISTORY_FIXTURE")
            .unwrap_or_else(|_| "tests/fixtures/chart_bbca_3mo.json".to_string());
        let history_raw =
            std::fs::read_to_string(&history_path).unwrap_or_else(|_| "{}".to_string());
        let fundamentals_raw = std::fs::read_to_string("tests/fixtures/quotesummary_bbca.json")
            .unwrap_or_else(|_| "{}".to_string());

        let quote = yahoo::parse_quote_from_str("BBCA.JK", &quote_raw)
            .map_err(|e| IdxError::ParseError(e.to_string()));
        let fundamentals = yahoo::parse_fundamentals_from_str("BBCA.JK", &fundamentals_raw)
            .map_err(|e| IdxError::ParseError(e.to_string()));
        let history = HistoryFixture::Yahoo {
            symbol: "BBCA.JK",
            raw: history_raw,
            verbose: history_verbose,
        };

        Self {
            quote,
            fundamentals,
            history,
            index: Some(IndexFixtures::from_yahoo_fixtures(history_verbose)),
        }
    }

    fn from_msn_fixtures() -> Self {
        let quote_raw = std::fs::read_to_string("tests/fixtures/msn_quote_bbca.json")
            .unwrap_or_else(|_| "[]".to_string());
        let fundamentals_path = std::env::var("IDX_MOCK_MSN_KEYRATIOS_FIXTURE")
            .unwrap_or_else(|_| "tests/fixtures/msn_keyratios_bbca.json".to_string());
        let fundamentals_raw =
            std::fs::read_to_string(&fundamentals_path).unwrap_or_else(|_| "[]".to_string());

        let quote = msn::parse_quote_from_str("BBCA.JK", &quote_raw)
            .map_err(|e| IdxError::ParseError(e.to_string()));
        let fundamentals = msn::parse_fundamentals_from_str(&fundamentals_raw, Some(&quote_raw))
            .map_err(|e| IdxError::ParseError(e.to_string()));
        let history_raw = std::fs::read_to_string("tests/fixtures/msn_chart_bbca_3m.json")
            .unwrap_or_else(|_| "[]".to_string());
        let history = HistoryFixture::Parsed(
            msn::parse_history_from_str("BBCA.JK", &history_raw)
                .map_err(|e| IdxError::ParseError(e.to_string())),
        );

        Self {
            quote,
            fundamentals,
            history,
            index: None,
        }
    }

    pub fn with_error(err: IdxError) -> Self {
        Self {
            quote: Err(err.clone()),
            fundamentals: Err(err.clone()),
            history: HistoryFixture::Parsed(Err(err)),
            index: None,
        }
    }

    fn index_fixtures(&self, symbol: &str) -> Option<&IndexFixtures> {
        self.index
            .as_ref()
            .filter(|_| super::is_index_symbol(symbol))
    }
}

impl QuoteProvider for MockProvider {
    fn quote(&self, symbol: &str) -> Result<Quote, IdxError> {
        let quote = match self.index_fixtures(symbol) {
            Some(index) => &index.quote,
            None => &self.quote,
        };
        let mut q = quote.clone()?;
        q.symbol = symbol.to_string();
        Ok(q)
    }
}

impl FundamentalsProvider for MockProvider {
    fn fundamentals(&self, _symbol: &str) -> Result<Fundamentals, IdxError> {
        self.fundamentals.clone()
    }
}

impl HistoryProvider for MockProvider {
    fn history(
        &self,
        symbol: &str,
        _period: &Period,
        _interval: &Interval,
    ) -> Result<Vec<Bar>, IdxError> {
        match self.index_fixtures(symbol) {
            Some(index) => index.history.bars(),
            None => self.history.bars(),
        }
    }
}

/// Stockbit from fixtures. Without a session (none stored or seeded through
/// `IDX_STOCKBIT_REFRESH_TOKEN`): the public page,
/// `tests/fixtures/stockbit_symbol_<code>.html`. With one: the session API,
/// `tests/fixtures/stockbit_exodus_orderbook_<code>.json` and
/// `stockbit_exodus_chart_candle_<code>_<window>.json`, with the market state
/// from `stockbit_exodus_market_session.json`. A code without a fixture is
/// Stockbit's 404. `IDX_MOCK_STOCKBIT_STATUS` (e.g. `403`) answers that HTTP
/// status instead (`401` on the session API: Stockbit refused the session),
/// and `IDX_MOCK_ERROR` fails as for the other providers.
pub struct MockStockbitProvider;

impl MockStockbitProvider {
    fn failure(&self, symbol: &str) -> Option<IdxError> {
        if std::env::var("IDX_MOCK_ERROR").is_ok() {
            return Some(IdxError::ProviderUnavailable(None));
        }
        let status = std::env::var("IDX_MOCK_STOCKBIT_STATUS").ok()?;
        Some(stockbit::status_error(
            status.parse().unwrap_or(500),
            symbol,
        ))
    }

    fn snapshot(&self, symbol: &str) -> Result<Intraday, IdxError> {
        if let Some(err) = self.failure(symbol) {
            return Err(err);
        }
        let code = stockbit::stockbit_code(symbol)?;
        let path = format!(
            "tests/fixtures/stockbit_symbol_{}.html",
            code.to_ascii_lowercase()
        );
        match std::fs::read_to_string(path) {
            Ok(html) => stockbit::parse_symbol_page(symbol, &html),
            Err(_) => Err(stockbit::status_error(404, symbol)),
        }
    }

    /// A session API fixture, or the error a request would meet.
    fn exodus(&self, symbol: &str, name: &str) -> Result<String, IdxError> {
        if !stockbit::has_session() {
            return Err(stockbit::auth::no_session());
        }
        if std::env::var("IDX_MOCK_STOCKBIT_STATUS").as_deref() == Ok("401") {
            return Err(stockbit::auth::session_rejected());
        }
        if std::env::var("IDX_MOCK_STOCKBIT_STATUS").as_deref() == Ok("403") {
            return Err(stockbit::exodus::blocked());
        }
        if let Some(err) = self.failure(symbol) {
            return Err(err);
        }
        std::fs::read_to_string(format!("tests/fixtures/stockbit_exodus_{name}"))
            .map_err(|_| IdxError::SymbolNotFound(symbol.to_string()))
    }

    fn book(&self, symbol: &str) -> Result<OrderBook, IdxError> {
        let code = stockbit::stockbit_code(symbol)?.to_ascii_lowercase();
        let body = self.exodus(symbol, &format!("orderbook_{code}.json"))?;
        if exodus::error_type(&body).as_deref() == Some("NOT_FOUND") {
            return Err(IdxError::SymbolNotFound(symbol.to_string()));
        }
        let state = self.exodus(symbol, "market_session.json")?;
        exodus::parse_orderbook(symbol, &body, exodus::parse_market_status(&state))
    }
}

impl QuoteProvider for MockStockbitProvider {
    fn quote(&self, symbol: &str) -> Result<Quote, IdxError> {
        if stockbit::has_session() {
            return self.book(symbol).map(|book| exodus::quote_from_book(&book));
        }
        let mut quote = self.snapshot(symbol)?.quote;
        // Quotes are judged against the clock (behind the session, a week
        // old); a fixed trade time would make their output age.
        quote.as_of = None;
        Ok(quote)
    }
}

impl FundamentalsProvider for MockStockbitProvider {
    fn fundamentals(&self, symbol: &str) -> Result<Fundamentals, IdxError> {
        Err(stockbit::fundamentals_unsupported(symbol))
    }
}

impl IntradayProvider for MockStockbitProvider {
    fn intraday(&self, symbol: &str) -> Result<Intraday, IdxError> {
        self.snapshot(symbol)
    }
}

impl OrderBookProvider for MockStockbitProvider {
    fn orderbook(&self, symbol: &str) -> Result<OrderBook, IdxError> {
        self.book(symbol)
    }
}

/// `stockbit_exodus_corpaction_<type>.json` for the market,
/// `..._<type>_<code>.json` for one stock; a stock without a fixture has none
/// of that kind, as Stockbit answers.
impl CorporateActionProvider for MockStockbitProvider {
    fn corporate_actions(
        &self,
        kind: ActionKind,
        symbol: Option<&str>,
    ) -> Result<Vec<CorporateAction>, IdxError> {
        let subject = symbol.unwrap_or("corporate actions");
        let name = match symbol {
            Some(symbol) => format!(
                "corpaction_{}_{}.json",
                corpaction::path_type(kind),
                stockbit::stockbit_code(symbol)?.to_ascii_lowercase()
            ),
            None => format!("corpaction_{}.json", corpaction::path_type(kind)),
        };
        let body = match self.exodus(subject, &name) {
            Err(IdxError::SymbolNotFound(_)) if symbol.is_some() => {
                r#"{"data":{"none":[]}}"#.to_string()
            }
            other => other?,
        };
        corpaction::parse_corporate_actions(kind, &body)
    }
}

/// `stockbit_exodus_majorholder[_<code>][_p<page>].json` (no suffix for page
/// 1); a missing fixture is an empty page, as Stockbit answers past the end.
/// The query's filters apply to the fixture's rows, as Stockbit applies them.
impl ShareholderMovementProvider for MockStockbitProvider {
    fn shareholder_movements(
        &self,
        query: &MovementQuery,
        page: u32,
    ) -> Result<MovementPage, IdxError> {
        let subject = query.symbol.as_deref().unwrap_or("shareholder movements");
        if std::env::var("IDX_MOCK_MOVEMENTS_FAIL_PAGE").ok() == Some(page.to_string()) {
            return Err(IdxError::RateLimited);
        }
        let mut name = "majorholder".to_string();
        if let Some(symbol) = &query.symbol {
            name.push('_');
            name.push_str(&stockbit::stockbit_code(symbol)?.to_ascii_lowercase());
        }
        if page > 1 {
            name.push_str(&format!("_p{page}"));
        }
        let body = match self.exodus(subject, &format!("{name}.json")) {
            Err(IdxError::SymbolNotFound(_)) if query.symbol.is_some() || page > 1 => {
                r#"{"data":{"is_more":false,"movement":[]}}"#.to_string()
            }
            other => other?,
        };
        let mut parsed = movement::parse_movements(&body)?;
        parsed.movements.retain(|m| query.admits(m));
        Ok(parsed)
    }
}

impl HistoryProvider for MockStockbitProvider {
    fn history(
        &self,
        symbol: &str,
        period: &Period,
        interval: &Interval,
    ) -> Result<Vec<Bar>, IdxError> {
        let window = exodus::history_window(period, interval)
            .ok_or_else(|| exodus::unsupported_window(period, interval))?;
        let code = stockbit::stockbit_code(symbol)?.to_ascii_lowercase();
        let body = self.exodus(symbol, &format!("chart_candle_{code}_{window}.json"))?;
        exodus::daily_for_period(symbol, &body, period)
    }
}

/// Broker summaries from `tests/fixtures/ipot_brokersummary_<code>_<from>
/// [_<to>][_<investor>_<board>].html`; a query without a fixture reads as an
/// unknown code. `IDX_MOCK_BROKER_LOG` logs requests; `IDX_MOCK_IPOT_ERROR` fails them.
pub struct MockBrokerProvider;

impl BrokerSummaryProvider for MockBrokerProvider {
    fn broker_summary(
        &self,
        code: &str,
        query: &BrokerQuery,
    ) -> Result<ipot::BrokerSummaryRaw, IdxError> {
        if let Some(log) = std::env::var_os("IDX_MOCK_BROKER_LOG") {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .and_then(|mut file| writeln!(file, "{code} {} {}", query.from, query.to))
                .map_err(|e| IdxError::Io(format!("IDX_MOCK_BROKER_LOG: {e}")))?;
        }
        if std::env::var("IDX_MOCK_IPOT_ERROR").is_ok() {
            return Err(IdxError::ProviderUnavailable(Some(
                "IPOT answered HTTP 502 on 3 tries; its server is down, try again later"
                    .to_string(),
            )));
        }
        if std::env::var("IDX_MOCK_ERROR").is_ok() {
            return Err(IdxError::ProviderUnavailable(None));
        }
        let mut name = format!(
            "ipot_brokersummary_{}_{}",
            code.to_ascii_lowercase(),
            query.from.format("%Y%m%d")
        );
        if query.to != query.from {
            name.push_str(&query.to.format("_%Y%m%d").to_string());
        }
        if (query.investor, query.board) != (BrokerInvestor::All, BrokerBoard::All) {
            name.push_str(&format!(
                "_{}_{}",
                query.investor.as_str(),
                query.board.as_str()
            ));
        }
        let html = std::fs::read_to_string(format!("tests/fixtures/{name}.html"))
            .unwrap_or_else(|_| "Invalid stock code!".to_string());
        ipot::summary_from_html(code, &html)
    }
}

/// Trading summaries from `tests/fixtures/idx_stocksummary_<date>.json`; a
/// date without a fixture had no trading.
pub struct MockTradingSummaryProvider;

impl TradingSummaryProvider for MockTradingSummaryProvider {
    fn stock_summary(
        &self,
        date: chrono::NaiveDate,
    ) -> Result<Vec<crate::flow::types::StockDay>, IdxError> {
        if std::env::var("IDX_MOCK_ERROR").is_ok() {
            return Err(IdxError::ProviderUnavailable(None));
        }
        let path = format!(
            "tests/fixtures/idx_stocksummary_{}.json",
            date.format("%Y%m%d")
        );
        match std::fs::read_to_string(path) {
            Ok(raw) => idx::parse_stock_summary(&raw, date),
            Err(_) => Ok(Vec::new()),
        }
    }
}
