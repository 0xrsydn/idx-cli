//! MCP tools over idx-core. Each call runs on a blocking thread against one
//! `Idx` the server keeps, so calls reuse its HTTP connections, and tools
//! share the CLI's on-disk cache and ownership database.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use chrono::{NaiveDate, Utc};
use idx_core::analysis::BandarQuery;
use idx_core::analysis::bandar::{BandarReport, DEFAULT_TOP};
use idx_core::analysis::fundamental::FundamentalReport;
use idx_core::api::stockbit::{self, signin};
use idx_core::broker::types::BrokerRange;
use idx_core::config::CoreConfig;
use idx_core::corporate::types::{ActionKind, CalendarRange};
use idx_core::error::IdxError;
use idx_core::financial::{EarningsFilter, StatementFilter};
use idx_core::flow::types::{FlowRange, FlowSource};
use idx_core::investor::{HolderSource, Investor, OwnershipStatus};
use idx_core::market::{ScreenFilter, ScreenQuery};
use idx_core::movements::types::MovementQuery;
use idx_core::ownership::types::ChangeRow;
use idx_core::{CachePolicy, Fetched, Idx, runtime};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;

use crate::hot::{Hot, Origin, ToolOutcome};
use crate::params::{
    AnalysisKind, AnalyzeParams, BOOK_DEPTH, BandarParams, BrokerParams, ChangesParams,
    CompanyParams, CompanySection, CorporateActionsParams, CorporateCalendarParams, EntityParams,
    FlowParams, HistoryParams, IntradayParams, LoginMethod, LoginParams, MAX_BOOK_DEPTH,
    MAX_CHANGES_LIMIT, MAX_INTRADAY_POINTS, MAX_SCREEN_LIMIT, MAX_SEARCH_LIMIT, MovementsParams,
    OrderBookParams, ScreenParams, SearchParams, ShareholdersParams, SymbolsParams, SyncParams,
    action_kinds,
};

const SYNC_TOOL: &str = "ownership_sync";
pub const STOCKBIT_TOOLS: [&str; 7] = [
    "stockbit_login",
    "stockbit_status",
    "get_orderbook",
    "get_intraday",
    "get_corporate_actions",
    "get_corporate_calendar",
    "get_shareholder_movements",
];
const NEWS_LIMIT: usize = 10;
const SECTION_THREADS: usize = 6;
const SCREEN_LIMIT: usize = 50;
const SEARCH_LIMIT: usize = 20;
const CHANGES_LIMIT: usize = 200;
const MAX_SYMBOLS: usize = 20;
const CHANGES_TOP_TICKERS: usize = 10;
const MCP_LOGIN_STEP: &str = "call stockbit_login";

const INSTRUCTIONS: &str = "Indonesian stock market (IDX) data. Market and financial \
tools fetch live data (cached on disk) and wrap it as {data, source, fetched_at, stale}; \
stale=true means a fetch failed and an expired cache entry was served instead: never \
for a refused Stockbit session (that is AUTHERROR), and for quotes, order books and intraday \
data only when it is at most 15 minutes old. An answer (or error) may carry \
`warnings`: what idx worked around, such as a refused Stockbit session that made history \
fall back to yahoo, or the failure behind a stale entry; pass on any that need the user. \
An answer may also carry `next`: the step to take before answering the user. Ownership tools \
read a local database of KSEI's monthly releases of holders above 1%: call ownership_status \
first to see which release dates exist and how old the latest is, and state the release \
date when you present ownership data.";
const INSTRUCTIONS_SYNC_ALLOWED: &str = " When ownership_status says \
`newer_release_expected`, or the user asks for the newest ownership data, call \
ownership_sync before answering: it is quick and changes nothing when no newer release is \
published.";
const INSTRUCTIONS_SYNC_WITHHELD: &str = " This server cannot update that database: when \
ownership_status says `newer_release_expected`, tell the user the data may be a release \
behind and that `idx ownership sync` refreshes it.";
const INSTRUCTIONS_TAIL: &str = " Some tools need a Stockbit session and answer \
AUTHERROR without one: call stockbit_status, then stockbit_login, and hand the user the URL \
it returns; never ask for a password or a cookie. Percentages ending in _bps are basis \
points (5494 = 54.94%). Errors carry a stable code, e.g. SYMBOLNOTFOUND, RATELIMITED, \
INVALIDINPUT.";

const INSTRUCTIONS_PUBLIC: &str = "Indonesian stock market (IDX) data from a shared, \
public server. Market and financial tools fetch live data (cached) and wrap it as {data, \
source, fetched_at, stale}; stale=true means a fetch failed and an expired cache entry was \
served instead, for quotes only when it is at most 15 minutes old. An answer (or error) may \
carry `warnings`: what idx worked around, such as a provider fallback or the failure behind a \
stale entry; pass on any that need the user. An answer may also carry `next`: the step to take \
before answering the user. Ownership tools read a database of KSEI's monthly releases of \
holders above 1%: call ownership_status first to see which release dates exist and how old \
the latest is, and state the release date when you present ownership data. This server cannot \
update that database: when ownership_status says `newer_release_expected`, tell the user the \
data may be a release behind. Percentages ending in _bps are basis points (5494 = 54.94%). \
Errors carry a stable code, e.g. SYMBOLNOTFOUND, RATELIMITED, INVALIDINPUT, UNSUPPORTED.";

macro_rules! quotes_description {
    (head) => {
        "Latest quotes (price, change, volume, 52-week range, market cap) \
for one or more IDX tickers. `as_of` is the last trade in WIB; `behind_session` is true \
when that is before the current or latest IDX session (from 09:00 WIB on weekdays), so the \
price is not from that session: the provider lags, the stock did not trade, or the day was \
an exchange holiday. "
    };
    (tail) => {
        "Tickers that fail are listed under `failures`; the call fails only if every \
ticker fails or the provider refuses this client (such as UPSTREAMBLOCKED, RATELIMITED or \
AUTHERROR)."
    };
}

macro_rules! broker_description {
    () => {
        "Broker summary for one IDX ticker: the top 10 buyers and top 10 sellers \
by lots over a session or date range, each with lots (1 lot = 100 shares), value and average \
price in IDR, plus totals. Buyers and sellers are ranked separately and gross, so a broker can \
appear on both sides. End of day only (IDX hides broker codes during trading); `kind` is the \
broker's own status (local, foreign, state_owned), not its clients'. With `investor` foreign \
or domestic, each row is that broker's foreign or domestic clients' trades, `total_value` is \
null, and `buy_value`/`sell_value` give what that side bought and sold (`sell_value` needs \
`board` all). `rounded` = true means figures of a million and more carry one decimal of \
precision. Indo Premier (IPOT) is the only source: PROVIDERUNAVAILABLE means it is down for \
every ticker, so do not retry other tickers"
    };
}

macro_rules! bandar_description {
    () => {
        "Bandarmology for one or more IDX tickers from the broker summary: for \
the top 1, 3, 5 and 10 brokers per side, buy value minus sell value as basis points of value \
traded (`imbalance_bps`), with a `signal` from big_accumulation (>= +1500) through neutral \
(within +-500) to big_distribution (<= -1500), headlined by `top` (default 5). Reports come \
strongest accumulation first; tickers that fail are listed under `failures`. A heuristic over \
end-of-day broker codes: brokers trade for many clients, and `both_sides` lists brokers whose \
gross figures overstate their direction. `method` names the rules applied. With `investor` \
foreign or domestic, shares are of that side's own buying (`buy_value`) and selling \
(`sell_value`); that needs `board` all. `buy_share_bps` and `sell_share_bps` are capped at \
10000: on a `rounded` summary the brokers' rounded values can sum past the rounded total, \
and `imbalance_bps` weighs the capped shares. The broker summary comes from Indo Premier \
(IPOT) only: PROVIDERUNAVAILABLE means it is down for every ticker"
    };
}

