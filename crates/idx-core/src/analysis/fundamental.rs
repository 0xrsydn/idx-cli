use serde::{Deserialize, Serialize};

use crate::api::types::Fundamentals;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthReport {
    pub revenue_growth: Option<f64>,
    pub earnings_growth: Option<f64>,
    pub revenue_growth_pct: Option<f64>,
    pub earnings_growth_pct: Option<f64>,
    pub revenue_signal: String,
    pub earnings_signal: String,
    pub overall_signal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValuationReport {
    pub pe_trailing: Option<f64>,
    pub pe_forward: Option<f64>,
    pub pb: Option<f64>,
    pub roe: Option<f64>,
    pub roe_pct: Option<f64>,
    pub net_margin: Option<f64>,
    pub net_margin_pct: Option<f64>,
    pub ev_ebitda: Option<f64>,
    pub pe_signal: String,
    pub pb_signal: String,
    pub roe_signal: String,
    pub margin_signal: String,
    pub ev_ebitda_signal: String,
    pub overall_signal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskReport {
    pub debt_to_equity: Option<f64>,
    pub debt_to_equity_pct: Option<f64>,
    pub current_ratio: Option<f64>,
    pub roa: Option<f64>,
    pub roa_pct: Option<f64>,
    pub de_signal: String,
    pub current_ratio_signal: String,
    pub overall_signal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FundamentalReport {
    pub symbol: String,
    pub growth: GrowthReport,
    pub valuation: ValuationReport,
    pub risk: RiskReport,
    pub overall_signal: String,
}

fn usable(value: Option<f64>) -> Option<f64> {
    value.filter(|value| (value * 100.0).is_finite())
}

fn usable_figures(fundamentals: &Fundamentals) -> Fundamentals {
    Fundamentals {
        trailing_pe: usable(fundamentals.trailing_pe),
        forward_pe: usable(fundamentals.forward_pe),
        price_to_book: usable(fundamentals.price_to_book),
        return_on_equity: usable(fundamentals.return_on_equity),
        profit_margins: usable(fundamentals.profit_margins),
        return_on_assets: usable(fundamentals.return_on_assets),
        revenue_growth: usable(fundamentals.revenue_growth),
        earnings_growth: usable(fundamentals.earnings_growth),
        debt_to_equity: usable(fundamentals.debt_to_equity),
        current_ratio: usable(fundamentals.current_ratio),
        ..fundamentals.clone()
    }
}

pub fn analyze_growth(fundamentals: &Fundamentals) -> GrowthReport {
    let fundamentals = &usable_figures(fundamentals);
    let revenue_signal = growth_signal(fundamentals.revenue_growth);
    let earnings_signal = growth_signal(fundamentals.earnings_growth);
    let positive = ["strong", "moderate"];
    let negative = ["declining", "contracting"];

    let overall_signal = if revenue_signal == "no data" && earnings_signal == "no data" {
        "no data"
    } else if positive.contains(&revenue_signal) && positive.contains(&earnings_signal) {
        "growing"
    } else if negative.contains(&revenue_signal) && negative.contains(&earnings_signal) {
        "shrinking"
    } else if revenue_signal == "no data" || earnings_signal == "no data" {
        let other = if earnings_signal == "no data" {
            revenue_signal
        } else {
            earnings_signal
        };
        if negative.contains(&other) {
            "mixed"
        } else {
            "incomplete data"
        }
    } else {
        "mixed"
    };

    GrowthReport {
        revenue_growth: fundamentals.revenue_growth,
        earnings_growth: fundamentals.earnings_growth,
        revenue_growth_pct: ratio_pct(fundamentals.revenue_growth),
        earnings_growth_pct: ratio_pct(fundamentals.earnings_growth),
        revenue_signal: revenue_signal.to_string(),
        earnings_signal: earnings_signal.to_string(),
        overall_signal: overall_signal.to_string(),
    }
}

pub fn analyze_valuation(fundamentals: &Fundamentals) -> ValuationReport {
    let fundamentals = &usable_figures(fundamentals);
    let ev_ebitda = match (fundamentals.enterprise_value, fundamentals.ebitda) {
        (Some(ev), Some(ebitda)) if ebitda > 0 => Some(round2(ev as f64 / ebitda as f64)),
        _ => None,
    };

    let pe_signal = pe_signal(fundamentals.trailing_pe);
    let pb_signal = pb_signal(fundamentals.price_to_book);
    let ev_ebitda_signal = ev_ebitda_signal(ev_ebitda);
    let cheap = ["deep value", "undervalued"];
    let rich = ["premium", "expensive"];
    let price_signals: Vec<&str> = [pe_signal, pb_signal, ev_ebitda_signal]
        .into_iter()
        .filter(|signal| *signal != "no data")
        .collect();

    let overall_signal = if price_signals.is_empty() {
        "no data"
    } else {
        let cheap_count = price_signals
            .iter()
            .filter(|signal| cheap.contains(signal))
            .count();
        let rich_count = price_signals
            .iter()
            .filter(|signal| rich.contains(signal))
            .count();

        if cheap_count > price_signals.len() / 2 {
            "undervalued"
        } else if rich_count > price_signals.len() / 2 {
            "expensive"
        } else {
            "fairly valued"
        }
    };

    ValuationReport {
        pe_trailing: fundamentals.trailing_pe,
        pe_forward: fundamentals.forward_pe,
        pb: fundamentals.price_to_book,
        roe: fundamentals.return_on_equity,
        roe_pct: ratio_pct(fundamentals.return_on_equity),
        net_margin: fundamentals.profit_margins,
        net_margin_pct: ratio_pct(fundamentals.profit_margins),
        ev_ebitda,
        pe_signal: pe_signal.to_string(),
        pb_signal: pb_signal.to_string(),
        roe_signal: roe_signal(fundamentals.return_on_equity).to_string(),
        margin_signal: margin_signal(fundamentals.profit_margins).to_string(),
        ev_ebitda_signal: ev_ebitda_signal.to_string(),
        overall_signal: overall_signal.to_string(),
    }
}

pub fn analyze_risk(fundamentals: &Fundamentals) -> RiskReport {
    let fundamentals = &usable_figures(fundamentals);
    let de_signal = de_signal(fundamentals.debt_to_equity);
    let current_ratio_signal = cr_signal(fundamentals.current_ratio);

    let overall_signal = if matches!(de_signal, "highly leveraged" | "negative equity")
        || current_ratio_signal == "weak"
    {
        "high risk"
    } else if de_signal == "no data" && current_ratio_signal == "no data" {
        "no data"
    } else if de_signal == "no data" || current_ratio_signal == "no data" {
        "incomplete data"
    } else if de_signal == "conservative" && matches!(current_ratio_signal, "strong" | "adequate") {
        "low risk"
    } else {
        "moderate risk"
    };

    RiskReport {
        debt_to_equity: fundamentals.debt_to_equity.map(pct_ratio),
        debt_to_equity_pct: fundamentals.debt_to_equity.map(round2),
        current_ratio: fundamentals.current_ratio,
        roa: fundamentals.return_on_assets,
        roa_pct: ratio_pct(fundamentals.return_on_assets),
        de_signal: de_signal.to_string(),
        current_ratio_signal: current_ratio_signal.to_string(),
        overall_signal: overall_signal.to_string(),
    }
}

pub fn analyze_fundamental(symbol: &str, fundamentals: &Fundamentals) -> FundamentalReport {
    let growth = analyze_growth(fundamentals);
    let valuation = analyze_valuation(fundamentals);
    let risk = analyze_risk(fundamentals);

    let overall_signal = if growth.overall_signal == "growing"
        && matches!(
            valuation.overall_signal.as_str(),
            "undervalued" | "fairly valued"
        )
        && matches!(risk.overall_signal.as_str(), "low risk" | "moderate risk")
    {
        "healthy"
    } else if growth.overall_signal == "shrinking" && risk.overall_signal == "high risk" {
        "weak"
    } else if [
        &growth.overall_signal,
        &valuation.overall_signal,
        &risk.overall_signal,
    ]
    .into_iter()
    .all(|signal| *signal == "no data")
    {
        "no data"
    } else {
        "mixed"
    };

    FundamentalReport {
        symbol: symbol.to_string(),
        growth,
        valuation,
        risk,
        overall_signal: overall_signal.to_string(),
    }
}

fn growth_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value >= 0.20 {
        "strong"
    } else if value >= 0.10 {
        "moderate"
    } else if value >= 0.0 {
        "slow"
    } else if value >= -0.10 {
        "declining"
    } else {
        "contracting"
    }
}

fn pe_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value <= 0.0 {
        "no data"
    } else if value < 8.0 {
        "deep value"
    } else if value < 15.0 {
        "undervalued"
    } else if value < 25.0 {
        "fairly valued"
    } else if value < 40.0 {
        "premium"
    } else {
        "expensive"
    }
}

fn pb_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value <= 0.0 {
        "no data"
    } else if value < 1.0 {
        "deep value"
    } else if value < 2.0 {
        "undervalued"
    } else if value < 4.0 {
        "fairly valued"
    } else {
        "expensive"
    }
}

