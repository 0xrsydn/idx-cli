//! Parsers of upstream pages: never panic, and either read bounded values
//! or fail with a clean `IdxError`.

use chrono::NaiveDate;
use idx_core::api::idx::parse_stock_summary;
use idx_core::api::ipot::{IpotPage, parse_broker_summary, parse_figure};
use idx_core::error::ErrorCode;
use idx_core::ownership::entities::normalize_ksei_row;
use idx_core::ownership::parser::{classify_stext_xml, parse_stext_xml};
use idx_verify::names::numeric_texts;
use idx_verify::parsers::{
    IDX_SUMMARIES, IPOT_PAGES, IdxRow, Mutated, ROW_DATES, STEXT_PAGES, STOCK_CODES, apply,
    idx_answers, idx_json, mutated_idx_summaries, mutated_ipot_pages, mutated_stext_pages,
};

// ---------------------------------------------------------------------------
// IPOT figures and pages
// ---------------------------------------------------------------------------

#[ephyra::test(tests = 5_000)]
fn ipot_whole_figures_round_trip(n: i64) {
    let digits = n.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(d);
    }
    let text = if n < 0 {
        format!("-{grouped}")
    } else {
        grouped
    };
    let expected = if n == i64::MIN {
        None
    } else {
        Some((n, false))
    };
    assert_eq!(parse_figure(&text), expected, "{text:?}");
}

#[ephyra::test(tests = 5_000)]
fn ipot_abbreviated_figures_are_exact(
    whole: u32,
    fraction: u16,
    places: u8,
    unit: u8,
    lower: bool,
    negative: bool,
) {
    let (suffix, exponent) = [('K', 3u32), ('M', 6), ('B', 9), ('T', 12)][usize::from(unit % 4)];
    let places = u32::from(places) % (exponent + 1);
    let fraction = u64::from(fraction) % 10u64.pow(places);
    let fraction_text = if places == 0 {
        String::new()
    } else {
        format!(".{fraction:0width$}", width = places as usize)
    };
    let suffix = if lower {
        suffix.to_ascii_lowercase()
    } else {
        suffix
    };
    let sign = if negative { "-" } else { "" };
    let text = format!("{sign}{whole}{fraction_text} {suffix}");
    let magnitude = i128::from(whole) * 10i128.pow(exponent)
        + i128::from(fraction) * 10i128.pow(exponent - places);
    let expected = i64::try_from(magnitude)
        .ok()
        .map(|m| (if negative { -m } else { m }, true));
    assert_eq!(parse_figure(&text), expected, "{text:?}");
}

#[ephyra::test(gen = numeric_texts(), tests = 5_000)]
fn ipot_figures_never_panic(text: String) {
    let _ = parse_figure(&text);
}

#[ephyra::test(gen = mutated_ipot_pages(), tests = 1_000)]
fn ipot_pages_parse_or_fail_cleanly(page: Mutated) {
    let (index, edits) = &page;
    let html = apply(IPOT_PAGES[*index], edits);
    match parse_broker_summary(&html) {
        Ok(IpotPage::Invalid) => ephyra::classify(true, "invalid code"),
        Ok(IpotPage::Summary(raw)) => {
            ephyra::classify(true, "summary");
            for side in [&raw.buyers, &raw.sellers] {
                for (i, flow) in side.iter().enumerate() {
                    assert_eq!(flow.rank, i as u32 + 1, "ranks are whole and in order");
                    assert_eq!(flow.code.len(), 2, "{:?}", flow.code);
                    assert!(
                        flow.code
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                    );
                }
            }
            if raw.average_price.is_some() {
                assert!(raw.total_lots.is_some_and(|lots| lots > 0));
            }
            assert!(raw.from.is_some() && raw.to.is_some());
        }
        Err(e) => {
            ephyra::classify(true, "refused");
            assert!(!edits.is_empty(), "recorded page {index} refused: {e}");
            assert_eq!(e.code(), ErrorCode::ParseError, "{e}");
        }
    }
}

// ---------------------------------------------------------------------------
// IDX stock summaries
// ---------------------------------------------------------------------------

fn session() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 16).expect("a date")
}

#[ephyra::test(gen = idx_answers(), tests = 3_000)]
fn idx_summaries_keep_exactly_the_asked_session(rows: Vec<IdxRow>) {
    let json = idx_json(&rows);
    let asked: Vec<&IdxRow> = rows
        .iter()
        .filter(|r| ROW_DATES[r.0].starts_with("2026-10-16"))
        .collect();
    match parse_stock_summary(&json, session()) {
        Ok(days) => {
            assert_eq!(days.len(), asked.len(), "{json}");
            for (day, (_, code, [previous, close, volume, foreign_buy])) in days.iter().zip(asked) {
                assert_eq!(day.date, session());
                assert_eq!(day.code, STOCK_CODES[*code].trim().to_ascii_uppercase());
                let whole = |v: &Option<f64>| {
                    v.filter(|v| (0.0..i64::MAX as f64).contains(v))
                        .map(|v| v.round() as i64)
                };
                assert_eq!(
                    (day.previous, day.close, day.volume, day.foreign_buy),
                    (
                        whole(previous),
                        whole(close),
                        whole(volume),
                        whole(foreign_buy)
                    )
                );
                assert_eq!(day.high, None);
            }
        }
        Err(e) => {
            assert!(asked.is_empty() && !rows.is_empty(), "{json}: {e}");
            assert_eq!(e.code(), ErrorCode::ParseError);
        }
    }
}

#[ephyra::test(gen = mutated_idx_summaries(), tests = 2_000)]
fn idx_summary_pages_parse_or_fail_cleanly(page: Mutated) {
    let json = apply(IDX_SUMMARIES[page.0], &page.1);
    match parse_stock_summary(&json, session()) {
        Ok(days) => {
            for day in days {
                assert_eq!(day.date, session());
                assert_eq!(day.code, day.code.trim().to_ascii_uppercase());
            }
        }
        Err(e) => {
            assert!(
                !page.1.is_empty(),
                "recorded answer {} refused: {e}",
                page.0
            );
            assert_eq!(e.code(), ErrorCode::ParseError);
        }
    }
}

// ---------------------------------------------------------------------------
// KSEI stext XML
// ---------------------------------------------------------------------------

#[ephyra::test(gen = mutated_stext_pages(), tests = 2_000)]
fn ksei_stext_parses_or_fails_cleanly(page: Mutated) {
    let xml = apply(STEXT_PAGES[page.0], &page.1);
    let _ = classify_stext_xml(&xml);
    match parse_stext_xml(&xml) {
        Ok(rows) => {
            ephyra::classify(!rows.is_empty(), "rows");
            for row in rows {
                if let Ok(draft) = normalize_ksei_row(&row) {
                    assert!((0..=10_000).contains(&draft.percentage_bps), "{row:?}");
                    assert!(draft.total_shares >= 0 && draft.holdings_scrip >= 0);
                    assert_eq!(draft.ticker_code, draft.ticker_code.trim());
                }
            }
        }
        Err(e) => {
            assert!(!page.1.is_empty(), "recorded page {} refused: {e}", page.0);
            assert_eq!(e.code(), ErrorCode::PdfParseError);
        }
    }
}