macro_rules! flow_description {
    (head) => {
        "Foreign investors' buying and selling of one IDX ticker, session by \
session (oldest first), with range totals; end of day"
    };
    (ipot_fields) => {
        "`foreign_buy_value`, `foreign_sell_value` and `foreign_net_value` in IDR across all boards, \
`value` traded, and `foreign_share_bps` (foreign share of trading); share counts, close and \
`non_regular_bps` are null, and `rounded` = true means one decimal of precision."
    };
}

const PUBLIC_DESCRIPTIONS: [(&str, &str); 4] = [
    (
        "get_quotes",
        concat!(quotes_description!(head), quotes_description!(tail)),
    ),
    ("get_broker_summary", concat!(broker_description!(), ".")),
    ("analyze_bandar", concat!(bandar_description!(), ".")),
    (
        "get_foreign_flow",
        concat!(
            flow_description!(head),
            ", from Indo Premier (IPOT): ",
            flow_description!(ipot_fields),
            " When IPOT is down the call answers its error (PROVIDERUNAVAILABLE)."
        ),
    ),
];
const PUBLIC_FLOW_SOURCE: &str = "Where the figures come from: \"ipot\" (the default and the \
only source this server serves) gives foreign buy, sell and net value across all boards.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exposure {
    Local { allow_sync: bool },
    Public,
}

impl Exposure {
    fn refresh(self) -> OwnershipRefresh {
        match self {
            Self::Local { allow_sync: true } => OwnershipRefresh::SyncTool,
            Self::Local { allow_sync: false } => OwnershipRefresh::LocalCli,
            Self::Public => OwnershipRefresh::ServerOperator,
        }
    }

    fn withheld_tools(self) -> Vec<&'static str> {
        match self {
            Self::Local { allow_sync: true } => Vec::new(),
            Self::Local { allow_sync: false } => vec![SYNC_TOOL],
            Self::Public => std::iter::once(SYNC_TOOL).chain(STOCKBIT_TOOLS).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnershipRefresh {
    SyncTool,
    LocalCli,
    ServerOperator,
}

fn instructions(exposure: Exposure) -> String {
    let sync = match exposure {
        Exposure::Local { allow_sync: true } => INSTRUCTIONS_SYNC_ALLOWED,
        Exposure::Local { allow_sync: false } => INSTRUCTIONS_SYNC_WITHHELD,
        Exposure::Public => return INSTRUCTIONS_PUBLIC.to_string(),
    };
    format!("{INSTRUCTIONS}{sync}{INSTRUCTIONS_TAIL}")
}

fn ownership_freshness(
    status: OwnershipStatus,
    today: NaiveDate,
    refresh: OwnershipRefresh,
) -> Result<Value, IdxError> {
    use OwnershipRefresh::{LocalCli, ServerOperator, SyncTool};
    let age = status.latest_age_days(today);
    let expected = status.newer_release_expected(today);
    let next = match (status.populated, expected, refresh) {
        (false, _, SyncTool) => Some("The database is empty: call ownership_sync.".to_string()),
        (false, _, LocalCli) => Some(
            "The database is empty: ask the user to run `idx ownership sync`, or to restart \
             idx-mcp with --allow-sync."
                .to_string(),
        ),
        (false, _, ServerOperator) => Some(
            "The database on this server is empty: tell the user ownership data is not \
             available here."
                .to_string(),
        ),
        (true, true, SyncTool) => Some(format!(
            "The latest release is {} days old and KSEI publishes one a month: call \
             ownership_sync before answering. It changes nothing when no newer release is \
             published.",
            age.unwrap_or_default()
        )),
        (true, true, LocalCli) => Some(format!(
            "The latest release is {} days old and KSEI publishes one a month: tell the user \
             the data may be a release behind, and that `idx ownership sync` refreshes it.",
            age.unwrap_or_default()
        )),
        (true, true, ServerOperator) => Some(format!(
            "The latest release is {} days old and KSEI publishes one a month: tell the user \
             the data may be a release behind.",
            age.unwrap_or_default()
        )),
        (true, false, _) => None,
    };
    let mut value = to_json(status)?;
    value["latest_age_days"] = json!(age);
    value["newer_release_expected"] = json!(expected);
    if let Some(next) = next {
        value["next"] = json!(next);
    }
    Ok(value)
}

type ToolResult = Result<CallToolResult, ErrorData>;

struct SharedIdx {
    config: CoreConfig,
    built: Mutex<Option<Arc<Idx>>>,
}

impl SharedIdx {
    fn new(config: CoreConfig) -> Self {
        Self {
            config,
            built: Mutex::new(None),
        }
    }

    fn get(&self) -> Result<Arc<Idx>, IdxError> {
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(idx) = built.as_ref() {
            return Ok(idx.clone());
        }
        let idx = Arc::new(Idx::new(self.config.clone())?);
        *built = Some(idx.clone());
        Ok(idx)
    }
}

#[derive(Clone)]
pub struct IdxServer {
    config: CoreConfig,
    idx: Arc<SharedIdx>,
    exposure: Exposure,
    slots: Arc<Semaphore>,
    hot: Option<Arc<Hot>>,
    tool_router: ToolRouter<Self>,
}

impl IdxServer {
    pub fn new(
        config: CoreConfig,
        exposure: Exposure,
        max_concurrent: usize,
        hot: Option<Arc<Hot>>,
    ) -> Self {
        let mut tool_router = Self::tool_router();
        for tool in exposure.withheld_tools() {
            tool_router.remove_route(tool);
        }
        if exposure == Exposure::Public {
            describe_for_public(&mut tool_router);
        }
        Self {
            idx: Arc::new(SharedIdx::new(config.clone())),
            config,
            exposure,
            slots: Arc::new(Semaphore::new(max_concurrent)),
            hot,
            tool_router,
        }
    }

    async fn route(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> ToolOutcome {
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
            .map(structured_argument_error)
    }

    fn shareable(&self, tool: &str) -> bool {
        self.tool_router
            .get(tool)
            .and_then(|tool| tool.annotations.as_ref())
            .is_some_and(|hints| {
                hints.read_only_hint == Some(true) && hints.open_world_hint == Some(true)
            })
    }

    async fn hot_call(
        &self,
        hot: &Hot,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> ToolOutcome {
        let tool = match self.tool_router.has_route(&request.name) {
            true => request.name.to_string(),
            false => "unknown".to_string(),
        };
        let _active = hot.metrics.active_call();
        let started = Instant::now();
        let (outcome, origin) = match self.shareable(&request.name) {
            true => {
                let key = crate::hot::call_key(&request.name, request.arguments.as_ref());
                let server = self.clone();
                hot.flights
                    .run(
                        key,
                        move || async move { server.route(request, context).await },
                    )
                    .await
                    .unwrap_or_else(|| {
                        let lost = ErrorData::internal_error("the shared tool call failed", None);
                        (Err(lost), Origin::Ran)
                    })
            }
            false => (self.route(request, context).await, Origin::Ran),
        };
        hot.record(&tool, &outcome, origin, started.elapsed());
        outcome
    }

    async fn blocking<T, F>(&self, f: F) -> ToolResult
    where
        T: Serialize + Send + 'static,
        F: FnOnce() -> Result<T, IdxError> + Send + 'static,
    {
        let _slot = self
            .slots
            .acquire()
            .await
            .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
        blocking(f).await
    }

    /// Runs `f` against live data on a blocking thread.
    async fn live<T, F>(&self, f: F) -> ToolResult
    where
        T: Serialize + Send + 'static,
        F: FnOnce(&Idx) -> Result<T, IdxError> + Send + 'static,
    {
        let idx = self.idx.clone();
        self.blocking(move || f(&*idx.get()?)).await
    }

    /// Runs `f` against the ownership database, failing with a hint to sync
    /// when it is empty.
    async fn local<T, F>(&self, f: F) -> ToolResult
    where
        T: Serialize + Send + 'static,
        F: FnOnce(&Investor) -> Result<T, IdxError> + Send + 'static,
    {
        let investor = Investor::new(&self.config);
        let hint = match self.exposure.refresh() {
            OwnershipRefresh::SyncTool => "call ownership_sync first",
            OwnershipRefresh::LocalCli => {
                "run `idx ownership sync`, or restart idx-mcp with --allow-sync"
            }
            OwnershipRefresh::ServerOperator => "ownership data is not available on this server",
        };
        self.blocking(move || {
            if !investor.status()?.populated {
                return Err(IdxError::NoMarketData(format!(
                    "ownership database is empty; {hint}"
                )));
            }
            f(&investor)
        })
        .await
    }
}

#[tool_router]
impl IdxServer {
    #[tool(
        title = "Quotes",
        annotations(read_only_hint = true, open_world_hint = true),
        description = concat!(
            quotes_description!(head),
            "When the server \
runs with the stockbit provider, quotes also carry `market_status` (\"open\" while the \
regular market trades, \"break\" over the midday break, else \"close\", with or without a login), `bid`/`offer` (best price, only while the market is open), \
`halt` (`suspended` or `delisted`, which also sets `behind_session`) and \
`session_note` (suspended, delisted, no trades); Stockbit data is delayed at least 10 \
minutes. With a Stockbit login, quotes come from Stockbit's order book, which carries no \
trade time: `as_of` is null and only `halt` sets `behind_session`. ",
            quotes_description!(tail)
        )
    )]
    async fn get_quotes(&self, params: Parameters<SymbolsParams>) -> ToolResult {
        let symbols = match checked_symbols(params.0.symbols) {
            Ok(symbols) => symbols,
            Err(err) => return err,
        };
        self.live(move |idx| {
            let fetched = idx.market().quotes(&symbols, CachePolicy::Default)?;
            Ok(json!({
                "quotes": fetched.quotes,
                "failures": failures_json(&fetched.failures),
            }))
        })
        .await
    }

    #[tool(
        title = "Intraday prices",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Today's session of one IDX stock or index from Stockbit's public page \
(no login), whichever provider the server uses: `quote` (price, change, volume, \
`market_status`, `bid`/`offer` only while the market is open, `halt`, `session_note`) and \
`points`, the price per minute in WIB, oldest first. Delayed at least 10 minutes; no \
per-minute volume. Empty `points` means the stock did not trade this session (see \
`session_note`), not an error. `quote.behind_session` is true when the chart is from \
before the current or latest IDX session (from 09:00 WIB on weekdays; a holiday, or \
Stockbit lagging), when `quote.halt` says the \
listing is suspended or delisted, or when `points` is empty and there is no last-trade time. \
UPSTREAMBLOCKED means stockbit.com refused this machine (HTTP 403): do not retry at once."
    )]
    async fn get_intraday(&self, params: Parameters<IntradayParams>) -> ToolResult {
        let IntradayParams { symbol, tail } = params.0;
        self.live(move |idx| {
            let tail = bounded_limit("tail", tail, MAX_INTRADAY_POINTS, MAX_INTRADAY_POINTS)?;
            let mut day = idx.market().intraday(&symbol, CachePolicy::Default)?;
            let points = &mut day.data.points;
            points.drain(..points.len().saturating_sub(tail));
            Ok(day)
        })
        .await
    }

