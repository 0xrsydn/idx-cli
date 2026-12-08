use crate::output::style::Paint;
use crate::output::text::{cell, painted, terminal_safe, truncate_chars};
use comfy_table::{Cell, Color, ContentArrangement, Table, presets::UTF8_FULL};

use idx_core::analysis::bandar::{
    ACCUMULATION_BPS, BIG_BPS, BandarReport, BandarSignal, METHOD as BANDAR_METHOD,
};
use idx_core::analysis::fundamental::{
    FundamentalReport, GrowthReport, RiskReport, ValuationReport,
};
use idx_core::analysis::report::TechnicalReport;
use idx_core::analysis::signals::Signal;
use idx_core::api::types::{
    BookLevel, CompanyProfile, EarningsData, EarningsReport, FinancialStatements, InsightData,
    Intraday, NewsItem, Ohlc, OrderBook, Price, Quote, SentimentData, StatementKind,
    StatementSection, StatementUnit,
};
use idx_core::broker::types::{BrokerBoard, BrokerFlow, BrokerInvestor, BrokerKind, BrokerSummary};
use idx_core::corporate::types::{ActionKind, CalendarRange, CorporateAction, DateRange};
use idx_core::error::IdxError;
use idx_core::flow::types::{FlowSource, ForeignFlow};
use idx_core::movements::types::{
    MovementAction, MovementList, MovementSource, ShareholderMovement,
};

fn group_thousands(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn format_idr(value: i64) -> String {
    let sign = if value.is_negative() { "-" } else { "" };
    format!("{sign}{}", format_u64(value.unsigned_abs()))
}

pub fn format_quote_price(price: Price) -> String {
    let sign = if price.is_negative() { "-" } else { "" };
    let whole = format_u64(price.whole_units().unsigned_abs());
    match price.fraction_digits() {
        Some(digits) => format!("{sign}{whole}.{digits}"),
        None => format!("{sign}{whole}"),
    }
}

pub fn format_u64(value: u64) -> String {
    group_thousands(&value.to_string())
}

fn format_52w_range_bar(position: Option<f64>) -> String {
    let Some(pos) = position else {
        return "-".to_string();
    };

    let clamped = pos.clamp(0.0, 1.0);
    let filled = (clamped * 10.0).round() as usize;
    format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled))
}

pub fn print_screener(quotes: &[Quote], no_color: bool) -> Result<(), IdxError> {
    if quotes.is_empty() {
        println!("No stocks matched this screen.");
        return Ok(());
    }
    print_quotes(quotes, no_color)
}

pub fn print_quotes(quotes: &[Quote], no_color: bool) -> Result<(), IdxError> {
    let with_dividend_yield = quotes.iter().any(|q| q.dividend_yield_pct.is_some());
    let mut header = vec![
        "SYMBOL",
        "PRICE",
        "CHG",
        "CHG%",
        "VOLUME",
        "MKT CAP",
        "52W RANGE",
    ];
    if with_dividend_yield {
        header.push("DIV YIELD");
    }
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header);

    for q in quotes {
        let pct_cell = pct_cell(q.change_pct, no_color);
        let mut row = vec![
            cell(&q.symbol),
            cell(format_quote_price(q.price)),
            cell(
                q.change
                    .map(|c| format!("{c:+}"))
                    .unwrap_or_else(|| "-".to_string()),
            ),
            pct_cell,
            cell(q.volume.map(format_u64).unwrap_or_else(|| "-".to_string())),
            cell(market_cap_cell(q)),
            cell(format_52w_range_bar(q.week52_position)),
        ];
        if with_dividend_yield {
            row.push(cell(
                q.dividend_yield_pct
                    .map(|pct| format!("{pct:.2}%"))
                    .unwrap_or_else(|| "-".to_string()),
            ));
        }
        table.add_row(row);
    }

    println!("{table}");
    for note in stale_quote_notes(quotes, chrono::Utc::now()) {
        println!("{}", terminal_safe(&note));
    }
    Ok(())
}

/// A quote whose last trade is over a week old is almost always a suspended
/// stock; say so under the table instead of letting it pass as current. One
/// from before the latest session is usually the provider lagging the close.
fn stale_quote_notes(quotes: &[Quote], now: chrono::DateTime<chrono::Utc>) -> Vec<String> {
    quotes
        .iter()
        .filter_map(|q| {
            let Some(as_of) = q.as_of else {
                return q.behind_session.then(|| {
                    format!(
                        "Note: {} has no last trade in the latest IDX session; \
                         this price may be out of date.",
                        q.symbol
                    )
                });
            };
            if q.last_traded_over_a_week_before(now) {
                Some(format!(
                    "Note: {} last traded on {}; this price is not current.",
                    q.symbol,
                    as_of.date_naive()
                ))
            } else if q.behind_session {
                Some(format!(
                    "Note: {} last traded on {}, before the latest IDX session; \
                     this price may be out of date.",
                    q.symbol,
                    as_of.date_naive()
                ))
            } else {
                None
            }
        })
        .collect()
}

fn pct_cell(change_pct: Option<f64>, no_color: bool) -> Cell {
    match change_pct {
        None => cell("-"),
        Some(pct) if no_color => cell(format!("{pct:+.2}%")),
        Some(pct) if pct >= 0.0 => cell(format!("{pct:+.2}%")).fg(Color::Green),
        Some(pct) => cell(format!("{pct:+.2}%")).fg(Color::Red),
    }
}

/// Printed under every Stockbit table: what the data is and is not.
const STOCKBIT_SOURCE_NOTE: &str = "Source: Stockbit's public page, delayed at least 10 \
minutes (Stockbit's terms); bid/offer only while the market is open.";
/// Under `--provider stockbit` quotes, which may come from either source.
const STOCKBIT_QUOTE_NOTE: &str = "Source: Stockbit, your session when logged in (`idx \
stockbit status`), else its public page, delayed at least 10 minutes (Stockbit's terms); \
bid/offer only while the market is open.";
/// Under the order book, which comes from the user's own session.
const STOCKBIT_SESSION_NOTE: &str =
    "Source: your Stockbit session; for personal, non-commercial use (Stockbit's terms).";

fn opt_idr(value: Option<i64>) -> String {
    value.map(format_idr).unwrap_or_else(|| "-".to_string())
}

fn market_cap_cell(q: &Quote) -> String {
    match (q.market_cap, q.market_cap_currency.as_deref()) {
        (None, _) => "-".to_string(),
        (Some(cap), None) => format_u64(cap),
        (Some(cap), Some(currency)) => format!("{} {currency}", format_u64(cap)),
    }
}

fn opt_quote_price(value: Option<Price>) -> String {
    value
        .map(format_quote_price)
        .unwrap_or_else(|| "-".to_string())
}

fn wib_minute(time: chrono::DateTime<chrono::FixedOffset>) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

/// Quotes from `--provider stockbit`: Stockbit has no market cap or 52-week
/// range, but a best bid/offer and the market's state.
pub fn print_stockbit_quotes(quotes: &[Quote], no_color: bool) -> Result<(), IdxError> {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "SYMBOL", "PRICE", "CHG", "CHG%", "VOLUME", "BID", "OFFER", "MARKET", "AS OF",
        ]);
    for q in quotes {
        table.add_row(vec![
            cell(&q.symbol),
            cell(format_quote_price(q.price)),
            cell(
                q.change
                    .map(|c| format!("{c:+}"))
                    .unwrap_or_else(|| "-".to_string()),
            ),
            pct_cell(q.change_pct, no_color),
            cell(q.volume.map(format_u64).unwrap_or_else(|| "-".to_string())),
            cell(opt_quote_price(q.bid)),
            cell(opt_quote_price(q.offer)),
            cell(
                q.market_status
                    .as_deref()
                    .map(market_words)
                    .unwrap_or_else(|| "-".to_string()),
            ),
            cell(q.as_of.map(wib_minute).unwrap_or_else(|| "-".to_string())),
        ]);
    }
    println!("{table}");
    for q in quotes {
        if let Some(note) = &q.session_note {
            println!(
                "Note: {}: {}",
                terminal_safe(&q.symbol),
                terminal_safe(note)
            );
        }
    }
    for note in stale_quote_notes(quotes, chrono::Utc::now()) {
        println!("{}", terminal_safe(&note));
    }
    println!("{STOCKBIT_QUOTE_NOTE}");
    Ok(())
}

/// Minutes listed under the intraday chart.
const INTRADAY_TAIL: usize = 5;
/// Widest the intraday sparkline gets, in characters.
const SPARKLINE_WIDTH: usize = 60;

