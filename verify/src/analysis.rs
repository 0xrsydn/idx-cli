//! Fundamentals, broker summaries and daily histories, for
//! `idx_core::analysis::{fundamental, bandar, report}`.

use chrono::{Days, NaiveDate};
use ephyra::{BoxGen, Gen, GenExt, gens};
use idx_core::api::types::{Fundamentals, Ohlc, Price};
use idx_core::broker::types::{BrokerBoard, BrokerFlow, BrokerInvestor, BrokerKind, BrokerSummary};

// ---------------------------------------------------------------------------
// Fundamentals
// ---------------------------------------------------------------------------

/// A finite `f64` in `range`, landing on one of `edges` (the signal
/// thresholds) a quarter of the time so every band boundary is exercised.
fn banded(range: std::ops::RangeInclusive<f64>, edges: &[f64]) -> BoxGen<Option<f64>> {
    gens::option(gens::frequency(vec![
        (1, gens::pick_from(edges.to_vec()).boxed()),
        (3, gens::f64_range(range).boxed()),
    ]))
    .boxed()
}

/// Ratios (ROE, margins, ROA, growth) and their signal thresholds.
const RATIO_EDGES: &[f64] = &[0.0, -0.10, 0.05, 0.10, 0.15, 0.20, -0.0, 0.005, -0.005];
/// Multiples (P/E, P/B) and their thresholds.
const MULTIPLE_EDGES: &[f64] = &[0.0, 1.0, 2.0, 4.0, 8.0, 15.0, 25.0, 40.0];
/// Debt to equity, in percent as Yahoo sends it, and its thresholds.
const DE_EDGES: &[f64] = &[0.0, 50.0, 100.0, 200.0, -0.01, 49.995, 0.00005];
/// Current ratio and its thresholds.
const CR_EDGES: &[f64] = &[0.0, 1.0, 1.5, 2.0];

/// Fundamentals as a tuple: ([trailing P/E, forward P/E, P/B],
/// [ROE, margin, ROA, revenue growth, earnings growth], D/E %, current ratio,
/// enterprise value, EBITDA, market cap).
pub type FundamentalsTuple = (
    [Option<f64>; 3],
    [Option<f64>; 5],
    Option<f64>,
    Option<f64>,
    Option<i64>,
    Option<i64>,
    Option<u64>,
);

#[ephyra::generator(metrics = fundamentals_metrics)]
pub fn fundamentals() -> impl Gen<Value = FundamentalsTuple> {
    let money = || {
        gens::option(gens::frequency(vec![
            (
                3,
                gens::int(-1_000_000_000_000_000i64..=1_000_000_000_000_000).boxed(),
            ),
            (1, gens::edges(i64::MIN..=i64::MAX).boxed()),
        ]))
    };
    (
        std::array::from_fn(|_| banded(-50.0..=500.0, MULTIPLE_EDGES)),
        std::array::from_fn(|_| banded(-3.0..=3.0, RATIO_EDGES)),
        banded(-500.0..=5_000.0, DE_EDGES),
        banded(0.0..=10.0, CR_EDGES),
        money(),
        money(),
        gens::option(gens::int(0u64..=u64::MAX)),
    )
}

/// `present`: fields with a value (0 to 13); 0 and 13 are the "no data" and
/// complete corners.
fn fundamentals_metrics(f: &FundamentalsTuple, _size: usize) -> Vec<(&'static str, f64)> {
    let present = f.0.iter().filter(|v| v.is_some()).count()
        + f.1.iter().filter(|v| v.is_some()).count()
        + [
            f.2.is_some(),
            f.3.is_some(),
            f.4.is_some(),
            f.5.is_some(),
            f.6.is_some(),
        ]
        .iter()
        .filter(|v| **v)
        .count();
    vec![("present", present as f64)]
}

pub fn to_fundamentals(f: &FundamentalsTuple) -> Fundamentals {
    let (
        [trailing_pe, forward_pe, price_to_book],
        [roe, margins, roa, revenue, earnings],
        de,
        cr,
        ev,
        ebitda,
        cap,
    ) = *f;
    Fundamentals {
        trailing_pe,
        forward_pe,
        price_to_book,
        return_on_equity: roe,
        profit_margins: margins,
        return_on_assets: roa,
        revenue_growth: revenue,
        earnings_growth: earnings,
        debt_to_equity: de,
        current_ratio: cr,
        enterprise_value: ev,
        ebitda,
        market_cap: cap,
    }
}