    #[tool(
        title = "Order book",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Order book of one IDX stock from the user's own Stockbit session: \
`bids` and `offers` (best price first) of {price, shares, orders}, the session's OHLC, \
volume (shares), value and frequency, and foreign buy/sell/net in IDR (null while Stockbit \
marks them not current, as during trading; get_foreign_flow has them per session). \
`market_status` is Stockbit's state, verbatim: STATE_NAME_SESSION_1 or _2 is trading; in any \
other state the book is as the market left it. AUTHERROR means there is no session: call stockbit_status, then stockbit_login for a URL \
the user can open."
    )]
    async fn get_orderbook(&self, params: Parameters<OrderBookParams>) -> ToolResult {
        let OrderBookParams { symbol, depth } = params.0;
        self.live(move |idx| {
            let depth = bounded_limit("depth", depth, BOOK_DEPTH, MAX_BOOK_DEPTH)?;
            let mut book = idx
                .market()
                .orderbook_for_reader(&symbol, CachePolicy::Default)?;
            book.data.bids.truncate(depth);
            book.data.offers.truncate(depth);
            Ok(book)
        })
        .await
    }

    #[tool(
        title = "Stockbit session status",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Whether a Stockbit session is stored (or seeded by \
IDX_STOCKBIT_REFRESH_TOKEN) and when its tokens expire; never the tokens. `logged_in` is true \
while idx can still use the session: a refresh or access token that has not expired. A stored \
session whose tokens have all expired answers `logged_in: false` with `expired: true`. Without \
a usable session, get_orderbook fails and stockbit-provider quotes use Stockbit's delayed public \
page, and `next` says to call stockbit_login (or the user runs `idx stockbit login` in a \
terminal). After \
stockbit_login, `sign_in.state` says whether that sign-in is waiting, signed_in or failed \
(with `sign_in.error`). While it waits, `sign_in.warning` is the latest problem it hit, such \
as Stockbit refusing the session the user signed in with: pass it on, since the user may need \
to sign in again."
    )]
    async fn stockbit_status(&self) -> ToolResult {
        self.blocking(login_status).await
    }

    #[tool(
        title = "Start a Stockbit sign-in",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        ),
        description = "Start a Stockbit sign-in and return at once; this call does not wait \
for it. With method auto (the default), idx-mcp opens a browser window on Stockbit's own \
sign-in page when its machine has a display and is not reached over SSH (`method: \
\"browser\"` in the answer): the user signs in there and the window closes by itself. \
Otherwise it serves a sign-in page (`method: \"page\"`) that takes the Stockbit session from \
the user's own browser (a bookmarklet, or a request or cookie the user copies from DevTools into \
that page), and answers its `url`: the operator's public address when \
one is configured, else 127.0.0.1 with an `ssh -L` `forward` for a browser on another machine. \
The page waits `expires_in_secs` (15 minutes). Never ask the user for their password, and never type it. Then poll \
stockbit_status until `sign_in.state` is signed_in or failed. A session that already works \
answers state signed_in without opening anything; a second call while one is waiting returns \
it again (`already_open`)."
    )]
    async fn stockbit_login(&self, params: Parameters<LoginParams>) -> ToolResult {
        let LoginParams { method } = params.0;
        self.blocking(move || start_login(method)).await
    }

    #[tool(
        title = "Price history",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "OHLCV price history for one IDX ticker. A bar is dated by the start of \
its day, week (Monday) or month; the one whose session, week or month has not closed yet \
carries `partial: true`."
    )]
    async fn get_price_history(&self, params: Parameters<HistoryParams>) -> ToolResult {
        let HistoryParams {
            symbol,
            period,
            interval,
        } = params.0;
        self.live(move |idx| {
            let period = period.as_deref().unwrap_or("3mo").parse()?;
            let interval = interval.as_deref().unwrap_or("1d").parse()?;
            let source = idx.market().history_source(None, &period, &interval);
            idx.market()
                .history(&symbol, &period, &interval, source, CachePolicy::Default)
        })
        .await
    }

    #[tool(
        title = "Stock screener",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Run a stock screen over IDX-listed stocks. `top-performers`/`worst-performers` \