pub fn print_intraday(day: &Intraday, no_color: bool) -> Result<(), IdxError> {
    let q = &day.quote;
    let change = match (q.change, q.change_pct) {
        (Some(c), Some(p)) => format!(" {c:+} ({p:+.2}%)"),
        (Some(c), None) => format!(" {c:+}"),
        _ => String::new(),
    };
    let change = match q.change {
        _ if no_color || change.is_empty() => change,
        Some(c) if !c.is_negative() => change.green(),
        _ => change.red(),
    };
    println!(
        "{}{change}",
        format!(
            "{} {}",
            terminal_safe(&q.symbol),
            format_quote_price(q.price)
        )
        .bold()
    );
    let mut facts = vec![
        format!("prev close {}", opt_quote_price(q.prev_close)),
        format!(
            "volume {}",
            q.volume.map(format_u64).unwrap_or_else(|| "-".to_string())
        ),
        format!(
            "market {}",
            terminal_safe(q.market_status.as_deref().unwrap_or("unknown"))
        ),
    ];
    if let Some(as_of) = q.as_of {
        facts.push(format!("last trade {} WIB", wib_minute(as_of)));
    }
    println!("{}", facts.join(" · "));
    if q.bid.is_some() || q.offer.is_some() {
        println!(
            "bid {} · offer {}",
            opt_quote_price(q.bid),
            opt_quote_price(q.offer)
        );
    }
    if let Some(note) = &q.session_note {
        println!("Note: {}", terminal_safe(note));
    }
    for note in stale_quote_notes(std::slice::from_ref(q), chrono::Utc::now()) {
        println!("{}", terminal_safe(&note));
    }

    let prices: Vec<f64> = day.points.iter().map(|p| p.price).collect();
    if let (Some(first), Some(last)) = (day.points.first(), day.points.last()) {
        let (low, high) = prices
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        println!();
        println!("{}", sparkline(&prices, SPARKLINE_WIDTH));
        println!(
            "{} to {} WIB · low {} · high {} · {} minutes",
            first.time.format("%H:%M"),
            last.time.format("%H:%M"),
            format_price(low),
            format_price(high),
            day.points.len()
        );
        let mut table = Table::new();
        table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["TIME", "PRICE"]);
        let start = day.points.len().saturating_sub(INTRADAY_TAIL);
        for point in &day.points[start..] {
            table.add_row(vec![
                cell(point.time.format("%H:%M")),
                cell(format_price(point.price)),
            ]);
        }
        println!("{table}");
    } else if q.session_note.is_none() {
        println!("No trades this session.");
    }
    println!("{STOCKBIT_SOURCE_NOTE}");
    Ok(())
}

/// Stockbit's market state for people: `STATE_NAME_MARKET_CLOSED` reads
/// `closed`, `STATE_NAME_BREAK` `break`, `STATE_NAME_SESSION_2` `session 2`.
fn market_words(state: &str) -> String {
    state
        .strip_prefix("STATE_NAME_MARKET_")
        .or_else(|| state.strip_prefix("STATE_NAME_"))
        .unwrap_or(state)
        .replace('_', " ")
        .to_lowercase()
}

pub fn print_orderbook(book: &OrderBook, no_color: bool) -> Result<(), IdxError> {
    let change = match (book.change, book.change_pct) {
        (Some(c), Some(p)) => format!(" {c:+} ({p:+.2}%)"),
        (Some(c), None) => format!(" {c:+}"),
        _ => String::new(),
    };
    let change = match book.change {
        _ if no_color || change.is_empty() => change,
        Some(c) if !c.is_negative() => change.green(),
        _ => change.red(),
    };
    let name = book
        .name
        .as_deref()
        .map(|n| format!(" {}", terminal_safe(n)))
        .unwrap_or_default();
    println!(
        "{}{change}",
        format!(
            "{}{name} {}",
            terminal_safe(&book.symbol),
            format_quote_price(book.price)
        )
        .bold()
    );
    let count = |v: Option<u64>| v.map(format_u64).unwrap_or_else(|| "-".to_string());
    let opt_price = |v: Option<Price>| v.map(format_quote_price).unwrap_or_else(|| "-".to_string());
    println!(
        "prev close {} · open {} · high {} · low {} · volume {} · value {} · {} trades",
        opt_price(book.prev_close),
        opt_price(book.open),
        opt_price(book.high),
        opt_price(book.low),
        count(book.volume),
        count(book.value),
        count(book.frequency)
    );
    if book.foreign_buy.is_some() || book.foreign_sell.is_some() {
        println!(
            "foreign buy {} · sell {} · net {}",
            opt_idr(book.foreign_buy),
            opt_idr(book.foreign_sell),
            opt_idr(book.foreign_net)
        );
    }
    match book.market_status.as_deref() {
        Some(state) if idx_core::api::stockbit::exodus::is_trading(state) => {
            println!("market open ({})", terminal_safe(&market_words(state)))
        }
        Some(state) => println!(
            "market {}: the book as the market left it",
            terminal_safe(&market_words(state))
        ),
        None => println!("market state unknown: the book may not be live"),
    }
    if let Some(note) = &book.session_note {
        println!("Note: {}", terminal_safe(note));
    }
    if book.bids.is_empty() && book.offers.is_empty() {
        println!("No bids or offers.");
    } else {
        let mut table = Table::new();
        table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["ORDERS", "LOTS", "BID", "OFFER", "LOTS", "ORDERS"]);
        let side = |level: Option<&BookLevel>| match level {
            Some(l) => [
                format_u64(l.orders),
                format_u64(l.shares / 100),
                format_idr(l.price),
            ],
            None => ["".to_string(), "".to_string(), "".to_string()],
        };
        for i in 0..book.bids.len().max(book.offers.len()) {
            let [bid_orders, bid_lots, bid] = side(book.bids.get(i));
            let [offer_orders, offer_lots, offer] = side(book.offers.get(i));
            table.add_row(vec![
                cell(bid_orders),
                cell(bid_lots),
                cell(bid),
                cell(offer),
                cell(offer_lots),
                cell(offer_orders),
            ]);
        }
        println!("{table}");
    }
    println!("{STOCKBIT_SESSION_NOTE}");
    Ok(())
}

/// Whole Rupiah for stocks, two decimals for an index level.
fn format_price(price: f64) -> String {
    let cents = (price * 100.0).round() as i64;
    if cents % 100 == 0 {
        format_idr(cents / 100)
    } else {
        format!("{}.{:02}", format_idr(cents / 100), (cents % 100).abs())
    }
}

/// One block per bucket of points (the bucket's last price), scaled from the
/// lowest to the highest price.
fn sparkline(prices: &[f64], width: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let width = width.min(prices.len());
    if width == 0 {
        return String::new();
    }
    let (low, high) = prices
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    (1..=width)
        .map(|i| {
            let price = prices[i * prices.len() / width - 1];
            if high > low {
                BARS[((price - low) / (high - low) * 7.0).round() as usize]
            } else {
                BARS[3]
            }
        })
        .collect()
}

pub fn print_history(symbol: &str, history: &[Ohlc]) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("History for {}", terminal_safe(symbol)).bold()
    );
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["DATE", "OPEN", "HIGH", "LOW", "CLOSE", "VOLUME"]);
    for item in history {
        let date = if item.partial {
            format!("{} (partial)", item.date)
        } else {
            item.date.to_string()
        };
        table.add_row(vec![
            cell(date),
            cell(format_quote_price(item.open)),
            cell(format_quote_price(item.high)),
            cell(format_quote_price(item.low)),
            cell(format_quote_price(item.close)),
            cell(format_u64(item.volume)),
        ]);
    }
    println!("{table}");
    Ok(())
}