fn roe_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value >= 0.20 {
        "excellent"
    } else if value >= 0.15 {
        "strong"
    } else if value >= 0.10 {
        "adequate"
    } else if value >= 0.0 {
        "weak"
    } else {
        "negative"
    }
}

fn margin_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value >= 0.20 {
        "excellent"
    } else if value >= 0.10 {
        "healthy"
    } else if value >= 0.05 {
        "adequate"
    } else if value >= 0.0 {
        "thin"
    } else {
        "negative"
    }
}

fn ev_ebitda_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value <= 0.0 {
        "no data"
    } else if value < 8.0 {
        "undervalued"
    } else if value < 14.0 {
        "fairly valued"
    } else if value < 20.0 {
        "premium"
    } else {
        "expensive"
    }
}

fn de_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value < 0.0 {
        "negative equity"
    } else if value < 50.0 {
        "conservative"
    } else if value < 100.0 {
        "moderate"
    } else if value < 200.0 {
        "leveraged"
    } else {
        "highly leveraged"
    }
}

fn cr_signal(value: Option<f64>) -> &'static str {
    let Some(value) = value else {
        return "no data";
    };
    if value >= 2.0 {
        "strong"
    } else if value >= 1.5 {
        "adequate"
    } else if value >= 1.0 {
        "tight"
    } else {
        "weak"
    }
}