rank MSN's performer lists by day change. `large-cap` and `high-volume` rank every IDX-listed \
stock by market cap or volume; `large-cap` leaves out, with a warning, stocks whose market cap \
MSN states in a currency other than rupiah (named in `market_cap_currency`). `52w-high` and `52w-low` return every listed stock in the top or \
bottom 5% of its 52-week range (`week52_position` >= 0.95 or <= 0.05). `high-dividend` ranks MSN's \
high-dividend list by `dividend_yield_pct`, the trailing 12-month yield in percent, which only \
this screen carries. `low-pe` is MSN's low P/E list in MSN's order, without P/E figures \
(compare_stocks has them); MSN's list currently has no IDX entries, so it comes back empty \
with a warning. An empty `data` means no stock matched. Rows carry \
`as_of` and `behind_session` as in get_quotes; behind rows rank after current ones, and rows \
whose `as_of` is over 7 days old rank last."
    )]
    async fn screen_stocks(&self, params: Parameters<ScreenParams>) -> ToolResult {
        let ScreenParams { filter, limit } = params.0;
        self.live(move |idx| {
            let query = ScreenQuery {
                filter: filter
                    .as_deref()
                    .unwrap_or("top-performers")
                    .parse::<ScreenFilter>()?,
                limit: bounded_limit("limit", limit, SCREEN_LIMIT, MAX_SCREEN_LIMIT)?,
            };
            idx.market().screen(&query, CachePolicy::Default)
        })
        .await
    }

    #[tool(
        title = "Broker summary",
        annotations(read_only_hint = true, open_world_hint = true),
        description = concat!(
            broker_description!(),
            "; get_foreign_flow (and get_orderbook, with a Stockbit session) do not need IPOT."
        )
    )]
    async fn get_broker_summary(&self, params: Parameters<BrokerParams>) -> ToolResult {
        let BrokerParams { symbol, scope } = params.0;
        self.live(move |idx| {
            let broker = idx.broker();
            let range = BrokerRange::from_args(
                scope.date.as_deref(),
                scope.from.as_deref(),
                scope.to.as_deref(),
                broker.today(),
            )?;
            broker.fetch(
                &symbol,
                range,
                scope.investor.as_deref().unwrap_or("all").parse()?,
                scope.board.as_deref().unwrap_or("all").parse()?,
                CachePolicy::Default,
            )
        })
        .await
    }

    #[tool(
        title = "Bandar (broker accumulation) analysis",
        annotations(read_only_hint = true, open_world_hint = true),
        description = concat!(
            bandar_description!(),
            "; get_foreign_flow does not need it."
        )
    )]
    async fn analyze_bandar(&self, params: Parameters<BandarParams>) -> ToolResult {
        let BandarParams {
            scope,
            symbols,
            top,
        } = params.0;
        let symbols = match checked_symbols(symbols) {
            Ok(symbols) => symbols,
            Err(err) => return err,
        };
        self.live(move |idx| {
            let query = BandarQuery {
                range: BrokerRange::from_args(
                    scope.date.as_deref(),
                    scope.from.as_deref(),
                    scope.to.as_deref(),
                    idx.broker().today(),
                )?,
                investor: scope.investor.as_deref().unwrap_or("all").parse()?,
                board: scope.board.as_deref().unwrap_or("all").parse()?,
                top: top.unwrap_or(DEFAULT_TOP),
            };
            let screen = idx
                .analysis()
                .bandar_screen(&symbols, &query, CachePolicy::Default)?;
            let reports: &[Fetched<BandarReport>] = &screen.reports;
            Ok(json!({ "reports": reports, "failures": failures_json(&screen.failures) }))
        })
        .await
    }

    #[tool(
        title = "Foreign flow",
        annotations(read_only_hint = true, open_world_hint = true),
        description = concat!(
            flow_description!(head),
            ". With `source` \"ipot\" (default): ",
            flow_description!(ipot_fields),
            " With \"idx\": exact foreign share counts on the regular board, values estimated at \
the session's average price, the close, `change_bps` and `non_regular_bps`. When `source` is \
omitted and IPOT is down, a local server answers from \"idx\" instead, with `source` \"idx\" \
and a `warnings` entry; a public server, or `source` \"ipot\", answers IPOT's error."
        )
    )]
    async fn get_foreign_flow(&self, params: Parameters<FlowParams>) -> ToolResult {
        let FlowParams {
            symbol,
            days,
            from,
            to,
            source,
        } = params.0;
        let public = self.exposure == Exposure::Public;
        self.live(move |idx| {
            let flow = idx.flow();
            let range = FlowRange::from_args(days, from.as_deref(), to.as_deref(), flow.today())?;
            let source = source.as_deref().map(str::parse).transpose()?;
            match source {
                Some(FlowSource::Idx) if public => Err(IdxError::Unsupported(
                    "source idx is not served by this public server; use ipot".to_string(),
                )),
                None if !public => flow.foreign_ipot_or_idx(&symbol, range, CachePolicy::Default),
                source => flow.foreign(
                    &symbol,
                    range,
                    source.unwrap_or(FlowSource::Ipot),
                    CachePolicy::Default,
                ),
            }
        })
        .await
    }

    #[tool(
        title = "Corporate actions",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Corporate actions of one IDX stock from the user's own Stockbit \
session, newest first: `kind` (dividend, stock-dividend, bonus, rights, warrant, split, \
reverse-split, meeting, expose, ipo, tender), `date` (the cum date for dividends, bonuses, \
rights and splits, i.e. the last day to buy and be entitled, or the ex date when `cum_date` \
is absent; else the event's first day), `ex_date`, `record_date`, `pay_date`, and per kind \
`cash_per_share` (IDR, may have decimals; in `currency`, an ISO code, when that is present), \
`ratio` {old, new} (1:5 split = 1 share becomes 5; 655:104 rights = 104 rights per 655 held), \
`factor` (price adjustment), `price` (rights, warrant exercise, tender or IPO price, IDR), \
`period` and `exercise` {start, end}, `shares`, `percentage_bps`, `time`, `venue`. Absent \
fields are omitted. One Stockbit request per kind (about 1 s each on a cold cache, then cached \
6 hours). AUTHERROR means there is no session: call stockbit_status, then stockbit_login."
    )]
    async fn get_corporate_actions(
        &self,
        params: Parameters<CorporateActionsParams>,
    ) -> ToolResult {
        let CorporateActionsParams { symbol, kinds } = params.0;
        self.live(move |idx| {
            let kinds = action_kinds(kinds, &ActionKind::STOCK_DEFAULT)?;
            idx.corporate()
                .actions(&symbol, &kinds, CachePolicy::Default)
        })
        .await
    }

    #[tool(
        title = "Corporate calendar",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Corporate actions across IDX from the user's own Stockbit session, \
oldest first, dated from `from` to `to` (default today and the next 30 days), plus rights \
trading, tender offers and IPO offers still open in that range (their `period` overlaps it, \
though `date` may be earlier): upcoming cum dates, meetings, exposes, rights, warrants, IPOs \
and tender offers, and the past year. Each \
item has the same fields as get_corporate_actions, with `symbol`. One Stockbit request per \
kind (about 1 s each on a cold cache, then cached 6 hours); pass `kinds` to ask for less. \
AUTHERROR means there is no session: call stockbit_status, then stockbit_login."
    )]
    async fn get_corporate_calendar(
        &self,
        params: Parameters<CorporateCalendarParams>,
    ) -> ToolResult {
        let CorporateCalendarParams { from, to, kinds } = params.0;
        self.live(move |idx| {
            let corporate = idx.corporate();
            let range =
                CalendarRange::from_args(from.as_deref(), to.as_deref(), corporate.today())?;
            let kinds = action_kinds(kinds, &ActionKind::ALL)?;
            corporate.calendar(range, &kinds, CachePolicy::Default)
        })
        .await
    }

    #[tool(
        title = "Shareholder movements",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Reported changes in insiders' and major holders' stakes in IDX stocks, \