pub fn print_technical(report: &TechnicalReport, no_color: bool) -> Result<(), IdxError> {
    println!(
        "{}",
        format!(
            "Technical Analysis for {} ({})",
            terminal_safe(&report.symbol),
            report.as_of
        )
        .bold()
    );

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["METRIC", "VALUE", "SIGNAL"]);

    table.add_row(vec![
        cell("Current Price"),
        cell(format_quote_price(report.current_price)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("SMA 20"),
        cell(format_idr_option(report.sma20)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("SMA 50"),
        cell(format_idr_option(report.sma50)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("SMA 200"),
        cell(format_idr_option(report.sma200)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("RSI (14)"),
        cell(format_float(report.rsi14, 2)),
        painted(format_signal(report.signals.rsi, no_color, false)),
    ]);
    table.add_row(vec![
        cell("MACD (12,26,9)"),
        cell(format!(
            "{}/{}/{}",
            format_float(report.macd.line, 2),
            format_float(report.macd.signal, 2),
            format_float(report.macd.histogram, 2)
        )),
        painted(format_signal(report.signals.macd, no_color, false)),
    ]);
    table.add_row(vec![
        cell("Trend"),
        cell(trend_context(report)),
        painted(format_signal(report.signals.trend, no_color, false)),
    ]);
    table.add_row(vec![
        cell("Volume Ratio (20)"),
        cell(format_volume_ratio(report)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("Overall Signal"),
        cell("-"),
        painted(format_signal(report.signals.overall, no_color, true)),
    ]);

    println!("{table}");
    if report.behind_session {
        println!(
            "Note: {} last traded on {}, before the latest IDX session; this report ends there.",
            terminal_safe(&report.symbol),
            report.as_of
        );
    }
    Ok(())
}

pub fn print_growth(symbol: &str, report: &GrowthReport, no_color: bool) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("Growth Analysis for {}", terminal_safe(symbol)).bold()
    );

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["METRIC", "VALUE", "SIGNAL"]);

    table.add_row(vec![
        cell("Revenue Growth"),
        cell(format_pct(report.revenue_growth_pct)),
        painted(format_growth_signal(&report.revenue_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("Earnings Growth"),
        cell(format_pct(report.earnings_growth_pct)),
        painted(format_growth_signal(&report.earnings_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("Overall"),
        cell("-"),
        painted(format_growth_signal(&report.overall_signal, no_color)),
    ]);

    println!("{table}");
    Ok(())
}

pub fn print_valuation(
    symbol: &str,
    report: &ValuationReport,
    no_color: bool,
) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("Valuation Analysis for {}", terminal_safe(symbol)).bold()
    );

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["METRIC", "VALUE", "SIGNAL"]);

    table.add_row(vec![
        cell("P/E (Trailing)"),
        cell(format_opt_f64(report.pe_trailing, 2)),
        painted(format_valuation_signal(&report.pe_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("P/E (Forward)"),
        cell(format_opt_f64(report.pe_forward, 2)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("Price/Book"),
        cell(format_opt_f64(report.pb, 2)),
        painted(format_valuation_signal(&report.pb_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("ROE"),
        cell(format_pct(report.roe_pct)),
        painted(format_valuation_signal(&report.roe_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("Net Margin"),
        cell(format_pct(report.net_margin_pct)),
        painted(format_valuation_signal(&report.margin_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("EV/EBITDA"),
        cell(format_opt_f64(report.ev_ebitda, 2)),
        painted(format_valuation_signal(&report.ev_ebitda_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("Overall"),
        cell("-"),
        painted(format_valuation_signal(&report.overall_signal, no_color)),
    ]);

    println!("{table}");
    Ok(())
}

pub fn print_risk(symbol: &str, report: &RiskReport, no_color: bool) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("Risk Analysis for {}", terminal_safe(symbol)).bold()
    );

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["METRIC", "VALUE", "SIGNAL"]);

    table.add_row(vec![
        cell("Debt/Equity"),
        cell(
            report
                .debt_to_equity_pct
                .map(|pct| format!("{pct:.2}%"))
                .unwrap_or_else(|| "-".to_string()),
        ),
        painted(format_risk_signal(&report.de_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("Current Ratio"),
        cell(format_opt_f64(report.current_ratio, 2)),
        painted(format_risk_signal(&report.current_ratio_signal, no_color)),
    ]);
    table.add_row(vec![
        cell("ROA"),
        cell(format_pct(report.roa_pct)),
        cell("-"),
    ]);
    table.add_row(vec![
        cell("Overall"),
        cell("-"),
        painted(format_risk_signal(&report.overall_signal, no_color)),
    ]);

    println!("{table}");
    Ok(())
}

pub fn print_fundamental(report: &FundamentalReport, no_color: bool) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("Fundamental Analysis for {}", terminal_safe(&report.symbol)).bold()
    );
    println!();
    print_growth(&report.symbol, &report.growth, no_color)?;
    println!();
    print_valuation(&report.symbol, &report.valuation, no_color)?;
    println!();
    print_risk(&report.symbol, &report.risk, no_color)?;
    println!();
    println!(
        "{} {}",
        "Overall Signal:".bold(),
        format_growth_signal(&report.overall_signal, no_color)
    );
    Ok(())
}

pub fn print_compare(reports: &[FundamentalReport], no_color: bool) -> Result<(), IdxError> {
    println!("{}", "Fundamental Comparison".bold());

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic);

    let mut header = vec![cell("METRIC")];
    header.extend(reports.iter().map(|report| cell(&report.symbol)));
    table.set_header(header);

    add_compare_row(
        &mut table,
        "Symbol",
        reports
            .iter()
            .map(|report| terminal_safe(&report.symbol))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "Overall",
        reports
            .iter()
            .map(|report| format_growth_signal(&report.overall_signal, no_color))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "Growth",
        reports
            .iter()
            .map(|report| format_growth_signal(&report.growth.overall_signal, no_color))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "Valuation",
        reports
            .iter()
            .map(|report| format_valuation_signal(&report.valuation.overall_signal, no_color))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "Risk",
        reports
            .iter()
            .map(|report| format_risk_signal(&report.risk.overall_signal, no_color))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "P/E",
        reports
            .iter()
            .map(|report| format_opt_f64(report.valuation.pe_trailing, 2))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "ROE",
        reports
            .iter()
            .map(|report| format_pct(report.valuation.roe_pct))
            .collect::<Vec<_>>(),
    );
    add_compare_row(
        &mut table,
        "Revenue Growth",
        reports
            .iter()
            .map(|report| format_pct(report.growth.revenue_growth_pct))
            .collect::<Vec<_>>(),
    );

    println!("{table}");
    Ok(())
}

fn format_idr_option(value: Option<f64>) -> String {
    value
        .map(|v| format_idr(v.round() as i64))
        .unwrap_or_else(|| "-".to_string())
}

fn format_float(value: Option<f64>, precision: usize) -> String {
    value
        .map(|v| format!("{v:.precision$}"))
        .unwrap_or_else(|| "-".to_string())
}

fn format_idr_option_from_f64(value: Option<f64>) -> String {
    value
        .map(|v| format_idr(v.round() as i64))
        .unwrap_or_else(|| "-".to_string())
}

fn format_table_date(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }

    trimmed.split('T').next().unwrap_or(trimmed).to_string()
}

fn format_table_date_option(value: Option<&str>) -> String {
    value
        .filter(|raw| !raw.trim().is_empty())
        .map(format_table_date)
        .unwrap_or_else(|| "-".to_string())
}

fn humanize_metric_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();

    for (idx, ch) in chars.iter().enumerate() {
        if matches!(ch, '_' | '-' | ' ') {
            if !current.is_empty() {
                words.push(current);
                current = String::new();
            }
            continue;
        }

        let next = chars.get(idx + 1).copied();
        let boundary = current.chars().last().is_some_and(|prev| {
            (prev.is_ascii_lowercase() && ch.is_ascii_uppercase())
                || (prev.is_ascii_alphabetic() && ch.is_ascii_digit())
                || (prev.is_ascii_digit() && ch.is_ascii_alphabetic())
                || (prev.is_ascii_uppercase()
                    && ch.is_ascii_uppercase()
                    && next.is_some_and(|next_ch| next_ch.is_ascii_lowercase()))
        });

        if boundary {
            words.push(current);
            current = String::new();
        }

        current.push(*ch);
    }

    if !current.is_empty() {
        words.push(current);
    }

    words
        .iter()
        .map(|word| humanize_metric_word(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn humanize_metric_word(word: &str) -> String {
    let upper = word.to_ascii_uppercase();
    match upper.as_str() {
        "EPS" | "DPS" | "EBIT" | "EBITDA" | "GAAP" | "IDR" | "CIQ" => upper,
        _ if word.chars().all(|ch| ch.is_ascii_uppercase()) && word.len() <= 4 => word.to_string(),
        _ => {
            let mut chars = word.chars();
            let first = chars.next().unwrap_or_default().to_ascii_uppercase();
            format!("{first}{}", chars.as_str().to_ascii_lowercase())
        }
    }
}

fn format_earnings_period(period: &str) -> String {
    let trimmed = period.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }

    if trimmed.len() == 4 && trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return format!("FY{trimmed}");
    }

    if trimmed.len() == 6
        && trimmed.is_ascii()
        && trimmed.starts_with('Q')
        && trimmed[1..].bytes().all(|byte| byte.is_ascii_digit())
    {
        return format!("{} {}", &trimmed[..2], &trimmed[2..]);
    }

    trimmed.to_string()
}

fn format_opt_f64(value: Option<f64>, precision: usize) -> String {
    format_float(value, precision)
}

fn format_pct(value: Option<f64>) -> String {
    value
        .map(|v| format!("{v:+.2}%"))
        .unwrap_or_else(|| "-".to_string())
}

fn format_signal(signal: Signal, no_color: bool, uppercase: bool) -> String {
    let label = if uppercase {
        signal_label_upper(signal)
    } else {
        signal_label(signal)
    };

    if no_color {
        return label.to_string();
    }

    match signal {
        Signal::Bullish => label.green().to_string(),
        Signal::Bearish => label.red().to_string(),
        Signal::Neutral => label.yellow().to_string(),
    }
}

fn signal_label(signal: Signal) -> &'static str {
    match signal {
        Signal::Bullish => "Bullish",
        Signal::Bearish => "Bearish",
        Signal::Neutral => "Neutral",
    }
}

fn signal_label_upper(signal: Signal) -> &'static str {
    match signal {
        Signal::Bullish => "BULLISH",
        Signal::Bearish => "BEARISH",
        Signal::Neutral => "NEUTRAL",
    }
}

fn trend_context(report: &TechnicalReport) -> String {
    match (report.sma50, report.sma200) {
        (Some(sma50), Some(sma200)) => format!(
            "{} vs SMA50 {}, SMA200 {}",
            format_quote_price(report.current_price),
            format_idr(sma50.round() as i64),
            format_idr(sma200.round() as i64)
        ),
        _ => "Trend unavailable (need at least 200 daily candles)".to_string(),
    }
}

fn format_volume_ratio(report: &TechnicalReport) -> String {
    match (report.volume.ratio20, report.volume.average20) {
        (Some(ratio), Some(avg)) => format!(
            "{ratio:.2}x ({} vs {} avg)",
            format_u64(report.volume.current),
            format_u64(avg.round() as u64)
        ),
        _ => "-".to_string(),
    }
}

fn format_growth_signal(signal: &str, no_color: bool) -> String {
    format_text_signal(
        signal,
        no_color,
        &["strong", "moderate", "growing", "healthy"],
        &["contracting", "declining", "shrinking", "weak"],
    )
}

fn format_valuation_signal(signal: &str, no_color: bool) -> String {
    format_text_signal(
        signal,
        no_color,
        &["deep value", "undervalued", "excellent", "strong"],
        &["expensive", "negative"],
    )
}

fn format_risk_signal(signal: &str, no_color: bool) -> String {
    format_text_signal(
        signal,
        no_color,
        &["conservative", "strong", "adequate", "low risk"],
        &["highly leveraged", "weak", "high risk", "negative equity"],
    )
}

fn format_text_signal(
    signal: &str,
    no_color: bool,
    positive: &[&str],
    negative: &[&str],
) -> String {
    let label = terminal_safe(signal);
    if no_color {
        return label;
    }

    if positive.contains(&signal) {
        label.green().to_string()
    } else if negative.contains(&signal) {
        label.red().to_string()
    } else {
        label.yellow().to_string()
    }
}

fn add_compare_row(table: &mut Table, label: &str, values: Vec<String>) {
    let mut row = vec![cell(label)];
    row.extend(values.into_iter().map(Cell::new));
    table.add_row(row);
}

pub fn print_profile(profile: &CompanyProfile) -> Result<(), IdxError> {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_header(vec!["FIELD", "VALUE"]);

    let name = if !profile.long_name.is_empty() {
        &profile.long_name
    } else {
        &profile.short_name
    };

    let add_if_present = |t: &mut Table, label: &str, value: &str| {
        if !value.is_empty() {
            t.add_row(vec![cell(label), cell(value)]);
        }
    };

    add_if_present(&mut table, "Symbol", &profile.symbol);
    add_if_present(&mut table, "Name", name);
    add_if_present(&mut table, "Sector", &profile.sector);
    add_if_present(&mut table, "Industry", &profile.industry);
    add_if_present(&mut table, "Website", &profile.website);
    add_if_present(&mut table, "Country", &profile.country);
    add_if_present(&mut table, "City", &profile.city);
    add_if_present(&mut table, "Phone", &profile.phone);
    if profile.employees > 0 {
        table.add_row(vec![cell("Employees"), cell(profile.employees.to_string())]);
    }
    if !profile.description.is_empty() {
        let desc = truncate_chars(&profile.description, 200);
        table.add_row(vec![cell("Description"), cell(desc)]);
    }
    if !profile.officers.is_empty() {
        table.add_row(vec![
            cell("Executives"),
            cell(
                profile
                    .officers
                    .iter()
                    .take(5)
                    .map(|o| format!("{} ({})", o.name, o.title))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        ]);
    }
    println!("{table}");
    Ok(())
}

pub fn print_financials(fin: &FinancialStatements) -> Result<(), IdxError> {
    let print_section = |label: &str, kind: StatementKind, section: &StatementSection| {
        println!(
            "\n── {label} ({}) ──",
            terminal_safe(&format_table_date(&section.end_date))
        );
        let mut t = Table::new();
        t.load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["LINE ITEM", "VALUE", "UNIT"]);

        let mut entries: Vec<(String, String, String)> = section
            .values
            .iter()
            .map(|(key, value)| {
                let (value, unit) =
                    format_statement_value(kind.unit_of(key), *value, &section.currency);
                (humanize_metric_key(key), value, unit)
            })
            .collect();
        entries.sort_by(|(left, ..), (right, ..)| left.cmp(right));

        for (label, value, unit) in entries {
            t.add_row(vec![cell(label), cell(value), cell(unit)]);
        }
        println!("{t}");
    };

    if let Some(income) = &fin.income_statement {
        print_section("Income Statement", StatementKind::Income, income);
    }
    if let Some(balance) = &fin.balance_sheet {
        print_section("Balance Sheet", StatementKind::BalanceSheet, balance);
    }
    if let Some(cf) = &fin.cash_flow {
        print_section("Cash Flow", StatementKind::CashFlow, cf);
    }

    if fin.income_statement.is_none() && fin.balance_sheet.is_none() && fin.cash_flow.is_none() {
        println!("No financial statement data available for this stock.");
    }
    Ok(())
}

pub fn print_earnings(report: &EarningsReport) -> Result<(), IdxError> {
    if report.history.is_empty() && report.forecast.is_empty() {
        println!("No earnings data available for this stock.");
        return Ok(());
    }

    if !report.history.is_empty() {
        println!("── Earnings History ──");
        let mut history_table = Table::new();
        history_table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec![
                "PERIOD",
                "EPS ACT",
                "EPS FC",
                "SURPRISE",
                "SURPRISE%",
                "REV ACT",
                "DATE",
            ]);

        for row in &report.history {
            add_earnings_history_row(&mut history_table, row);
        }
        println!("{history_table}");
    }

    if !report.forecast.is_empty() {
        println!("\n── Earnings Forecast ──");
        let mut forecast_table = Table::new();
        forecast_table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["PERIOD", "EPS FC", "REV FC", "DATE"]);

        for row in &report.forecast {
            add_earnings_forecast_row(&mut forecast_table, row);
        }
        println!("{forecast_table}");
    }

    Ok(())
}

pub fn print_sentiment(data: &SentimentData) -> Result<(), IdxError> {
    if data.statistics.is_empty() {
        println!("No sentiment votes for {}.", terminal_safe(&data.symbol));
        return Ok(());
    }
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_header(vec!["RANGE", "BULLISH", "BEARISH", "NEUTRAL"]);
    for row in &data.statistics {
        table.add_row(vec![
            cell(&row.time_range),
            cell(row.bullish),
            cell(row.bearish),
            cell(row.neutral),
        ]);
    }
    println!("{table}");
    Ok(())
}

pub fn print_insights(data: &InsightData) -> Result<(), IdxError> {
    println!("{}", terminal_safe(&data.summary));
    if !data.last_updated.is_empty() {
        println!("Last updated: {}", terminal_safe(&data.last_updated));
    }
    if !data.highlights.is_empty() {
        println!("Highlights:");
        for h in &data.highlights {
            println!("- {}", terminal_safe(h));
        }
    }
    if !data.risks.is_empty() {
        println!("Risks:");
        for r in &data.risks {
            println!("- {}", terminal_safe(r));
        }
    }
    Ok(())
}

pub fn print_news(items: &[NewsItem]) -> Result<(), IdxError> {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_header(vec!["TITLE", "ABOUT", "PROVIDER", "DATE", "URL"]);
    for item in items {
        table.add_row(vec![
            cell(&item.title),
            cell(item.relevance.as_str()),
            cell(&item.provider),
            cell(&item.published_at),
            cell(truncate_url(&item.url)),
        ]);
    }
    println!("{table}");
    Ok(())
}

fn add_earnings_history_row(table: &mut Table, row: &EarningsData) {
    table.add_row(vec![
        cell(format_earnings_period(&row.period_type)),
        cell(format_float(row.eps_actual, 2)),
        cell(format_float(row.eps_forecast, 2)),
        cell(format_float(row.eps_surprise, 2)),
        cell(format_float(row.eps_surprise_pct, 2)),
        cell(format_idr_option_from_f64(row.revenue_actual)),
        cell(format_table_date_option(
            row.earning_release_date.as_deref(),
        )),
    ]);
}

fn add_earnings_forecast_row(table: &mut Table, row: &EarningsData) {
    table.add_row(vec![
        cell(format_earnings_period(&row.period_type)),
        cell(format_float(row.eps_forecast, 2)),
        cell(format_idr_option_from_f64(row.revenue_forecast)),
        cell(format_table_date_option(
            row.earning_release_date.as_deref(),
        )),
    ]);
}

fn truncate_url(url: &str) -> String {
    truncate_chars(url, 72)
}

/// A figure at the precision the broker summary source publishes:
/// `841.2B`, `1.6M`, exact below a million.
fn format_compact(value: i64) -> String {
    let abs = value.unsigned_abs();
    let (unit, suffix) = match abs {
        1_000_000_000_000.. => (1e12, "T"),
        1_000_000_000.. => (1e9, "B"),
        1_000_000.. => (1e6, "M"),
        _ => return format_idr(value),
    };
    format!("{:.1}{suffix}", value as f64 / unit)
}

fn format_compact_option(value: Option<i64>) -> String {
    value.map(format_compact).unwrap_or_else(|| "-".to_string())
}

fn broker_cells(flow: Option<&BrokerFlow>) -> [Cell; 4] {
    match flow {
        Some(flow) => [
            cell(&flow.code),
            cell(format_compact_option(flow.lots)),
            cell(format_compact_option(flow.value)),
            cell(
                flow.average_price
                    .map(format_idr)
                    .unwrap_or_else(|| "-".to_string()),
            ),
        ],
        None => [cell(""), cell(""), cell(""), cell("")],
    }
}

/// `2026-10-16`, or `2026-10-12 to 2026-10-16`, plus any filters.
pub(crate) fn broker_scope(
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    investor: BrokerInvestor,
    board: BrokerBoard,
) -> String {
    let mut scope = if from == to {
        from.to_string()
    } else {
        format!("{from} to {to}")
    };
    if investor != BrokerInvestor::All {
        scope.push_str(&format!(", {} investors", investor.as_str()));
    }
    if board != BrokerBoard::All {
        scope.push_str(&format!(", {} board", board.as_str()));
    }
    scope
}

/// What one investor side bought and sold, when a summary covers one side.
fn side_totals_line(
    investor: BrokerInvestor,
    board: BrokerBoard,
    buy_value: Option<i64>,
    sell_value: Option<i64>,
    foreign_net: Option<i64>,
) -> Option<String> {
    let side = match investor {
        BrokerInvestor::All => return None,
        BrokerInvestor::Foreign => "Foreign",
        BrokerInvestor::Domestic => "Domestic",
    };
    let buy = format_compact_option(buy_value);
    Some(match sell_value {
        Some(sell) => {
            let net = foreign_net
                .map(|net| match investor {
                    BrokerInvestor::Domestic => -net,
                    _ => net,
                })
                .map(|net| format!(" (net {:+})", format_compact(net)))
                .unwrap_or_default();
            format!(
                "{side} investors bought {buy} IDR and sold {} IDR{net}.",
                format_compact(sell)
            )
        }
        None => format!(
            "{side} investors bought {buy} IDR on the {} board; the source gives one side's \
selling only across all boards.",
            board.as_str()
        ),
    })
}

pub fn print_broker_summary(summary: &BrokerSummary) -> Result<(), IdxError> {
    println!(
        "{}",
        format!(
            "Broker summary for {}, {}",
            terminal_safe(&summary.symbol),
            broker_scope(summary.from, summary.to, summary.investor, summary.board)
        )
        .bold()
    );
    if summary.is_empty() {
        println!("No trades.");
        return Ok(());
    }
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "#", "BUYER", "LOTS", "VALUE", "AVG", "SELLER", "LOTS", "VALUE", "AVG",
        ]);
    let rows = summary.buyers.len().max(summary.sellers.len());
    for index in 0..rows {
        let mut row = vec![cell(index + 1)];
        row.extend(broker_cells(summary.buyers.get(index)));
        row.extend(broker_cells(summary.sellers.get(index)));
        table.add_row(row);
    }
    println!("{table}");

    if summary.total_value.is_some() {
        let mut totals = format!(
            "Total {} IDR, {} lots",
            format_compact_option(summary.total_value),
            format_compact_option(summary.total_lots)
        );
        if let Some(average) = summary.average_price {
            totals.push_str(&format!(", average {}", format_idr(average)));
        }
        if let Some(net) = summary.foreign_net_value {
            totals.push_str(&format!("; foreign net {:+}", format_compact(net)));
        }
        println!("{totals}.");
    } else if let Some(line) = side_totals_line(
        summary.investor,
        summary.board,
        summary.buy_value,
        summary.sell_value,
        summary.foreign_net_value,
    ) {
        println!("{line}");
    }
    for (kind, label) in [
        (BrokerKind::Foreign, "Foreign brokers"),
        (BrokerKind::StateOwned, "State-owned brokers"),
    ] {
        let mut codes: Vec<&str> = summary
            .buyers
            .iter()
            .chain(&summary.sellers)
            .filter(|flow| flow.kind == Some(kind))
            .map(|flow| flow.code.as_str())
            .collect();
        codes.sort_unstable();
        codes.dedup();
        if !codes.is_empty() {
            println!("{label}: {}.", terminal_safe(&codes.join(", ")));
        }
    }
    println!("Buyers and sellers are each ranked by lots; a broker can be on both sides.");
    if summary.rounded {
        println!("Note: the source rounds figures of a million and more to one decimal.");
    }
    Ok(())
}

fn format_bps_pct(bps: Option<i64>) -> String {
    bps.map(|bps| format!("{:+.1}%", bps as f64 / 100.0))
        .unwrap_or_else(|| "-".to_string())
}

fn format_bps_share(bps: Option<i64>) -> String {
    bps.map(|bps| format!("{:.1}%", bps as f64 / 100.0))
        .unwrap_or_else(|| "-".to_string())
}

fn format_bandar_signal(signal: Option<BandarSignal>, no_color: bool) -> String {
    let Some(signal) = signal else {
        return "-".to_string();
    };
    let label = signal.as_str().replace('_', " ");
    if no_color {
        return label;
    }
    match signal {
        BandarSignal::BigAccumulation | BandarSignal::Accumulation => label.green(),
        BandarSignal::BigDistribution | BandarSignal::Distribution => label.red(),
        BandarSignal::Neutral => label,
    }
}

fn bandar_method_note(top: u8) -> String {
    format!(
        "Method {BANDAR_METHOD}: the top {top} buyers' share of the value bought minus the top \
{top} sellers' share of the value sold; {}% or more reads accumulation, {}% or more big \
(negative: distribution). Brokers trade for many clients, so this is a heuristic, not advice.",
        ACCUMULATION_BPS / 100,
        BIG_BPS / 100
    )
}

pub fn print_bandar_report(report: &BandarReport, no_color: bool) -> Result<(), IdxError> {
    println!(
        "{}",
        format!(
            "Bandar reading for {}, {}",
            terminal_safe(&report.symbol),
            broker_scope(report.from, report.to, report.investor, report.board)
        )
        .bold()
    );
    if report
        .tiers
        .iter()
        .all(|tier| tier.buy_value == Some(0) && tier.sell_value == Some(0))
    {
        println!("No trades.");
        return Ok(());
    }
    println!(
        "Signal (top {}): {}, {} of value",
        report.top,
        format_bandar_signal(report.signal, no_color),
        format_bps_pct(report.imbalance_bps)
    );
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "TOP", "BUY", "SELL", "NET", "NET %", "BUY AVG", "SELL AVG", "SIGNAL",
        ]);
    for tier in &report.tiers {
        table.add_row(vec![
            cell(tier.top),
            cell(format_compact_option(tier.buy_value)),
            cell(format_compact_option(tier.sell_value)),
            cell(format_compact_option(tier.imbalance_value)),
            cell(format_bps_pct(tier.imbalance_bps)),
            cell(
                tier.buy_average
                    .map(format_idr)
                    .unwrap_or_else(|| "-".to_string()),
            ),
            cell(
                tier.sell_average
                    .map(format_idr)
                    .unwrap_or_else(|| "-".to_string()),
            ),
            painted(format_bandar_signal(tier.signal, no_color)),
        ]);
    }
    println!("{table}");
    if let Some(line) = side_totals_line(
        report.investor,
        report.board,
        report.buy_value,
        report.sell_value,
        report.foreign_net_value,
    ) {
        println!("{line}");
    } else {
        let mut totals = format!("Total {} IDR", format_compact_option(report.total_value));
        if let Some(average) = report.average_price {
            totals.push_str(&format!(", average {}", format_idr(average)));
        }
        if let Some(net) = report.foreign_net_value {
            totals.push_str(&format!(
                "; foreign net {:+} ({} of value)",
                format_compact(net),
                format_bps_pct(report.foreign_net_bps)
            ));
        }
        println!("{totals}.");
    }
    if !report.both_sides.is_empty() {
        println!(
            "On both sides: {}; their gross figures overstate which way they traded.",
            terminal_safe(&report.both_sides.join(", "))
        );
    }
    println!("{}", bandar_method_note(report.top));
    if report.rounded {
        println!("Note: the source rounds figures of a million and more to one decimal.");
    }
    Ok(())
}