/// Two debt-to-equity readings, `lo <= hi`, often on a threshold.
#[ephyra::generator(metrics = pair_metrics)]
pub fn ordered_de_pairs() -> impl Gen<Value = (f64, f64)> {
    let lo = gens::frequency(vec![
        (1, gens::pick_from(DE_EDGES.to_vec()).boxed()),
        (3, gens::f64_range(-500.0..=5_000.0).boxed()),
    ]);
    lo.dependent(|lo: &f64| {
        let lo = *lo;
        let edges: Vec<f64> = DE_EDGES.iter().copied().filter(|e| *e >= lo).collect();
        let mut alternatives = vec![(3, gens::f64_range(lo..=5_000.0).boxed())];
        if !edges.is_empty() {
            alternatives.push((1, gens::pick_from(edges).boxed()));
        }
        gens::frequency(alternatives)
    })
}

/// `gap`: `hi - lo`; 0 is the equal-pair case.
fn pair_metrics(pair: &(f64, f64), _size: usize) -> Vec<(&'static str, f64)> {
    vec![("gap", pair.1 - pair.0)]
}

// ---------------------------------------------------------------------------
// Broker summaries
// ---------------------------------------------------------------------------

/// Broker codes, few enough that brokers often sit on both sides.
pub const CODES: &[&str] = &[
    "CC", "YP", "AK", "BK", "ZP", "KZ", "RX", "MG", "PD", "XL", "DX", "LG",
];

/// One broker row: (code index, lots, value, average price, kind).
pub type FlowTuple = (usize, Option<i64>, Option<i64>, Option<i64>, u8);

/// Footer figures: how each is drawn. `0` is missing, `1` an arbitrary
/// figure, `2` the listed brokers' sum plus `delta` (IPOT rounds the
/// footer and each row separately, so the sum can exceed it).
pub type Footer = (u8, i64);

/// A summary: (buyers, sellers, [total, buy, sell] footers, foreign net,
/// average price, investor, board, rounded).
pub type SummaryTuple = (
    Vec<FlowTuple>,
    Vec<FlowTuple>,
    [Footer; 3],
    Option<i64>,
    Option<i64>,
    u8,
    u8,
    bool,
);

fn idr_value() -> BoxGen<i64> {
    gens::frequency(vec![
        (12, gens::int(0i64..=10_000_000_000_000).boxed()),
        (1, gens::edges(0i64..=i64::MAX).boxed()),
    ])
    .boxed()
}

fn flow() -> impl Gen<Value = FlowTuple> {
    (
        gens::int(0..=CODES.len() - 1),
        gens::option(gens::int(0i64..=100_000_000)),
        gens::option(idr_value()),
        gens::option(gens::frequency(vec![
            (8, gens::int(1i64..=100_000).boxed()),
            (1, gens::edges(-1i64..=0).boxed()),
        ])),
        gens::int(0u8..=3),
    )
}

#[ephyra::generator(metrics = summary_metrics)]
pub fn broker_summaries() -> impl Gen<Value = SummaryTuple> {
    let footer = || {
        (
            gens::int(0u8..=2),
            gens::int(-2_000_000_000_000i64..=2_000_000_000_000),
        )
    };
    (
        gens::vec(flow()).len(0..=10),
        gens::vec(flow()).len(0..=10),
        [footer(), footer(), footer()],
        gens::option(gens::int(-10_000_000_000_000i64..=10_000_000_000_000)),
        gens::option(gens::int(0i64..=100_000)),
        gens::int(0u8..=2),
        gens::int(0u8..=3),
        gens::bool(),
    )
}

/// `buyers`, `sellers`: rows per side (0 to 10); `both sides`: buyer rows
/// whose code also sells; `rounded footers`: footers drawn as the rows' sum
/// plus a delta (the share-cap case).
fn summary_metrics(s: &SummaryTuple, _size: usize) -> Vec<(&'static str, f64)> {
    let both =
        s.0.iter()
            .filter(|b| s.1.iter().any(|x| x.0 == b.0))
            .count();
    let sums = s.2.iter().filter(|(mode, _)| *mode == 2).count();
    vec![
        ("buyers", s.0.len() as f64),
        ("sellers", s.1.len() as f64),
        ("both sides", both as f64),
        ("rounded footers", sums as f64),
    ]
}