from the user's own Stockbit session, newest first: IDX insider disclosures (directors, \
commissioners and other insiders, any size, with the trade price) and KSEI changes of holders \
at 5% and above (price estimated: `price_estimated`). One stock's, or the market's without \
`symbol`. Shares are exact and signed (`shares_change` < 0 is a sale); percentages are basis \
points as Stockbit rounds them, so a small insider can read 0. `more` is true when rows remain \
past `pages`; `incomplete`, when present, says a later page failed and the rows are those read \
before it (retry later for the rest). `action` is buy, sell, transfer, cross, rights_issue, \
private_placement, tender_offer, bonus_stock, stock_dividend, cash_dividend, stock_option (an \
employee or management option exercise) or other (a label this release does not know); the \
corporate-action filter covers rights_issue through stock_option. `price` is the price as \
disclosed, so option exercises and transfers from employee plans can read the exercise or par \
price (GOTO's 2), far below the market. These are filings, not signals: many insiders buying at one price on one day is \
usually a share plan, and rows appear days after the change. AUTHERROR means there is no \
session: call stockbit_status, then stockbit_login."
    )]
    async fn get_shareholder_movements(&self, params: Parameters<MovementsParams>) -> ToolResult {
        let MovementsParams {
            symbol,
            from,
            to,
            holder_id,
            action,
            source,
            pages,
        } = params.0;
        self.live(move |idx| {
            let mut query = MovementQuery::from_args(
                symbol.as_deref(),
                from.as_deref(),
                to.as_deref(),
                holder_id.as_deref(),
                pages.unwrap_or(1),
            )?;
            query.action = action.as_deref().map(str::parse).transpose()?;
            query.source = source.as_deref().map(str::parse).transpose()?;
            idx.movements().list(&query, CachePolicy::Default)
        })
        .await
    }

    #[tool(
        title = "Company profile and financials",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Company data for one IDX ticker: profile, financial statements, \
earnings, analyst sentiment, insights, and news. News items carry `relevance`: \
`company` (about this ticker) first, then `market` (general market news); a warning says \
when the newest item is over 14 days old, as MSN's feed for a stock can stop updating. Earnings \
`eps_year_ago_quarter` and `revenue_year_ago_quarter` are the actuals of the same \
quarter a year before the next quarter to report (with Q4 2026 next, Q4 2025's), \
null when MSN has none; full-year actuals are the `history` rows whose \
`period_type` is a year, such as `2025`. Sections \
that fail are listed under `errors`; the call fails only if every section fails."
    )]
    async fn get_company(&self, params: Parameters<CompanyParams>) -> ToolResult {
        let CompanyParams { symbol, sections } = params.0;
        let mut sections = sections.unwrap_or_else(|| CompanySection::ALL.to_vec());
        dedup_in_order(&mut sections);
        if let Some(err) = empty_input("sections", &sections) {
            return err;
        }
        self.live(move |idx| {
            let financial = idx.financial();
            let policy = CachePolicy::Default;
            let answers = runtime::fan_out(&sections, SECTION_THREADS, |section| match section {
                CompanySection::Profile => json_of(financial.profile(&symbol, policy)),
                CompanySection::Financials => {
                    json_of(financial.statements(&symbol, &StatementFilter::all(), policy))
                }
                CompanySection::Earnings => {
                    json_of(financial.earnings(&symbol, EarningsFilter::default(), policy))
                }
                CompanySection::Sentiment => json_of(financial.sentiment(&symbol, policy)),
                CompanySection::Insights => json_of(financial.insights(&symbol, policy)),
                CompanySection::News => json_of(financial.news(&symbol, NEWS_LIMIT, policy)),
            });
            let mut report = SectionReport::new(&symbol);
            for (section, answer) in sections.iter().zip(answers) {
                report.add(section.as_str(), answer);
            }
            report.finish()
        })
        .await
    }

    #[tool(
        title = "Stock analysis",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Analyze one IDX ticker: technical signals (trend, RSI, MACD, \
moving averages) and fundamental growth, valuation, and risk ratings. Technical indicators \
run over closed sessions the stock traded in: today's unfinished daily bar is left out until \
the session closes (16:15 WIB), so `as_of`, `current_price` and `volume.ratio20` are those of \
the last closed session, and a suspended stock reads as of the day it stopped trading, with \
`behind_session` true when that day is before the latest closed IDX session. Analyses that fail \
are listed under `errors`; the call fails only if every analysis fails."
    )]
    async fn analyze_stock(&self, params: Parameters<AnalyzeParams>) -> ToolResult {
        let AnalyzeParams { symbol, kinds } = params.0;
        let mut kinds = kinds.unwrap_or_else(|| AnalysisKind::ALL.to_vec());
        dedup_in_order(&mut kinds);
        if let Some(err) = empty_input("kinds", &kinds) {
            return err;
        }
        self.live(move |idx| {
            let analysis = idx.analysis();
            let policy = CachePolicy::Default;
            let answers = runtime::fan_out(&kinds, SECTION_THREADS, |kind| match kind {
                AnalysisKind::Technical => {
                    let source = analysis.technical_source(None);
                    json_of(analysis.technical(&symbol, source, policy))
                }
                AnalysisKind::Growth => json_of(analysis.growth(&symbol, policy)),
                AnalysisKind::Valuation => json_of(analysis.valuation(&symbol, policy)),
                AnalysisKind::Risk => json_of(analysis.risk(&symbol, policy)),
            });
            let mut report = SectionReport::new(&symbol);
            for (kind, answer) in kinds.iter().zip(answers) {
                report.add(kind.as_str(), answer);
            }
            report.finish()
        })
        .await
    }

    #[tool(
        title = "Compare stocks",
        annotations(read_only_hint = true, open_world_hint = true),
        description = "Compare fundamental reports (growth, valuation, risk) across IDX \
tickers. Tickers that fail are listed under `failures`."
    )]
    async fn compare_stocks(&self, params: Parameters<SymbolsParams>) -> ToolResult {
        let symbols = match checked_symbols(params.0.symbols) {
            Ok(symbols) => symbols,
            Err(err) => return err,
        };
        self.live(move |idx| {
            let comparison = idx.analysis().compare(&symbols, CachePolicy::Default)?;
            let reports: &[Fetched<FundamentalReport>] = &comparison.reports;
            Ok(json!({ "reports": reports, "failures": failures_json(&comparison.failures) }))
        })
        .await
    }

    #[tool(
        title = "Shareholders of a ticker",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Shareholders above 1% of an IDX ticker from the latest KSEI release, \