pub fn print_bandar_screen(reports: &[BandarReport], no_color: bool) -> Result<(), IdxError> {
    let top = reports.first().map(|report| report.top).unwrap_or_default();
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "SYMBOL".to_string(),
            "DATES".to_string(),
            "SIGNAL".to_string(),
            format!("TOP {top} NET %"),
            "BUY SHARE".to_string(),
            "SELL SHARE".to_string(),
            "VALUE".to_string(),
            "FOREIGN NET".to_string(),
        ]);
    for report in reports {
        let headline = report.tiers.iter().find(|tier| tier.top == report.top);
        table.add_row(vec![
            cell(&report.symbol),
            cell(broker_scope(
                report.from,
                report.to,
                BrokerInvestor::All,
                BrokerBoard::All,
            )),
            painted(format_bandar_signal(report.signal, no_color)),
            cell(format_bps_pct(report.imbalance_bps)),
            cell(format_bps_share(
                headline.and_then(|tier| tier.buy_share_bps),
            )),
            cell(format_bps_share(
                headline.and_then(|tier| tier.sell_share_bps),
            )),
            cell(format_compact_option(report.total_value)),
            cell(
                report
                    .foreign_net_value
                    .map(|net| format!("{:+}", format_compact(net)))
                    .unwrap_or_else(|| "-".to_string()),
            ),
        ]);
    }
    println!("{table}");
    if let Some(first) = reports.first()
        && (first.investor, first.board) != (BrokerInvestor::All, BrokerBoard::All)
    {
        println!(
            "Counting {} investors on the {} board.",
            first.investor.as_str(),
            first.board.as_str()
        );
    }
    println!("{}", bandar_method_note(top));
    Ok(())
}

