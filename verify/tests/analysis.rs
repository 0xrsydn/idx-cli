//! `idx_core::analysis`: fundamental signals, bandarmology tiers, and the
//! technical report.

use idx_core::analysis::bandar::{BandarSignal, TIERS, analyze_bandar};
use idx_core::analysis::fundamental::{analyze_fundamental, analyze_risk};
use idx_core::analysis::report::build_technical_report;
use idx_core::api::types::Fundamentals;
use idx_core::broker::types::BrokerFlow;
use idx_verify::analysis::{
    BarStep, FundamentalsTuple, SummaryTuple, broker_summaries, fundamentals, histories,
    histories_with_tail, ordered_de_pairs, to_bars, to_fundamentals, to_summary,
};

// ---------------------------------------------------------------------------
// Fundamentals
// ---------------------------------------------------------------------------

/// `pct` is `ratio * 100` rounded to two decimals.
fn assert_pct(name: &str, ratio: Option<f64>, pct: Option<f64>) {
    match (ratio, pct) {
        (None, None) => {}
        (Some(ratio), Some(pct)) => {
            let exact = ratio * 100.0;
            assert!(
                (pct - exact).abs() <= 0.005 + 1e-9 * exact.abs().max(1.0),
                "{name}: {ratio} as a percentage read {pct}"
            );
            assert_eq!(
                (pct * 100.0).round() / 100.0,
                pct,
                "{name}: {pct} has more than 2 decimals"
            );
        }
        _ => panic!("{name}: ratio {ratio:?} but percentage {pct:?}"),
    }
}

#[ephyra::test(gen = fundamentals(), tests = 5_000)]
fn fundamental_percentages_match_their_ratios(f: FundamentalsTuple) {
    let fundamentals = to_fundamentals(&f);
    let report = analyze_fundamental("BBCA.JK", &fundamentals);
    let (g, v, r) = (&report.growth, &report.valuation, &report.risk);
    assert_pct("revenue growth", g.revenue_growth, g.revenue_growth_pct);
    assert_pct("earnings growth", g.earnings_growth, g.earnings_growth_pct);
    assert_pct("roe", v.roe, v.roe_pct);
    assert_pct("net margin", v.net_margin, v.net_margin_pct);
    assert_pct("roa", r.roa, r.roa_pct);
    // Yahoo sends debt to equity in percent; the report gives the ratio
    // (to 1e-6) and the percentage (to 2 decimals).
    match (
        fundamentals.debt_to_equity,
        r.debt_to_equity,
        r.debt_to_equity_pct,
    ) {
        (None, None, None) => {}
        (Some(sent), Some(ratio), Some(pct)) => {
            assert!(
                (ratio * 100.0 - sent).abs() <= 5e-5 + 1e-9 * sent.abs(),
                "D/E ratio {ratio} of {sent}%"
            );
            assert!(
                (pct - sent).abs() <= 0.005 + 1e-9 * sent.abs(),
                "D/E {pct}% of {sent}%"
            );
        }
        other => panic!("debt to equity {other:?}"),
    }
}

const DE_SIGNALS: [&str; 5] = [
    "negative equity",
    "conservative",
    "moderate",
    "leveraged",
    "highly leveraged",
];

fn de_rank(debt_to_equity: f64) -> usize {
    let risk = analyze_risk(&Fundamentals {
        debt_to_equity: Some(debt_to_equity),
        ..Fundamentals::default()
    });
    DE_SIGNALS
        .iter()
        .position(|s| *s == risk.de_signal)
        .unwrap_or_else(|| panic!("unknown de_signal {:?}", risk.de_signal))
}

#[ephyra::test(gen = ordered_de_pairs(), tests = 5_000)]
fn more_debt_never_reads_safer(lo: f64, hi: f64) {
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    assert!(
        de_rank(lo) <= de_rank(hi),
        "D/E {lo}% read riskier than {hi}%"
    );
    assert_eq!(
        de_rank(lo) == 0,
        lo < 0.0,
        "only negative equity reads negative: {lo}"
    );
}