with concentration metrics (top1, top3, HHI, free float)."
    )]
    async fn get_shareholders(&self, params: Parameters<ShareholdersParams>) -> ToolResult {
        let ShareholdersParams { ticker } = params.0;
        self.local(move |investor| investor.ticker(&ticker, HolderSource::All))
            .await
    }

    #[tool(
        title = "Holdings of an investor",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Every IDX holding (above 1%) of one investor, matched by name."
    )]
    async fn get_investor_holdings(&self, params: Parameters<EntityParams>) -> ToolResult {
        let EntityParams { entity } = params.0;
        self.local(move |investor| investor.entity(&entity)).await
    }

    #[tool(
        title = "Search investors",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Search investor names in the KSEI ownership database."
    )]
    async fn search_investors(&self, params: Parameters<SearchParams>) -> ToolResult {
        let SearchParams { query, limit } = params.0;
        self.local(move |investor| {
            let limit = bounded_limit("limit", limit, SEARCH_LIMIT, MAX_SEARCH_LIMIT)?;
            let entities = investor.search(&query, limit)?;
            Ok(json!({ "entities": entities }))
        })
        .await
    }

    #[tool(
        title = "Ownership changes between releases",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Holder changes (new, exited, increased, decreased) between two KSEI \
release dates, optionally for one ticker. Rows come largest change first, one page at a time: \
`summary` covers all of them (counts by type, tickers with the most changes), and \
`next_offset` is the `offset` for the next page, or null after the last."
    )]
    async fn get_ownership_changes(&self, params: Parameters<ChangesParams>) -> ToolResult {
        let ChangesParams {
            from,
            to,
            ticker,
            limit,
            offset,
        } = params.0;
        self.local(move |investor| {
            let limit = bounded_limit("limit", limit, CHANGES_LIMIT, MAX_CHANGES_LIMIT).map_err(
                |error| match error {
                    IdxError::InvalidInput(message) => IdxError::InvalidInput(format!(
                        "{message}; page with `offset`, or use `summary` for an overview"
                    )),
                    other => other,
                },
            )?;
            let offset = offset.unwrap_or(0);
            let mut changes = investor.changes(&from, &to, ticker.as_deref())?;
            changes.sort_by(|a, b| {
                b.delta_bps
                    .abs()
                    .cmp(&a.delta_bps.abs())
                    .then_with(|| a.ticker_code.cmp(&b.ticker_code))
                    .then_with(|| a.entity_name.cmp(&b.entity_name))
            });
            let total = changes.len();
            let summary = changes_summary(&changes);
            let page: Vec<_> = changes.into_iter().skip(offset).take(limit).collect();
            let next_offset = (offset + page.len() < total).then_some(offset + page.len());
            Ok(json!({
                "from": from,
                "to": to,
                "total": total,
                "summary": summary,
                "offset": offset,
                "next_offset": next_offset,
                "changes": page,
            }))
        })
        .await
    }

    #[tool(
        title = "Ownership database status",
        annotations(read_only_hint = true, open_world_hint = false),
        description = "Ownership database status, read locally: whether it has data, the \
imported KSEI release dates, `latest_age_days` (days since the latest release's as-of date) \
and `newer_release_expected` (true once that is over 35 days, since KSEI publishes monthly). \
`next`, when present, is what to do about an empty or aging database."
    )]
    async fn ownership_status(&self) -> ToolResult {
        let investor = Investor::new(&self.config);
        let refresh = self.exposure.refresh();
        let public = self.exposure == Exposure::Public;
        self.blocking(move || {
            let mut status =
                ownership_freshness(investor.status()?, Utc::now().date_naive(), refresh)?;
            if public && let Some(fields) = status.as_object_mut() {
                fields.remove("db_path");
            }
            Ok(status)
        })
        .await
    }

    #[tool(
        title = "Update the ownership database",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        ),
        description = "Bring the local ownership database up to the published KSEI \
snapshot. It reads a small manifest first and downloads the snapshot (several MB, checksum \
verified) only when that is newer, so calling it again is a quick no-op. `action` says \
what happened (installed, updated, refreshed, no_change, or skipped_newer and skipped_diverged \
for a local database it left alone) and `reason` why."
    )]
    async fn ownership_sync(&self, params: Parameters<SyncParams>) -> ToolResult {
        let SyncParams { force } = params.0;
        let investor = Investor::new(&self.config);
        self.blocking(move || investor.sync(None, force)).await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for IdxServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("idx-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(instructions(self.exposure))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        match &self.hot {
            Some(hot) => self.hot_call(hot, request, context).await,
            None => self.route(request, context).await,
        }
    }
}

/// Results keyed by section, with failed sections under `errors`.
struct SectionReport {
    symbol: String,
    sections: Map<String, Value>,
    errors: Map<String, Value>,
    last_error: Option<IdxError>,
}

impl SectionReport {
    fn new(symbol: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            sections: Map::new(),
            errors: Map::new(),
            last_error: None,
        }
    }

    fn add(&mut self, name: &str, result: Result<Value, IdxError>) {
        match result {
            Ok(value) => {
                self.sections.insert(name.to_string(), value);
            }
            Err(err) => {
                self.errors
                    .insert(name.to_string(), Value::Object(error_body(&err)));
                self.last_error = Some(err);
            }
        }
    }

    fn finish(self) -> Result<Value, IdxError> {
        if self.sections.is_empty()
            && let Some(err) = self.last_error
        {
            return Err(err);
        }
        let mut out = Map::new();
        out.insert("symbol".into(), json!(self.symbol));
        out.extend(self.sections);
        if !self.errors.is_empty() {
            out.insert("errors".into(), Value::Object(self.errors));
        }
        Ok(Value::Object(out))
    }
}

fn describe_for_public(router: &mut ToolRouter<IdxServer>) {
    for (tool, description) in PUBLIC_DESCRIPTIONS {
        if let Some(route) = router.map.get_mut(tool) {
            route.attr.description = Some(description.into());
        }
    }
    if let Some(route) = router.map.get_mut("get_foreign_flow") {
        let schema = Arc::make_mut(&mut route.attr.input_schema);
        if let Some(source) = schema
            .get_mut("properties")
            .and_then(|properties| properties.get_mut("source"))
            .and_then(Value::as_object_mut)
        {
            source.insert("description".into(), json!(PUBLIC_FLOW_SOURCE));
            source.insert("enum".into(), json!([FlowSource::Ipot.as_str()]));
        }
    }
}

fn structured_argument_error(response: CallToolResponse) -> CallToolResponse {
    const PREFIX: &str = "failed to deserialize parameters:";
    let CallToolResponse::Complete(result) = &response else {
        return response;
    };
    if result.is_error != Some(true) || result.structured_content.is_some() {
        return response;
    }
    let Some(detail) = result
        .content
        .first()
        .and_then(|block| block.as_text())
        .and_then(|text| text.text.strip_prefix(PREFIX))
    else {
        return response;
    };
    let err = IdxError::InvalidInput(friendly_deserialization_detail(detail));
    CallToolResult::structured_error(Value::Object(error_body(&err))).into()
}

fn friendly_deserialization_detail(detail: &str) -> String {
    let mut message = detail.trim().to_string();
    for rust_uint in [
        "expected usize",
        "expected u64",
        "expected u32",
        "expected u16",
        "expected u8",
    ] {
        message = message.replace(rust_uint, "expected a non-negative whole number");
    }
    message
}