fn format_signed_compact(value: Option<i64>) -> String {
    value
        .map(|value| {
            let text = format_compact(value);
            if value > 0 { format!("+{text}") } else { text }
        })
        .unwrap_or_else(|| "-".to_string())
}

pub fn print_foreign_flow(flow: &ForeignFlow) -> Result<(), IdxError> {
    let span = if flow.from == flow.to {
        flow.from.to_string()
    } else {
        format!("{} to {}", flow.from, flow.to)
    };
    let sessions = flow.days.len();
    println!(
        "{}",
        format!(
            "Foreign flow for {}, {span} ({sessions} session{}, {})",
            terminal_safe(&flow.symbol),
            if sessions == 1 { "" } else { "s" },
            match flow.source {
                FlowSource::Ipot => "IPOT",
                FlowSource::Idx => "IDX",
            }
        )
        .bold()
    );
    match flow.source {
        FlowSource::Ipot => print_ipot_flow(flow),
        FlowSource::Idx => print_idx_flow(flow),
    }
    if flow.rounded {
        println!("Note: the source rounds figures of a million and more to one decimal.");
    }
    Ok(())
}

fn print_ipot_flow(flow: &ForeignFlow) {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "DATE",
            "VALUE",
            "FOREIGN BUY",
            "FOREIGN SELL",
            "FOREIGN NET",
            "FOREIGN %",
        ]);
    for day in &flow.days {
        table.add_row(vec![
            cell(day.date),
            cell(format_compact_option(day.value)),
            cell(format_compact_option(day.foreign_buy_value)),
            cell(format_compact_option(day.foreign_sell_value)),
            cell(format_signed_compact(day.foreign_net_value)),
            cell(format_bps_share(day.foreign_share_bps)),
        ]);
    }
    println!("{table}");
    let mut summary = format!(
        "Foreign investors bought {} IDR and sold {} IDR: net {}",
        format_compact_option(flow.foreign_buy_value),
        format_compact_option(flow.foreign_sell_value),
        format_signed_compact(flow.foreign_net_value)
    );
    if let Some(share) = flow.foreign_share_bps {
        summary.push_str(&format!(
            "; they made up {} of trading",
            format_bps_share(Some(share))
        ));
    }
    println!("{summary}.");
    println!(
        "Values in IDR across all boards. For exact share counts, the close and the non-regular \
share, use --source idx (needs curl-impersonate)."
    );
}