fn to_flows(rows: &[FlowTuple]) -> Vec<BrokerFlow> {
    rows.iter()
        .enumerate()
        .map(|(i, (code, lots, value, average, kind))| BrokerFlow {
            rank: i as u32 + 1,
            code: CODES[*code].to_string(),
            name: None,
            kind: [
                None,
                Some(BrokerKind::Local),
                Some(BrokerKind::Foreign),
                Some(BrokerKind::StateOwned),
            ][usize::from(*kind)],
            lots: *lots,
            value: *value,
            average_price: *average,
        })
        .collect()
}

fn footer((mode, delta): Footer, listed: &[BrokerFlow]) -> Option<i64> {
    match mode {
        0 => None,
        1 => Some(delta.abs()),
        _ => listed
            .iter()
            .try_fold(0i64, |total, flow| total.checked_add(flow.value?))
            .and_then(|sum| sum.checked_add(delta))
            .map(|v| v.max(0)),
    }
}

pub fn to_summary(s: &SummaryTuple) -> BrokerSummary {
    let (buyers, sellers, [total, buy, sell], foreign_net, average, investor, board, rounded) = s;
    let buyers = to_flows(buyers);
    let sellers = to_flows(sellers);
    BrokerSummary {
        symbol: "BBCA.JK".to_string(),
        from: date(0),
        to: date(4),
        investor: BrokerInvestor::ALL[usize::from(*investor)],
        board: BrokerBoard::ALL[usize::from(*board)],
        total_value: footer(*total, &buyers),
        total_lots: None,
        average_price: *average,
        buy_value: footer(*buy, &buyers),
        sell_value: footer(*sell, &sellers),
        foreign_net_value: *foreign_net,
        rounded: *rounded,
        buyers,
        sellers,
    }
}

// ---------------------------------------------------------------------------
// Daily histories
// ---------------------------------------------------------------------------

/// One session: (close change from the previous close, volume, partial).
/// A zero change with zero volume is a no-trade filler bar.
pub type BarStep = (i64, u64, bool);

fn bar_step() -> impl Gen<Value = BarStep> {
    (
        gens::frequency(vec![
            (1, gens::constant(0i64).boxed()),
            (6, gens::int(-500i64..=500).boxed()),
        ]),
        gens::frequency(vec![
            (1, gens::constant(0u64).boxed()),
            (6, gens::int(1u64..=1_000_000_000).boxed()),
        ]),
        gens::bool_with(0.1),
    )
}

/// Up to 300 sessions, so the 200-day average has data.
#[ephyra::generator(metrics = history_metrics)]
pub fn histories() -> impl Gen<Value = Vec<BarStep>> {
    gens::vec(bar_step()).len(0..=300)
}

/// A history of at least one session, and bars after it.
#[ephyra::generator(metrics = tail_metrics)]
pub fn histories_with_tail() -> impl Gen<Value = (Vec<BarStep>, Vec<BarStep>)> {
    (
        gens::vec(bar_step()).len(1..=300),
        gens::vec(bar_step()).len(0..=5),
    )
}

/// `sessions`: bars; `fillers`: zero-change, zero-volume bars;
/// `partial`: bars flagged partial.
fn history_metrics(steps: &Vec<BarStep>, _size: usize) -> Vec<(&'static str, f64)> {
    vec![
        ("sessions", steps.len() as f64),
        (
            "fillers",
            steps.iter().filter(|(c, v, _)| *c == 0 && *v == 0).count() as f64,
        ),
        ("partial", steps.iter().filter(|s| s.2).count() as f64),
    ]
}

/// `sessions`: history bars; `tail`: bars after it.
fn tail_metrics(v: &(Vec<BarStep>, Vec<BarStep>), _size: usize) -> Vec<(&'static str, f64)> {
    vec![("sessions", v.0.len() as f64), ("tail", v.1.len() as f64)]
}

pub fn date(offset: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2025, 1, 6)
        .and_then(|d| d.checked_add_days(Days::new(offset)))
        .unwrap_or(NaiveDate::MAX)
}

/// Bars from steps: closes walk from 1000 and stay at least 1; a bar's range
/// spans its open (the previous close) and close.
pub fn to_bars(steps: &[BarStep], start: u64, first_open: i64) -> Vec<Ohlc> {
    let mut previous = first_open;
    steps
        .iter()
        .enumerate()
        .map(|(i, (change, volume, partial))| {
            let close = (previous + change).max(1);
            let bar = Ohlc {
                date: date(start + i as u64),
                open: Price::whole(previous),
                high: Price::whole(previous.max(close)),
                low: Price::whole(previous.min(close)),
                close: Price::whole(close),
                volume: *volume,
                partial: *partial,
            };
            previous = close;
            bar
        })
        .collect()
}