/// Starts idx-core's background sign-in and adds what the agent does next.
fn start_login(method: Option<LoginMethod>) -> Result<Value, IdxError> {
    let options = signin::Options {
        method: match method {
            None | Some(LoginMethod::Auto) => signin::Method::Auto,
            Some(LoginMethod::Browser) => signin::Method::Browser,
            Some(LoginMethod::Page) => signin::Method::Page,
        },
        port: None,
        page: signin::PageSettings::load()?,
        open_page: false,
    };
    let progress = signin::start_background(&options)?;
    let next = match (&progress.state, &progress.started) {
        (signin::State::SignedIn, _) => {
            "A stored session already works: nothing to sign in to. Call get_orderbook."
        }
        (_, signin::Started::Browser { .. }) => {
            "A browser window is open on Stockbit's sign-in page, on the machine running \
             idx-mcp. Ask the user to sign in there; never ask for their password. Then poll \
             stockbit_status until sign_in.state is signed_in or failed."
        }
        (_, signin::Started::Page { forward: None, .. }) => {
            "Give the user the URL as it is: it opens from their own browser. In a browser \
             signed in to stockbit.com, they follow the page's steps and paste anything it asks \
             for into the page, never into this chat; never ask for their password, the cookie \
             or a copied request. Then poll stockbit_status until sign_in.state is signed_in or \
             failed; the page closes when expires_in_secs runs out."
        }
        _ => {
            "Give the user the URL, and `forward` when their browser is on another machine: the \
             page is on idx-mcp's machine, so they run that command first. In a browser signed \
             in to stockbit.com, they follow the page's steps and paste anything it asks for \
             into the page, never into this chat; never ask for their password, the cookie or a \
             copied request. Then poll stockbit_status until sign_in.state is signed_in or \
             failed; the page closes when expires_in_secs runs out."
        }
    };
    let mut value = to_json(progress)?;
    value["next"] = json!(next);
    Ok(value)
}

/// The session's state, plus this server's sign-in when one has run.
fn login_status() -> Result<Value, IdxError> {
    let status = stockbit::session_status()?;
    let progress = signin::progress();
    let waiting = progress
        .as_ref()
        .is_some_and(|progress| matches!(progress.state, signin::State::Waiting));
    let next = match (status.logged_in, status.expired, waiting) {
        (true, _, _) | (false, _, true) => None,
        (false, true, false) => Some(
            "The stored Stockbit session has expired. Call stockbit_login and hand the user the \
             URL it returns; never ask for their password or the cookie.",
        ),
        (false, false, false) => Some(
            "There is no Stockbit session. Call stockbit_login and hand the user the URL it \
             returns; never ask for their password or the cookie.",
        ),
    };
    let mut value = to_json(status)?;
    if let Some(progress) = progress {
        value["sign_in"] = to_json(progress)?;
    }
    if let Some(next) = next {
        value["next"] = json!(next);
    }
    Ok(value)
}

fn for_mcp_clients(message: &str) -> String {
    message.replace(stockbit::auth::LOGIN_STEP, MCP_LOGIN_STEP)
}

async fn blocking<T, F>(f: F) -> ToolResult
where
    T: Serialize + Send + 'static,
    F: FnOnce() -> Result<T, IdxError> + Send + 'static,
{
    let (result, warnings) = tokio::task::spawn_blocking(move || {
        // idx-core warns on stderr, which the agent never sees; what this
        // call warns about (a fallback, a stale cache, a partial answer)
        // goes into its answer instead. The call runs on this thread.
        let warnings = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = {
            let warnings = warnings.clone();
            runtime::on_warning(move |message| {
                let message = for_mcp_clients(message);
                let mut warnings = warnings.borrow_mut();
                if !warnings.contains(&message) {
                    warnings.push(message);
                }
            })
        };
        let result = f().and_then(to_json);
        drop(sink);
        (result, warnings.take())
    })
    .await
    .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
    Ok(match result {
        Ok(value) => CallToolResult::structured(with_warnings(value, warnings)),
        Err(err) => CallToolResult::structured_error(with_warnings(
            Value::Object(error_body(&err)),
            warnings,
        )),
    })
}

/// Adds `warnings` to an answer when the call had any.
fn with_warnings(mut value: Value, warnings: Vec<String>) -> Value {
    if !warnings.is_empty()
        && let Some(object) = value.as_object_mut()
    {
        object.insert("warnings".into(), json!(warnings));
    }
    value
}

/// Per-symbol failures as error bodies carrying their symbol.
fn failures_json(failures: &[(String, IdxError)]) -> Vec<Value> {
    failures
        .iter()
        .map(|(symbol, err)| {
            let mut body = error_body(err);
            body.insert("symbol".into(), json!(symbol));
            Value::Object(body)
        })
        .collect()
}

fn input_error(message: String) -> ToolResult {
    let err = IdxError::InvalidInput(message);
    Ok(CallToolResult::structured_error(Value::Object(error_body(
        &err,
    ))))
}

/// An explicitly empty list is an input error, as in the CLI, rather than an
/// empty success an agent could mistake for data.
fn empty_input<T>(field: &str, values: &[T]) -> Option<ToolResult> {
    values
        .is_empty()
        .then(|| input_error(format!("{field} must not be empty")))
}

/// Non-empty, deduplicated (case-insensitively, first wins), and capped.
fn checked_symbols(symbols: Vec<String>) -> Result<Vec<String>, ToolResult> {
    if let Some(err) = empty_input("symbols", &symbols) {
        return Err(err);
    }
    let mut seen = std::collections::HashSet::new();
    let symbols: Vec<String> = symbols
        .into_iter()
        .filter(|symbol| seen.insert(symbol.trim().to_uppercase()))
        .collect();
    if symbols.len() > MAX_SYMBOLS {
        return Err(input_error(format!(
            "at most {MAX_SYMBOLS} symbols per call (got {})",
            symbols.len()
        )));
    }
    Ok(symbols)
}

/// Each section or analysis runs once, however often it is requested.
fn dedup_in_order<T: PartialEq + Copy>(values: &mut Vec<T>) {
    let mut seen = Vec::with_capacity(values.len());
    values.retain(|value| {
        let new = !seen.contains(value);
        if new {
            seen.push(*value);
        }
        new
    });
}

/// Counts by change type and the tickers with the most changes, so an agent
/// can answer an overview question without paging through every row.
fn changes_summary(changes: &[ChangeRow]) -> Value {
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_ticker: BTreeMap<&str, usize> = BTreeMap::new();
    for row in changes {
        let kind = serde_json::to_value(row.change_type)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default();
        *by_type.entry(kind).or_default() += 1;
        *by_ticker.entry(row.ticker_code.as_str()).or_default() += 1;
    }
    let tickers = by_ticker.len();
    let mut top: Vec<_> = by_ticker.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    top.truncate(CHANGES_TOP_TICKERS);
    json!({
        "by_type": by_type,
        "tickers": tickers,
        "top_tickers": top
            .into_iter()
            .map(|(ticker, changes)| json!({ "ticker": ticker, "changes": changes }))
            .collect::<Vec<_>>(),
    })
}

fn bounded_limit(
    field: &str,
    value: Option<usize>,
    default: usize,
    max: usize,
) -> Result<usize, IdxError> {
    match value.unwrap_or(default) {
        0 => Err(IdxError::InvalidInput(format!(
            "{field} must be at least 1"
        ))),
        n if n > max => Err(IdxError::InvalidInput(format!(
            "{field} must be at most {max} (got {n})"
        ))),
        n => Ok(n),
    }
}

fn json_of<T: Serialize>(result: Result<T, IdxError>) -> Result<Value, IdxError> {
    result.and_then(to_json)
}

fn to_json<T: Serialize>(value: T) -> Result<Value, IdxError> {
    serde_json::to_value(value).map_err(|err| IdxError::ParseError(err.to_string()))
}