fn print_idx_flow(flow: &ForeignFlow) {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "DATE",
            "CLOSE",
            "CHG%",
            "VALUE",
            "FOREIGN BUY",
            "FOREIGN SELL",
            "FOREIGN NET",
            "NET VALUE",
            "NON-REG",
        ]);
    for day in &flow.days {
        table.add_row(vec![
            cell(day.date),
            cell(day.close.map(format_idr).unwrap_or_else(|| "-".to_string())),
            cell(format_bps_pct(day.change_bps)),
            cell(format_compact_option(day.value)),
            cell(format_compact_option(day.foreign_buy)),
            cell(format_compact_option(day.foreign_sell)),
            cell(format_signed_compact(day.foreign_net)),
            cell(format_signed_compact(day.foreign_net_value)),
            cell(format_bps_share(day.non_regular_bps)),
        ]);
    }
    println!("{table}");
    let mut summary = format!(
        "Net foreign: {} shares, about {} IDR",
        format_signed_compact(flow.foreign_net),
        format_signed_compact(flow.foreign_net_value)
    );
    if let Some(share) = flow.foreign_share_bps {
        summary.push_str(&format!(
            "; foreign investors made up {} of trading",
            format_bps_share(Some(share))
        ));
    }
    println!("{summary}.");
    println!(
        "Volume, value and foreign figures are the regular board, volumes in shares. Net value \
is estimated at each session's average price; NON-REG is the share of all value traded \
outside the regular board (negotiated and cash)."
    );
}

fn action_kind_label(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Dividend => "dividend",
        ActionKind::StockDividend => "stock dividend",
        ActionKind::Bonus => "bonus",
        ActionKind::Rights => "rights",
        ActionKind::Warrant => "warrant",
        ActionKind::Split => "split",
        ActionKind::ReverseSplit => "reverse split",
        ActionKind::Meeting => "meeting",
        ActionKind::PublicExpose => "public expose",
        ActionKind::Ipo => "IPO",
        ActionKind::TenderOffer => "tender offer",
    }
}

/// IDR with thousands separators and up to two decimals: `1,191.09`, `3.8`.
fn format_rupiah(value: f64) -> String {
    let cents = (value * 100.0).round() as i64;
    let (whole, frac) = (cents / 100, (cents % 100).abs());
    match frac {
        0 => format_idr(whole),
        f if f % 10 == 0 => format!("{}.{}", format_idr(whole), f / 10),
        f => format!("{}.{f:02}", format_idr(whole)),
    }
}

/// Another currency's amount with up to six decimals, since a dollar
/// dividend can be a fraction of a cent: `0.0012`, `1,250.5`.
fn format_foreign_amount(value: f64) -> String {
    format_decimal(value, 6)
}

fn format_decimal(value: f64, max_decimals: u32) -> String {
    if !value.is_finite() {
        return "-".to_string();
    }
    let formatted = format!("{:.*}", max_decimals as usize, value.abs());
    let (whole_digits, frac_digits) = match formatted.split_once('.') {
        Some((whole, frac)) => (whole, frac.trim_end_matches('0')),
        None => (formatted.as_str(), ""),
    };
    let is_zero = whole_digits == "0" && frac_digits.is_empty();
    let sign = if value < 0.0 && !is_zero { "-" } else { "" };
    let whole = group_thousands(whole_digits);
    if frac_digits.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{frac_digits}")
    }
}

const PER_SHARE_DECIMALS: u32 = 4;
const PERCENT_DECIMALS: u32 = 2;
const RATIO_DECIMALS: u32 = 4;
const UNCLASSIFIED_DECIMALS: u32 = 4;

fn format_statement_value(
    unit: Option<StatementUnit>,
    value: f64,
    currency: &str,
) -> (String, String) {
    let currency = match currency.trim() {
        "" => "currency",
        code => code,
    };
    match unit {
        Some(StatementUnit::CurrencyAmount) => (format_decimal(value, 0), currency.to_string()),
        Some(StatementUnit::CurrencyPerShare) => (
            format_decimal(value, PER_SHARE_DECIMALS),
            format!("{currency}/share"),
        ),
        Some(StatementUnit::Count) => (format_decimal(value, 0), "count".to_string()),
        Some(StatementUnit::Percent) => (
            format!("{}%", format_decimal(value, PERCENT_DECIMALS)),
            "percent".to_string(),
        ),
        Some(StatementUnit::Ratio) => (format_decimal(value, RATIO_DECIMALS), "ratio".to_string()),
        None => (
            format_decimal(value, UNCLASSIFIED_DECIMALS),
            "-".to_string(),
        ),
    }
}

/// What an action gives or asks, in one line.
fn action_detail(action: &CorporateAction) -> String {
    let span = |range: Option<DateRange>| range.map(|r| format!("{} to {}", r.start, r.end));
    let price = action.price.map(|p| format!("Rp {}", format_idr(p)));
    let mut parts: Vec<String> = Vec::new();
    match action.kind {
        ActionKind::Dividend => {
            let (unit, amount): (String, fn(f64) -> String) = match action.currency.as_deref() {
                Some(currency) => (terminal_safe(currency), format_foreign_amount),
                None => ("Rp".to_string(), format_rupiah),
            };
            parts.extend(
                action
                    .cash_per_share
                    .map(|c| format!("{unit} {} per share", amount(c))),
            );
        }
        ActionKind::StockDividend | ActionKind::Bonus => {
            parts.extend(
                action
                    .ratio
                    .map(|r| format!("{} new per {} held", format_u64(r.new), format_u64(r.old))),
            );
        }
        ActionKind::Split | ActionKind::ReverseSplit => {
            parts.extend(
                action
                    .ratio
                    .map(|r| format!("{} becomes {}", format_u64(r.old), format_u64(r.new))),
            );
        }
        ActionKind::Rights => {
            parts.extend(action.ratio.map(|r| {
                format!(
                    "{} rights per {} held",
                    format_u64(r.new),
                    format_u64(r.old)
                )
            }));
            parts.extend(price.map(|p| format!("at {p}")));
            parts.extend(span(action.period).map(|s| format!("trading {s}")));
        }
        ActionKind::Warrant => {
            parts.extend(price.map(|p| format!("exercise at {p}")));
            parts.extend(span(action.exercise).map(|s| format!("exercisable {s}")));
            parts.extend(action.period.map(|r| format!("trades until {}", r.end)));
        }
        ActionKind::Meeting | ActionKind::PublicExpose => {
            parts.extend(
                action
                    .time
                    .as_deref()
                    .map(|t| format!("{} WIB", terminal_safe(t))),
            );
            parts.extend(
                action
                    .venue
                    .as_deref()
                    .map(|v| truncate_chars(&terminal_safe(v), 60)),
            );
        }
        ActionKind::Ipo => {
            parts.extend(price);
            parts.extend(action.shares.map(|s| format!("{} shares", format_u64(s))));
            parts.extend(span(action.period).map(|s| format!("offered {s}")));
        }
        ActionKind::TenderOffer => {
            parts.extend(price);
            parts.extend(action.shares.map(|s| {
                let share = action
                    .percentage_bps
                    .map(|bps| format!(" ({}.{:02}%)", bps / 100, bps % 100))
                    .unwrap_or_default();
                format!("for {} shares{share}", format_u64(s))
            }));
            parts.extend(span(action.period).map(|s| format!("open {s}")));
        }
    }
    if parts.is_empty() {
        "-".to_string()
    } else {
        parts.join(", ")
    }
}

const CORPORATE_DATE_NOTE: &str = "DATE is the cum date for dividends, bonuses, rights and \
splits (buy by that day to be entitled); for other actions, the event's first day.";
const CORPORATE_EX_NOTE: &str = "A DATE marked (ex) is the ex date: Stockbit gives no cum \
date for it, and buying that day is too late to be entitled.";

/// An entitlement Stockbit gave no cum date for sits on its ex date.
fn on_ex_date(action: &CorporateAction) -> bool {
    action.kind.is_entitlement() && action.cum_date.is_none()
}