fn ratio_pct(value: Option<f64>) -> Option<f64> {
    value.map(|value| round2(value * 100.0))
}

fn pct_ratio(pct: f64) -> f64 {
    let scaled = pct * 10_000.0;
    if scaled.is_finite() {
        scaled.round() / 1_000_000.0
    } else {
        pct / 100.0
    }
}

fn round2(value: f64) -> f64 {
    let scaled = value * 100.0;
    if scaled.is_finite() {
        scaled.round() / 100.0
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Fundamentals, analyze_fundamental, analyze_growth, analyze_risk, analyze_valuation,
        cr_signal, de_signal, ev_ebitda_signal, growth_signal, margin_signal, pb_signal, pe_signal,
        roe_signal,
    };

    fn sample_fundamentals() -> Fundamentals {
        Fundamentals {
            trailing_pe: Some(12.5),
            forward_pe: Some(11.0),
            price_to_book: Some(1.8),
            return_on_equity: Some(0.18),
            profit_margins: Some(0.12),
            return_on_assets: Some(0.06),
            revenue_growth: Some(0.12),
            earnings_growth: Some(0.22),
            debt_to_equity: Some(40.0),
            current_ratio: Some(1.6),
            enterprise_value: Some(120),
            ebitda: Some(15),
            market_cap: Some(100),
        }
    }

    #[test]
    fn missing_valuation_and_risk_data_is_not_healthy() {
        let fundamentals = Fundamentals {
            revenue_growth: Some(0.12),
            earnings_growth: Some(0.22),
            ..Fundamentals::default()
        };
        let report = analyze_fundamental("X.JK", &fundamentals);
        assert_eq!(report.growth.overall_signal, "growing");
        assert_eq!(report.overall_signal, "mixed");
    }

    #[test]
    fn negative_equity_is_high_risk_and_not_healthy() {
        let mut fundamentals = sample_fundamentals();
        fundamentals.debt_to_equity = Some(-10.0);
        assert_eq!(analyze_risk(&fundamentals).overall_signal, "high risk");
        assert_eq!(
            analyze_fundamental("X.JK", &fundamentals).overall_signal,
            "mixed"
        );

        fundamentals.debt_to_equity = Some(250.0);
        fundamentals.current_ratio = None;
        assert_eq!(
            analyze_risk(&fundamentals).overall_signal,
            "high risk",
            "known heavy leverage decides even with the current ratio missing"
        );
    }

    #[test]
    fn debt_to_equity_is_a_ratio_with_a_percent_twin_like_every_other_pair() {
        let fundamentals = Fundamentals {
            debt_to_equity: Some(64.6374),
            return_on_assets: Some(0.0374),
            ..Fundamentals::default()
        };
        let risk = analyze_risk(&fundamentals);
        assert_eq!(risk.debt_to_equity, Some(0.646374));
        assert_eq!(risk.debt_to_equity_pct, Some(64.64));
        assert_eq!(risk.roa_pct, Some(3.74));
        assert_eq!(risk.de_signal, "moderate");

        let bank = Fundamentals {
            debt_to_equity: Some(0.5967),
            ..Fundamentals::default()
        };
        let risk = analyze_risk(&bank);
        assert_eq!(risk.debt_to_equity, Some(0.005967));
        assert_eq!(risk.debt_to_equity_pct, Some(0.6));
        assert_eq!(
            risk.de_signal, "conservative",
            "0.60% debt to equity is 0.006x, not 0.6x"
        );

        let missing = analyze_risk(&Fundamentals::default());
        assert_eq!(missing.debt_to_equity, None);
        assert_eq!(missing.debt_to_equity_pct, None);
    }

    #[test]
    fn growth_signal_thresholds_match_python() {
        assert_eq!(growth_signal(None), "no data");
        assert_eq!(growth_signal(Some(0.20)), "strong");
        assert_eq!(growth_signal(Some(0.10)), "moderate");
        assert_eq!(growth_signal(Some(0.0)), "slow");
        assert_eq!(growth_signal(Some(-0.10)), "declining");
        assert_eq!(growth_signal(Some(-0.11)), "contracting");
    }

    #[test]
    fn valuation_signal_thresholds_match_python() {
        assert_eq!(pe_signal(None), "no data");
        assert_eq!(pe_signal(Some(7.9)), "deep value");
        assert_eq!(pe_signal(Some(14.9)), "undervalued");
        assert_eq!(pe_signal(Some(24.9)), "fairly valued");
        assert_eq!(pe_signal(Some(39.9)), "premium");
        assert_eq!(pe_signal(Some(40.0)), "expensive");

        assert_eq!(pb_signal(Some(0.9)), "deep value");
        assert_eq!(pb_signal(Some(1.9)), "undervalued");
        assert_eq!(pb_signal(Some(3.9)), "fairly valued");
        assert_eq!(pb_signal(Some(4.0)), "expensive");

        assert_eq!(roe_signal(Some(0.20)), "excellent");
        assert_eq!(roe_signal(Some(0.15)), "strong");
        assert_eq!(roe_signal(Some(0.10)), "adequate");
        assert_eq!(roe_signal(Some(0.0)), "weak");
        assert_eq!(roe_signal(Some(-0.01)), "negative");

        assert_eq!(margin_signal(Some(0.20)), "excellent");
        assert_eq!(margin_signal(Some(0.10)), "healthy");
        assert_eq!(margin_signal(Some(0.05)), "adequate");
        assert_eq!(margin_signal(Some(0.0)), "thin");
        assert_eq!(margin_signal(Some(-0.01)), "negative");

        assert_eq!(ev_ebitda_signal(Some(7.9)), "undervalued");
        assert_eq!(ev_ebitda_signal(Some(13.9)), "fairly valued");
        assert_eq!(ev_ebitda_signal(Some(19.9)), "premium");
        assert_eq!(ev_ebitda_signal(Some(20.0)), "expensive");
    }

    #[test]
    fn risk_signal_thresholds_match_python() {
        assert_eq!(de_signal(None), "no data");
        assert_eq!(de_signal(Some(-1.0)), "negative equity");
        assert_eq!(de_signal(Some(49.9)), "conservative");
        assert_eq!(de_signal(Some(99.9)), "moderate");
        assert_eq!(de_signal(Some(199.9)), "leveraged");
        assert_eq!(de_signal(Some(200.0)), "highly leveraged");

        assert_eq!(cr_signal(None), "no data");
        assert_eq!(cr_signal(Some(2.0)), "strong");
        assert_eq!(cr_signal(Some(1.5)), "adequate");
        assert_eq!(cr_signal(Some(1.0)), "tight");
        assert_eq!(cr_signal(Some(0.99)), "weak");
    }

    #[test]
    fn report_overalls_match_python_logic() {
        let fundamentals = sample_fundamentals();

        let growth = analyze_growth(&fundamentals);
        assert_eq!(growth.overall_signal, "growing");

        let valuation = analyze_valuation(&fundamentals);
        assert_eq!(valuation.overall_signal, "undervalued");
        assert_eq!(valuation.ev_ebitda, Some(8.0));

        let risk = analyze_risk(&fundamentals);
        assert_eq!(risk.overall_signal, "low risk");
        assert_eq!(risk.debt_to_equity, Some(0.4));
        assert_eq!(risk.debt_to_equity_pct, Some(40.0));

        let fundamental = analyze_fundamental("BBCA.JK", &fundamentals);
        assert_eq!(fundamental.overall_signal, "healthy");
    }

    #[test]
    fn incomplete_growth_and_high_risk_paths_match_python_logic() {
        let mut fundamentals = sample_fundamentals();
        fundamentals.revenue_growth = None;
        fundamentals.earnings_growth = Some(0.05);
        fundamentals.debt_to_equity = Some(250.0);
        fundamentals.current_ratio = Some(0.9);

        let growth = analyze_growth(&fundamentals);
        assert_eq!(growth.overall_signal, "incomplete data");

        let risk = analyze_risk(&fundamentals);
        assert_eq!(risk.overall_signal, "high risk");
    }

    #[test]
    fn figures_that_are_not_finite_read_as_no_data() {
        let fundamentals = Fundamentals {
            revenue_growth: Some(f64::NAN),
            earnings_growth: Some(f64::NEG_INFINITY),
            debt_to_equity: Some(f64::NAN),
            current_ratio: Some(f64::INFINITY),
            return_on_equity: Some(f64::MAX),
            ..Fundamentals::default()
        };
        let report = analyze_fundamental("X.JK", &fundamentals);
        assert_eq!(
            report.growth.revenue_signal, "no data",
            "NaN growth is not contracting"
        );
        assert_eq!(report.growth.revenue_growth, None);
        assert_eq!(report.growth.earnings_growth_pct, None);
        assert_eq!(
            report.risk.de_signal, "no data",
            "NaN debt is not highly leveraged"
        );
        assert_eq!(report.risk.debt_to_equity, None);
        assert_eq!(report.risk.current_ratio, None);
        assert_eq!(
            report.valuation.roe, None,
            "a ratio with no finite percentage is no data"
        );
        assert_eq!(report.overall_signal, "no data");
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{Fundamentals, analyze_fundamental, de_signal};

        const DE_ORDER: [&str; 5] = [
            "negative equity",
            "conservative",
            "moderate",
            "leveraged",
            "highly leveraged",
        ];

        fn figure() -> impl Strategy<Value = Option<f64>> {
            prop_oneof![
                1 => Just(None),
                1 => prop::sample::select(vec![
                    0.0,
                    -0.0,
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::MAX,
                    f64::MIN,
                    f64::MIN_POSITIVE,
                    1e306,
                    -1e306,
                    2e306,
                    0.20,
                    0.10,
                    -0.10,
                    50.0,
                    100.0,
                    200.0,
                ])
                .prop_map(Some),
                3 => (-5.0..5.0f64).prop_map(Some),
                2 => (-500.0..500.0f64).prop_map(Some),
                1 => any::<f64>().prop_map(Some),
            ]
        }

        fn fundamentals() -> impl Strategy<Value = Fundamentals> {
            (
                prop::collection::vec(figure(), 10),
                prop::option::of(any::<i64>()),
                prop::option::of(any::<i64>()),
                prop::option::of(any::<u64>()),
            )
                .prop_map(|(f, enterprise_value, ebitda, market_cap)| Fundamentals {
                    trailing_pe: f[0],
                    forward_pe: f[1],
                    price_to_book: f[2],
                    return_on_equity: f[3],
                    profit_margins: f[4],
                    return_on_assets: f[5],
                    revenue_growth: f[6],
                    earnings_growth: f[7],
                    debt_to_equity: f[8],
                    current_ratio: f[9],
                    enterprise_value,
                    ebitda,
                    market_cap,
                })
        }

        fn round2(value: f64) -> f64 {
            (value * 100.0).round() / 100.0
        }

        fn close(a: f64, b: f64) -> bool {
            (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
        }

        fn twin_holds(
            name: &str,
            input: Option<f64>,
            ratio: Option<f64>,
            pct: Option<f64>,
        ) -> Result<(), TestCaseError> {
            let usable = input.filter(|value| (value * 100.0).is_finite());
            prop_assert_eq!(
                ratio.map(f64::to_bits),
                usable.map(f64::to_bits),
                "{}: the ratio is the finite input",
                name
            );
            prop_assert_eq!(
                pct.is_some(),
                ratio.is_some(),
                "{}: a percentage exactly when there is a ratio",
                name
            );
            if let (Some(ratio), Some(pct)) = (ratio, pct) {
                prop_assert!(pct.is_finite(), "{}: {} is not finite", name, pct);
                let scaled = ratio * 100.0;
                let expected = if (scaled * 100.0).is_finite() {
                    round2(scaled)
                } else {
                    scaled
                };
                prop_assert!(
                    close(pct, expected),
                    "{}: {} is not round2({} * 100)",
                    name,
                    pct,
                    ratio
                );
            }
            Ok(())
        }

        proptest! {
            #[test]
            fn every_percentage_is_its_ratio_times_a_hundred_rounded(f in fundamentals()) {
                let report = analyze_fundamental("X.JK", &f);
                twin_holds("revenue_growth", f.revenue_growth, report.growth.revenue_growth, report.growth.revenue_growth_pct)?;
                twin_holds("earnings_growth", f.earnings_growth, report.growth.earnings_growth, report.growth.earnings_growth_pct)?;
                twin_holds("roe", f.return_on_equity, report.valuation.roe, report.valuation.roe_pct)?;
                twin_holds("net_margin", f.profit_margins, report.valuation.net_margin, report.valuation.net_margin_pct)?;
                twin_holds("roa", f.return_on_assets, report.risk.roa, report.risk.roa_pct)?;

                let usable = f.debt_to_equity.filter(|value| (value * 100.0).is_finite());
                let risk = &report.risk;
                prop_assert_eq!(risk.debt_to_equity_pct.is_some(), usable.is_some());
                prop_assert_eq!(risk.debt_to_equity.is_some(), usable.is_some());
                if let (Some(input), Some(ratio), Some(pct)) = (usable, risk.debt_to_equity, risk.debt_to_equity_pct) {
                    prop_assert!(ratio.is_finite() && pct.is_finite(), "{} -> {} / {}", input, ratio, pct);
                    let expected = if (input * 100.0).is_finite() { round2(input) } else { input };
                    prop_assert!(close(pct, expected), "debt_to_equity_pct {} is not round2({})", pct, input);
                    prop_assert!(
                        (ratio * 100.0 - pct).abs() <= 0.005 + 1e-9 * pct.abs().max(1.0),
                        "debt_to_equity {} is not debt_to_equity_pct {} over a hundred",
                        ratio,
                        pct
                    );
                }
            }

            #[test]
            fn more_debt_never_reads_as_less_leverage(a in figure(), b in figure()) {
                let usable = |value: Option<f64>| value.filter(|value| (value * 100.0).is_finite());
                let (Some(low), Some(high)) = (usable(a), usable(b)) else {
                    return Ok(());
                };
                let (low, high) = if low <= high { (low, high) } else { (high, low) };
                let rank = |value: f64| DE_ORDER.iter().position(|signal| *signal == de_signal(Some(value)));
                prop_assert!(rank(low).is_some() && rank(high).is_some());
                prop_assert!(
                    rank(low) <= rank(high),
                    "{} reads {} but {} reads {}",
                    low,
                    de_signal(Some(low)),
                    high,
                    de_signal(Some(high))
                );
            }

            #[test]
            fn every_signal_is_one_the_report_documents(f in fundamentals()) {
                let report = analyze_fundamental("X.JK", &f);
                let one_of = |signal: &str, allowed: &[&str]| allowed.contains(&signal);
                let growth = ["strong", "moderate", "slow", "declining", "contracting", "no data"];
                let pe = ["deep value", "undervalued", "fairly valued", "premium", "expensive", "no data"];
                let pb = ["deep value", "undervalued", "fairly valued", "expensive", "no data"];
                let roe = ["excellent", "strong", "adequate", "weak", "negative", "no data"];
                let margin = ["excellent", "healthy", "adequate", "thin", "negative", "no data"];
                let ev = ["undervalued", "fairly valued", "premium", "expensive", "no data"];
                let de = ["negative equity", "conservative", "moderate", "leveraged", "highly leveraged", "no data"];
                let cr = ["strong", "adequate", "tight", "weak", "no data"];
                let checks: [(&str, &str, &[&str]); 14] = [
                    ("revenue", &report.growth.revenue_signal, &growth),
                    ("earnings", &report.growth.earnings_signal, &growth),
                    ("growth", &report.growth.overall_signal, &["growing", "shrinking", "mixed", "incomplete data", "no data"]),
                    ("pe", &report.valuation.pe_signal, &pe),
                    ("pb", &report.valuation.pb_signal, &pb),
                    ("roe", &report.valuation.roe_signal, &roe),
                    ("margin", &report.valuation.margin_signal, &margin),
                    ("ev_ebitda", &report.valuation.ev_ebitda_signal, &ev),
                    ("valuation", &report.valuation.overall_signal, &["undervalued", "fairly valued", "expensive", "no data"]),
                    ("de", &report.risk.de_signal, &de),
                    ("current_ratio", &report.risk.current_ratio_signal, &cr),
                    ("risk", &report.risk.overall_signal, &["low risk", "moderate risk", "high risk", "incomplete data", "no data"]),
                    ("overall", &report.overall_signal, &["healthy", "weak", "mixed", "no data"]),
                    ("ev_ebitda finite", if report.valuation.ev_ebitda.is_none_or(f64::is_finite) { "ok" } else { "infinite" }, &["ok"]),
                ];
                for (name, signal, allowed) in checks {
                    prop_assert!(one_of(signal, allowed), "{} signal {:?} is not one of {:?} for {:?}", name, signal, allowed, f);
                }
            }
        }
    }
}