/// The CLI's JSON error shape: `{error, code, message}`.
fn error_body(err: &IdxError) -> Map<String, Value> {
    let mut body = Map::new();
    body.insert("error".into(), json!(true));
    body.insert("code".into(), json!(err.code().to_string()));
    body.insert("message".into(), json!(for_mcp_clients(&err.to_string())));
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(latest: Option<&str>) -> OwnershipStatus {
        OwnershipStatus {
            db_path: "ownership.db".to_string(),
            populated: latest.is_some(),
            latest_as_of_date: latest.map(|date| date.parse().unwrap()),
            releases: Vec::new(),
        }
    }

    fn freshness(latest: Option<&str>, today: &str, allow_sync: bool) -> Value {
        refreshed_by(latest, today, Exposure::Local { allow_sync }.refresh())
    }

    fn refreshed_by(latest: Option<&str>, today: &str, refresh: OwnershipRefresh) -> Value {
        ownership_freshness(status(latest), today.parse().unwrap(), refresh).unwrap()
    }

    mod properties {
        use chrono::{Days, NaiveDate};
        use idx_core::investor::NEWER_RELEASE_EXPECTED_AFTER_DAYS;
        use proptest::prelude::*;

        use super::*;

        fn day() -> impl Strategy<Value = NaiveDate> {
            (0..20_000u64)
                .prop_map(|offset| NaiveDate::from_ymd_opt(2000, 1, 1).unwrap() + Days::new(offset))
        }

        proptest! {
            #[test]
            fn next_appears_exactly_when_the_database_is_empty_or_a_release_is_due(
                latest in proptest::option::weighted(0.9, day()),
                age_days in prop_oneof![3 => 30..=40i64, 1 => -400..20_000i64],
                later_by in 0..400u64,
                refresh in prop_oneof![
                    Just(OwnershipRefresh::SyncTool),
                    Just(OwnershipRefresh::LocalCli),
                    Just(OwnershipRefresh::ServerOperator),
                ],
            ) {
                let today = latest.unwrap_or(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap())
                    + chrono::Duration::days(age_days);
                let as_of = latest.map(|date| date.to_string());
                let status = status(as_of.as_deref());
                let age = status.latest_age_days(today);
                prop_assert_eq!(age, latest.map(|date| (today - date).num_days()));
                let later_age = status.latest_age_days(today + Days::new(later_by));
                prop_assert!(later_age >= age, "a later day made the release younger: {:?} then {:?}", age, later_age);

                let value = ownership_freshness(status, today, refresh).unwrap();
                let due = age.is_some_and(|age| age > NEWER_RELEASE_EXPECTED_AFTER_DAYS);
                prop_assert_eq!(&value["newer_release_expected"], &json!(due));
                prop_assert_eq!(&value["latest_age_days"], &json!(age));
                let next = value.get("next").and_then(Value::as_str);
                prop_assert_eq!(next.is_some(), latest.is_none() || due, "{}", value);
                if let Some(next) = next {
                    prop_assert_eq!(
                        next.contains("ownership_sync"),
                        refresh == OwnershipRefresh::SyncTool,
                        "next names the sync tool only when this server serves it: {}",
                        next
                    );
                    prop_assert_eq!(
                        next.contains("idx ownership sync") || next.contains("--allow-sync"),
                        refresh == OwnershipRefresh::LocalCli,
                        "only a local server sends the user to the CLI: {}",
                        next
                    );
                }
            }
        }
    }

    #[test]
    fn a_release_within_its_month_needs_no_next_step() {
        let current = freshness(Some("2026-10-30"), "2026-12-04", true);
        assert_eq!(current["latest_age_days"], 35);
        assert_eq!(current["newer_release_expected"], false);
        assert!(current.get("next").is_none(), "{current}");
    }

    #[test]
    fn an_aging_release_names_the_step_this_server_allows() {
        let allowed = freshness(Some("2026-10-30"), "2026-12-05", true);
        assert_eq!(allowed["latest_age_days"], 36);
        assert_eq!(allowed["newer_release_expected"], true);
        let next = allowed["next"].as_str().unwrap();
        assert!(
            next.contains("36 days") && next.contains("call ownership_sync"),
            "{next}"
        );

        let withheld = freshness(Some("2026-10-30"), "2026-12-05", false);
        let next = withheld["next"].as_str().unwrap();
        assert!(next.contains("idx ownership sync"), "{next}");
        assert!(!next.contains("call ownership_sync"), "{next}");
    }

    #[test]
    fn an_empty_database_has_no_age_and_says_how_to_fill_it() {
        let empty = freshness(None, "2026-12-05", true);
        assert!(empty["latest_age_days"].is_null(), "{empty}");
        assert_eq!(empty["newer_release_expected"], false);
        assert!(
            empty["next"]
                .as_str()
                .unwrap()
                .contains("call ownership_sync")
        );
        let withheld = freshness(None, "2026-12-05", false);
        assert!(withheld["next"].as_str().unwrap().contains("--allow-sync"));
    }

    #[test]
    fn a_public_server_never_sends_the_user_to_the_cli() {
        for latest in [None, Some("2026-10-30")] {
            let public = refreshed_by(latest, "2026-12-05", OwnershipRefresh::ServerOperator);
            let next = public["next"].as_str().unwrap();
            for local_step in ["ownership_sync", "idx ownership", "--allow-sync"] {
                assert!(!next.contains(local_step), "{next}");
            }
        }
    }

    #[test]
    fn instructions_only_name_the_sync_tool_when_it_is_served() {
        let synced = instructions(Exposure::Local { allow_sync: true });
        let withheld = instructions(Exposure::Local { allow_sync: false });
        let public = instructions(Exposure::Public);
        assert!(synced.contains(
            "call \
ownership_sync before answering"
        ));
        assert!(!withheld.contains("call ownership_sync"));
        assert!(withheld.contains("idx ownership sync"));
        for local_only in [
            "Stockbit",
            "stockbit",
            "ownership_sync",
            "idx ownership sync",
        ] {
            assert!(!public.contains(local_only), "{local_only}: {public}");
        }
        for text in [synced, withheld, public] {
            assert!(text.len() < 2000, "clients cut long instructions short");
        }
    }

    #[tokio::test]
    async fn warnings_from_parallel_sections_reach_the_answer_once_in_section_order() {
        let sections = ["profile", "financials", "earnings", "news"];
        let answer = blocking(move || {
            let callers = std::thread::current().id();
            let on_workers = runtime::fan_out(&sections, SECTION_THREADS, |section| {
                std::thread::sleep(std::time::Duration::from_millis(match *section {
                    "profile" => 60,
                    _ => 5,
                }));
                runtime::warn(format!("{section} served stale"));
                runtime::warn("MSN is slow today");
                std::thread::current().id() != callers
            });
            Ok(json!({ "on_workers": on_workers }))
        })
        .await
        .unwrap();
        let body = answer.structured_content.expect("a structured answer");
        assert_eq!(
            body["on_workers"],
            json!([true, true, true, true]),
            "{body}"
        );
        assert_eq!(
            body["warnings"],
            json!([
                "profile served stale",
                "MSN is slow today",
                "financials served stale",
                "earnings served stale",
                "news served stale",
            ]),
            "{body}"
        );
    }

    #[test]
    fn every_call_uses_the_one_idx_the_server_built() {
        let shared = SharedIdx::new(CoreConfig::default());
        let first = shared.get().unwrap();
        let later: Vec<Arc<Idx>> = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| shared.get().unwrap()))
                .collect();
            calls.into_iter().map(|call| call.join().unwrap()).collect()
        });
        assert!(later.iter().all(|idx| Arc::ptr_eq(idx, &first)));
    }

    #[test]
    fn a_public_server_withholds_sync_and_every_stockbit_tool() {
        let withheld = Exposure::Public.withheld_tools();
        assert_eq!(withheld.len(), 1 + STOCKBIT_TOOLS.len());
        assert!(withheld.contains(&SYNC_TOOL));
        assert!(STOCKBIT_TOOLS.iter().all(|tool| withheld.contains(tool)));
        assert_eq!(
            Exposure::Local { allow_sync: true }.withheld_tools(),
            Vec::<&str>::new()
        );
    }
}