fn action_date_cell(action: &CorporateAction) -> Cell {
    if on_ex_date(action) {
        cell(format!("{} (ex)", action.date))
    } else {
        cell(action.date)
    }
}

fn print_corporate_notes(actions: &[CorporateAction]) {
    println!("{CORPORATE_DATE_NOTE}");
    if actions.iter().any(on_ex_date) {
        println!("{CORPORATE_EX_NOTE}");
    }
}

fn opt_date(date: Option<chrono::NaiveDate>) -> String {
    date.map(|d| d.to_string())
        .unwrap_or_else(|| "-".to_string())
}

pub fn print_corporate_actions(symbol: &str, actions: &[CorporateAction]) -> Result<(), IdxError> {
    println!(
        "{}",
        format!("Corporate actions for {}", terminal_safe(symbol)).bold()
    );
    if actions.is_empty() {
        println!("None of these kinds on record.");
    } else {
        let mut table = Table::new();
        table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["DATE", "KIND", "EX", "RECORD", "PAY", "DETAIL"]);
        for action in actions {
            table.add_row(vec![
                action_date_cell(action),
                cell(action_kind_label(action.kind)),
                cell(opt_date(action.ex_date)),
                cell(opt_date(action.record_date)),
                cell(opt_date(action.pay_date)),
                cell(action_detail(action)),
            ]);
        }
        println!("{table}");
        print_corporate_notes(actions);
    }
    println!("{STOCKBIT_SESSION_NOTE}");
    Ok(())
}

pub fn print_corporate_calendar(
    range: &CalendarRange,
    actions: &[CorporateAction],
) -> Result<(), IdxError> {
    let earlier = if actions.iter().any(|a| a.date < range.from) {
        ", with offers opened earlier and still open"
    } else {
        ""
    };
    println!(
        "{}",
        format!(
            "Corporate actions from {} to {}{earlier} ({})",
            range.from,
            range.to,
            actions.len()
        )
        .bold()
    );
    if actions.is_empty() {
        println!("None of these kinds in that range.");
    } else {
        let mut table = Table::new();
        table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["DATE", "SYMBOL", "KIND", "EX", "DETAIL"]);
        for action in actions {
            table.add_row(vec![
                action_date_cell(action),
                cell(action.symbol.trim_end_matches(".JK")),
                cell(action_kind_label(action.kind)),
                cell(opt_date(action.ex_date)),
                cell(action_detail(action)),
            ]);
        }
        println!("{table}");
        print_corporate_notes(actions);
    }
    println!("{STOCKBIT_SESSION_NOTE}");
    Ok(())
}

fn movement_action_label(action: MovementAction, no_color: bool) -> String {
    let label = action.as_str().replace('_', " ");
    match action {
        _ if no_color => label,
        MovementAction::Buy => label.green().to_string(),
        MovementAction::Sell => label.red().to_string(),
        _ => label,
    }
}

/// Signed exact shares: `+147,933`, `-10,000,000`.
fn format_signed_shares(value: i64) -> String {
    let text = format_idr(value);
    if value > 0 { format!("+{text}") } else { text }
}

/// The stake after the change and the change in percentage points:
/// `40.65% (-0.16)`. A stake that rounds to 0 basis points reads `<0.01%`.
fn movement_stake(movement: &ShareholderMovement) -> String {
    let after = match movement.percentage_after_bps {
        0 if movement.shares_after > 0 => "<0.01%".to_string(),
        bps => format!("{:.2}%", bps as f64 / 100.0),
    };
    match movement.percentage_change_bps {
        0 => after,
        bps => format!("{after} ({:+.2})", bps as f64 / 100.0),
    }
}

const MOVEMENT_NOTE: &str = "IDX rows are insider disclosures (directors, commissioners and \
other insiders); KSEI rows are changes of holders at 5% and above. ~ marks Stockbit's estimated \
price. Rows appear days after the change.";

/// What to do when rows remain past the pages read.
pub fn more_movements_hint(pages: u32) -> String {
    if pages >= idx_core::movements::types::MAX_PAGES {
        "More rows exist: narrow --from/--to (10 pages is the most one query reads).".to_string()
    } else {
        format!(
            "More rows exist: raise --pages (up to {}) or narrow --from/--to.",
            idx_core::movements::types::MAX_PAGES
        )
    }
}