#[ephyra::test(gen = fundamentals(), tests = 5_000)]
fn overall_signals_follow_their_parts(f: FundamentalsTuple) {
    let report = analyze_fundamental("BBCA.JK", &to_fundamentals(&f));
    let (g, v, r) = (&report.growth, &report.valuation, &report.risk);
    let high_risk = matches!(r.de_signal.as_str(), "highly leveraged" | "negative equity")
        || r.current_ratio_signal == "weak";
    assert_eq!(r.overall_signal == "high risk", high_risk, "{r:?}");
    assert_eq!(r.de_signal == "no data", f.2.is_none());
    match report.overall_signal.as_str() {
        "healthy" => {
            assert_eq!(g.overall_signal, "growing");
            assert!(matches!(
                v.overall_signal.as_str(),
                "undervalued" | "fairly valued"
            ));
            assert!(matches!(
                r.overall_signal.as_str(),
                "low risk" | "moderate risk"
            ));
        }
        "weak" => assert!(g.overall_signal == "shrinking" && r.overall_signal == "high risk"),
        "no data" => assert!(
            [&g.overall_signal, &v.overall_signal, &r.overall_signal]
                .iter()
                .all(|s| *s == "no data")
        ),
        "mixed" => {}
        other => panic!("unknown overall signal {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Bandarmology
// ---------------------------------------------------------------------------

/// The exact sum of `flows`' values; `None` when one lacks it or it
/// overflows an `i64`.
fn exact_sum(flows: &[BrokerFlow]) -> Option<i64> {
    let total: Option<i128> = flows.iter().map(|f| f.value.map(i128::from)).sum();
    total.and_then(|t| i64::try_from(t).ok())
}

#[ephyra::test(gen = broker_summaries(), tests = 5_000)]
fn bandar_tiers_are_exact_and_bounded(s: SummaryTuple) {
    let summary = to_summary(&s);
    for top in TIERS {
        let report = analyze_bandar(&summary, top);
        assert_eq!(
            report.tiers.iter().map(|t| t.top).collect::<Vec<_>>(),
            TIERS
        );
        let headline = report
            .tiers
            .iter()
            .find(|t| t.top == top)
            .expect("headline tier");
        assert_eq!(
            (report.signal, report.imbalance_bps),
            (headline.signal, headline.imbalance_bps)
        );

        let mut previous_buy_share = None;
        for tier in &report.tiers {
            let n = usize::from(tier.top);
            let buyers = &summary.buyers[..n.min(summary.buyers.len())];
            let sellers = &summary.sellers[..n.min(summary.sellers.len())];
            assert_eq!(tier.buy_value, exact_sum(buyers), "top {n} buy value");
            assert_eq!(tier.sell_value, exact_sum(sellers), "top {n} sell value");
            assert_eq!(
                tier.imbalance_value,
                tier.buy_value
                    .zip(tier.sell_value)
                    .and_then(|(b, s)| b.checked_sub(s))
            );
            for share in [tier.buy_share_bps, tier.sell_share_bps]
                .into_iter()
                .flatten()
            {
                assert!((0..=10_000).contains(&share), "top {n} share {share} bps");
            }
            if let Some(imbalance) = tier.imbalance_bps {
                assert!(
                    (-10_000..=10_000).contains(&imbalance),
                    "top {n} imbalance {imbalance}"
                );
                let (b, s) = (
                    tier.buy_share_bps.expect("buy share"),
                    tier.sell_share_bps.expect("sell share"),
                );
                assert!(
                    (imbalance - (b - s)).abs() <= 1,
                    "top {n}: {imbalance} vs {b} - {s}"
                );
            }
            assert_eq!(
                tier.signal,
                tier.imbalance_bps.map(BandarSignal::from_imbalance_bps)
            );
            if let (Some(before), Some(now)) = (previous_buy_share, tier.buy_share_bps) {
                assert!(
                    now >= before,
                    "top {n} buy share fell from {before} to {now}"
                );
            }
            previous_buy_share = tier.buy_share_bps;
            for (average, flows) in [(tier.buy_average, buyers), (tier.sell_average, sellers)] {
                let Some(average) = average else { continue };
                let prices = flows
                    .iter()
                    .filter(|f| f.value.is_some_and(|v| v > 0))
                    .filter_map(|f| f.average_price);
                let (lo, hi) =
                    prices.fold((i64::MAX, i64::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
                assert!(
                    lo - 1 <= average && average <= hi + 1,
                    "top {n} vwap {average} outside {lo}..={hi}"
                );
            }
        }

        assert!(report.both_sides.is_sorted());
        for code in &report.both_sides {
            assert!(summary.buyers.iter().any(|b| &b.code == code));
            assert!(summary.sellers.iter().any(|b| &b.code == code));
        }
        if let (Some(net), Some(total)) = (
            summary.foreign_net_value,
            summary.total_value.filter(|t| *t > 0),
        ) {
            let expected = i64::try_from(i128::from(net) * 10_000 / i128::from(total)).ok();
            assert_eq!(report.foreign_net_bps, expected);
        }
    }
}

// ---------------------------------------------------------------------------
// Technical report
// ---------------------------------------------------------------------------

#[ephyra::test(gen = histories(), tests = 2_000)]
fn technical_readings_stay_in_range(steps: Vec<BarStep>) {
    let bars = to_bars(&steps, 0, 1_000);
    let report = match build_technical_report("BBCA.JK", &bars) {
        Ok(report) => report,
        Err(e) => {
            assert!(
                bars.is_empty(),
                "history of {} bars refused: {e}",
                bars.len()
            );
            return;
        }
    };
    let closes: Vec<f64> = bars.iter().map(|b| b.close.to_f64()).collect();
    let (lo, hi) = closes
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), c| (lo.min(*c), hi.max(*c)));
    if let Some(rsi) = report.rsi14 {
        assert!((0.0..=100.0).contains(&rsi), "RSI {rsi}");
    }
    for sma in [report.sma20, report.sma50, report.sma200]
        .into_iter()
        .flatten()
    {
        assert!(
            lo - 1e-6 <= sma && sma <= hi + 1e-6,
            "SMA {sma} outside {lo}..={hi}"
        );
    }
    for value in [
        report.macd.line,
        report.macd.signal,
        report.macd.histogram,
        report.volume.average20,
        report.volume.ratio20,
    ]
    .into_iter()
    .flatten()
    {
        assert!(value.is_finite(), "{report:?}");
    }
    if let Some(ratio) = report.volume.ratio20 {
        assert!(ratio >= 0.0);
    }
    assert!(bars.iter().any(|b| b.date == report.as_of));
}

#[ephyra::test(gen = histories_with_tail(), tests = 1_000)]
fn trailing_partial_sessions_are_ignored(history: Vec<BarStep>, tail: Vec<BarStep>) {
    let mut complete = to_bars(&history, 0, 1_000);
    if let Some(last) = complete.last_mut() {
        last.partial = false;
    }
    let last_close = complete.last().map_or(1_000, |b| b.close.to_f64() as i64);
    let mut partial = to_bars(&tail, complete.len() as u64, last_close);
    for bar in &mut partial {
        bar.partial = true;
    }
    let with_tail = [complete.clone(), partial].concat();
    let report = |bars| {
        build_technical_report("BBCA.JK", bars)
            .ok()
            .and_then(|r| serde_json::to_value(r).ok())
    };
    assert_eq!(report(&with_tail), report(&complete));
}