pub fn print_shareholder_movements(
    symbol: Option<&str>,
    list: &MovementList,
    pages: u32,
    no_color: bool,
) -> Result<(), IdxError> {
    let title = match symbol {
        Some(symbol) => format!("Shareholder movements for {}", terminal_safe(symbol)),
        None => "Shareholder movements across IDX".to_string(),
    };
    println!("{}", format!("{title} ({})", list.movements.len()).bold());
    if list.movements.is_empty() {
        println!("No movements reported for this query.");
    } else {
        let mut table = Table::new();
        table
            .load_preset(UTF8_FULL)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec![
                "DATE",
                "SYMBOL",
                "HOLDER",
                "ROLE",
                "ACTION",
                "SHARES",
                "STAKE",
                "PRICE",
                "VALUE",
                "SOURCE",
                "HOLDER ID",
            ]);
        for movement in &list.movements {
            let estimated = if movement.price_estimated { "~" } else { "" };
            table.add_row(vec![
                cell(movement.date),
                cell(&movement.symbol),
                cell(&movement.holder),
                cell(if movement.roles.is_empty() {
                    "-".to_string()
                } else {
                    movement.roles.join(", ")
                }),
                painted(movement_action_label(movement.action, no_color)),
                cell(format_signed_shares(movement.shares_change)),
                cell(movement_stake(movement)),
                cell(
                    movement
                        .price
                        .map(|p| format!("{estimated}{}", format_idr(p)))
                        .unwrap_or_else(|| "-".to_string()),
                ),
                cell(
                    movement
                        .value
                        .map(|v| format!("{estimated}{}", format_compact(v)))
                        .unwrap_or_else(|| "-".to_string()),
                ),
                cell(match movement.source {
                    Some(MovementSource::Idx) => "IDX",
                    Some(MovementSource::Ksei) => "KSEI",
                    None => "-",
                }),
                cell(&movement.holder_id),
            ]);
        }
        println!("{table}");
        println!("{MOVEMENT_NOTE}");
    }
    if let Some(reason) = &list.incomplete {
        println!(
            "Reading stopped early ({}); these are the rows read before it.",
            terminal_safe(reason)
        );
    } else if list.more {
        println!("{}", more_movements_hint(pages));
    }
    println!("{STOCKBIT_SESSION_NOTE}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        format_earnings_period, format_foreign_amount, format_idr, format_quote_price,
        format_rupiah, format_signal, format_statement_value, format_table_date, format_u64,
        humanize_metric_key, stale_quote_notes,
    };
    use idx_core::analysis::signals::Signal;
    use idx_core::api::types::{Price, Quote, StatementUnit};

    fn statement_cell(unit: StatementUnit, value: f64, currency: &str) -> (String, String) {
        format_statement_value(Some(unit), value, currency)
    }

    fn owned(value: &str, unit: &str) -> (String, String) {
        (value.to_string(), unit.to_string())
    }

    #[test]
    fn test_format_statement_value_amounts_are_whole_units_of_the_statement_currency() {
        assert_eq!(
            statement_cell(StatementUnit::CurrencyAmount, 28_081_819_000_000.0, "IDR"),
            owned("28,081,819,000,000", "IDR")
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyAmount, -435_213_000.6, "USD"),
            owned("-435,213,001", "USD"),
            "an amount rounds to the nearest whole unit rather than truncating"
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyAmount, 1.0, ""),
            owned("1", "currency"),
            "a statement without a currency code still says the row is money"
        );
    }

    #[test]
    fn test_format_statement_value_per_share_values_keep_their_decimals() {
        assert_eq!(
            statement_cell(StatementUnit::CurrencyPerShare, 119.4873, "IDR"),
            owned("119.4873", "IDR/share")
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyPerShare, 0.0072, "USD"),
            owned("0.0072", "USD/share"),
            "a dollar EPS below a cent must not round to 0"
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyPerShare, 2_293.235_6, "IDR"),
            owned("2,293.2356", "IDR/share")
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyPerShare, 35.0, "IDR"),
            owned("35", "IDR/share")
        );
    }

    #[test]
    fn test_format_statement_value_counts_are_grouped_integers_without_currency() {
        assert_eq!(
            statement_cell(StatementUnit::Count, 27_682.0, "IDR"),
            owned("27,682", "count")
        );
        assert_eq!(
            statement_cell(StatementUnit::Count, 122_876_240_600.0, "USD"),
            owned("122,876,240,600", "count")
        );
    }

    #[test]
    fn test_format_statement_value_percents_and_ratios_are_not_truncated() {
        assert_eq!(
            statement_cell(StatementUnit::Percent, 59.7104, "IDR"),
            owned("59.71%", "percent")
        );
        assert_eq!(
            statement_cell(StatementUnit::Percent, -3.5, "IDR"),
            owned("-3.5%", "percent")
        );
        assert_eq!(
            statement_cell(StatementUnit::Ratio, 0.002, "IDR"),
            owned("0.002", "ratio")
        );
        assert_eq!(
            statement_cell(StatementUnit::Ratio, 3.7424, "USD"),
            owned("3.7424", "ratio")
        );
    }

    #[test]
    fn test_format_statement_value_unclassified_field_claims_no_unit() {
        assert_eq!(
            format_statement_value(None, 12.34567, "IDR"),
            owned("12.3457", "-")
        );
    }

    /// Rupiah to the sen; another currency keeps a fraction of a cent.
    #[test]
    fn dividend_amounts_keep_their_decimals() {
        assert_eq!(format_rupiah(1191.09), "1,191.09");
        assert_eq!(format_rupiah(3.8), "3.8");
        assert_eq!(format_foreign_amount(0.0012), "0.0012");
        assert_eq!(format_foreign_amount(1250.5), "1,250.5");
        assert_eq!(format_foreign_amount(2.0), "2");
    }

    fn quote_as_of(symbol: &str, as_of: &str) -> Quote {
        Quote {
            symbol: symbol.into(),
            price: Price::whole(204),
            change: None,
            change_pct: None,
            volume: None,
            market_cap: None,
            week52_high: None,
            week52_low: None,
            week52_position: None,
            range_signal: None,
            prev_close: None,
            avg_volume: None,
            as_of: Some(chrono::DateTime::parse_from_rfc3339(as_of).unwrap()),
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

    #[test]
    fn notes_only_quotes_older_than_a_week() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-02T10:00:00Z")
            .unwrap()
            .to_utc();
        let quotes = [
            quote_as_of("WIKA.JK", "2025-02-17T16:14:58+07:00"),
            quote_as_of("BBCA.JK", "2026-10-02T16:15:00+07:00"),
            quote_as_of("TLKM.JK", "2026-09-26T16:15:00+07:00"),
        ];
        assert_eq!(
            stale_quote_notes(&quotes, now),
            vec!["Note: WIKA.JK last traded on 2025-02-17; this price is not current."]
        );
    }

    #[test]
    fn notes_quotes_behind_the_latest_session() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-16T16:53:00+07:00")
            .unwrap()
            .to_utc();
        let mut behind = quote_as_of("BBCA.JK", "2026-10-15T16:15:00+07:00");
        behind.behind_session = true;
        let mut suspended = quote_as_of("WIKA.JK", "2025-02-17T16:14:58+07:00");
        suspended.behind_session = true;
        let halted = Quote {
            as_of: None,
            behind_session: true,
            ..quote_as_of("MABA.JK", "2026-10-16T16:15:00+07:00")
        };
        let trading = Quote {
            as_of: None,
            ..quote_as_of("BBRI.JK", "2026-10-16T16:15:00+07:00")
        };
        let quotes = [
            behind,
            suspended,
            halted,
            trading,
            quote_as_of("BBRI.JK", "2026-10-16T16:15:00+07:00"),
        ];
        assert_eq!(
            stale_quote_notes(&quotes, now),
            vec![
                "Note: BBCA.JK last traded on 2026-10-15, before the latest IDX session; \
                 this price may be out of date.",
                "Note: WIKA.JK last traded on 2025-02-17; this price is not current.",
                "Note: MABA.JK has no last trade in the latest IDX session; \
                 this price may be out of date.",
            ],
            "a quote behind the session with no `as_of` (issue #107) is noted like any other"
        );
    }

    #[test]
    fn formats_idr_numbers() {
        assert_eq!(format_idr(9875), "9,875");
        assert_eq!(format_idr(-433_471_000_000), "-433,471,000,000");
        assert_eq!(format_u64(1_215_200_000_000_000), "1,215,200,000,000,000");
    }

    #[test]
    fn formats_plain_signal_labels() {
        assert_eq!(format_signal(Signal::Bullish, true, false), "Bullish");
        assert_eq!(format_signal(Signal::Bearish, true, true), "BEARISH");
    }

    #[test]
    fn humanizes_metric_keys_for_table_output() {
        assert_eq!(humanize_metric_key("netIncome"), "Net Income");
        assert_eq!(
            humanize_metric_key("basicEPSExcludingExtraordinaryItems"),
            "Basic EPS Excluding Extraordinary Items"
        );
        assert_eq!(
            humanize_metric_key("cashAndShortTermInvestments"),
            "Cash And Short Term Investments"
        );
    }

    #[test]
    fn formats_table_dates_without_timestamps() {
        assert_eq!(format_table_date("2025-03-31T00:00:00Z"), "2025-03-31");
        assert_eq!(format_table_date("2025-12-31"), "2025-12-31");
    }

    #[test]
    fn formats_earnings_periods_for_display() {
        assert_eq!(format_earnings_period("2025"), "FY2025");
        assert_eq!(format_earnings_period("Q12026"), "Q1 2026");
        assert_eq!(format_earnings_period(""), "-");
    }

    #[test]
    fn test_counts_past_i64_max_and_huge_or_missing_statement_values_print_as_themselves() {
        assert_eq!(format_u64(u64::MAX), "18,446,744,073,709,551,615");
        assert_eq!(format_idr(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(
            format_quote_price(Price::whole(i64::MIN)),
            "-922,337,203,685,477.5808",
            "one minus sign, not two"
        );
        assert_eq!(
            statement_cell(StatementUnit::Ratio, 1e20, "IDR"),
            owned("100,000,000,000,000,000,000", "ratio"),
            "not saturated to u64::MAX / 10^4"
        );
        assert_eq!(
            statement_cell(StatementUnit::CurrencyAmount, -1e19, "IDR"),
            owned("-10,000,000,000,000,000,000", "IDR")
        );
        assert_eq!(statement_cell(StatementUnit::Count, f64::NAN, "").0, "-");
        assert_eq!(
            statement_cell(StatementUnit::Percent, f64::INFINITY, "").0,
            "-%"
        );
        assert_eq!(
            super::format_decimal(-57268218475767.74, 6),
            "-57,268,218,475,767.742188"
        );
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{
            StatementUnit, format_bps_pct, format_bps_share, format_compact, format_decimal,
            format_idr, format_opt_f64, format_pct, format_price, format_rupiah,
            format_signed_compact, format_statement_value, format_u64,
        };

        fn awkward_f64() -> impl Strategy<Value = f64> {
            prop_oneof![
                prop::sample::select(vec![
                    0.0,
                    -0.0,
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::MAX,
                    f64::MIN,
                    f64::MIN_POSITIVE,
                    f64::EPSILON,
                    i64::MAX as f64,
                    i64::MIN as f64,
                    u64::MAX as f64,
                    0.5,
                    -0.5,
                    0.005,
                ]),
                -1e6..1e6f64,
                any::<f64>(),
            ]
        }

        fn ungrouped(text: &str) -> String {
            text.replace(',', "")
        }

        fn grouped_by_threes(text: &str) -> bool {
            let digits = text.trim_start_matches('-');
            let groups: Vec<&str> = digits.split(',').collect();
            groups[0].len() <= 3
                && !groups[0].is_empty()
                && groups[1..].iter().all(|group| group.len() == 3)
        }

        proptest! {
            #[test]
            fn whole_numbers_read_back_after_grouping(signed in any::<i64>(), unsigned in any::<u64>()) {
                let idr = format_idr(signed);
                prop_assert_eq!(ungrouped(&idr).parse::<i64>().ok(), Some(signed), "{}", idr);
                prop_assert!(grouped_by_threes(&idr), "{}", idr);
                let count = format_u64(unsigned);
                prop_assert_eq!(ungrouped(&count).parse::<u64>().ok(), Some(unsigned), "{}", count);
                prop_assert!(grouped_by_threes(&count), "{}", count);
            }

            #[test]
            fn decimals_read_back_within_their_precision(value in awkward_f64(), decimals in 0u32..=6) {
                let text = format_decimal(value, decimals);
                if !value.is_finite() {
                    prop_assert_eq!(text, "-");
                    return Ok(());
                }
                let whole = text.split('.').next().unwrap_or_default();
                prop_assert!(grouped_by_threes(whole), "{}", text);
                let read: f64 = ungrouped(&text).parse().unwrap();
                let tolerance = 0.5 / 10f64.powi(decimals as i32) + value.abs() * 1e-15;
                prop_assert!((read - value).abs() <= tolerance, "{} printed as {}", value, text);
                prop_assert!(!text.contains('.') || !text.ends_with('0'), "trailing zeros in {}", text);
            }

            #[test]
            fn table_formatters_answer_any_number(
                float in awkward_f64(),
                signed in any::<i64>(),
                bps in prop::option::of(any::<i64>()),
                precision in 0usize..8,
                unit in prop::sample::select(vec![
                    None,
                    Some(StatementUnit::CurrencyAmount),
                    Some(StatementUnit::CurrencyPerShare),
                    Some(StatementUnit::Count),
                    Some(StatementUnit::Percent),
                    Some(StatementUnit::Ratio),
                ]),
                currency in "\\PC{0,4}",
            ) {
                for text in [
                    format_pct(Some(float)),
                    format_pct(None),
                    format_opt_f64(Some(float), precision),
                    format_opt_f64(None, precision),
                    format_bps_pct(bps),
                    format_bps_share(bps),
                    format_compact(signed),
                    format_signed_compact(Some(signed)),
                    format_price(float),
                    format_rupiah(float),
                ] {
                    prop_assert!(!text.is_empty());
                    prop_assert!(!text.contains("--"), "a doubled sign in {:?}", text);
                }
                let (value, label) = format_statement_value(unit, float, &currency);
                prop_assert!(!value.is_empty() && !label.is_empty());
                prop_assert!(!value.contains("--"), "a doubled sign in {:?}", value);
            }
        }
    }
}
