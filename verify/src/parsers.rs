//! Recorded upstream pages, mutated, and generated IDX JSON, for
//! `idx_core::api::{ipot, idx}::parse` and `idx_core::ownership::parser`.

use ephyra::{Gen, GenExt, gens};

macro_rules! fixtures {
    ($($name:literal),+ $(,)?) => {
        &[$(include_str!(concat!("../../crates/idx-core/tests/fixtures/", $name))),+]
    };
}

/// IPOT broker summary fragments as served (all investors, one side, one
/// board, a quiet day, an unknown code).
pub const IPOT_PAGES: &[&str] = fixtures![
    "ipot_brokersummary_bbca_20261016.html",
    "ipot_brokersummary_bbca_20261016_foreign_all.html",
    "ipot_brokersummary_bbca_20261016_foreign_regular.html",
    "ipot_brokersummary_bbca_20261016_domestic_all.html",
    "ipot_brokersummary_bbca_20261017.html",
    "ipot_brokersummary_tlkm_20261016.html",
    "ipot_brokersummary_zzzz_invalid.html",
];

/// IDX `GetStockSummary` answers: a trading day and a holiday.
pub const IDX_SUMMARIES: &[&str] = fixtures![
    "idx_stocksummary_20261016.json",
    "idx_stocksummary_20261017.json"
];

/// mutool stext XML of each KSEI layout idx-core classifies.
pub const STEXT_PAGES: &[&str] = fixtures![
    "ksei_above1_stext_excerpt.xml",
    "ksei_above1_spaced_stext_excerpt.xml",
    "ksei_above5_stext_excerpt.xml",
    "ksei_announcement_wrapper_stext_excerpt.xml",
    "ksei_investor_type_stext_excerpt.xml",
    "ksei_stext_sample.xml",
];

/// Text spliced into pages: markup that opens, closes or comments out
/// structure, abbreviated and overflowing figures, entities, separators.
pub const SNIPPETS: &[&str] = &[
    "",
    "<",
    ">",
    "\"",
    "'",
    "<td>",
    "</td>",
    "<tr>",
    "</tr>",
    "<th>",
    "</tbody>",
    "<tfoot>",
    "<table>",
    "<!--",
    "-->",
    "<span class=\"text-foreign\">",
    "</span>",
    "&nbsp;",
    "\u{a0}",
    "1.6 M",
    "-2.3 T",
    "841.2 B",
    "9223372036854775807",
    "99999999 T",
    "1.23456 K",
    ",",
    ".",
    "-",
    "0",
    "Invalid stock code!",
    "\u{e9}",
    "\u{1f600}",
    "null",
    "1e308",
    "{",
    "}",
    "[",
    "]",
    ":",
    "\"Date\":\"2026-10-16T00:00:00\"",
    "<page>",
    "</page>",
    "<line bbox=\"0 0 1 1\">",
    "</line>",
    "<char c=\"9\"/>",
    "c=\"",
    "&amp;",
    "&#0;",
    "]]>",
];

/// One edit: (position, kind, snippet index or length). Positions and
/// lengths are taken modulo the page, so every edit applies.
pub type Edit = (u16, u8, u8);

/// (index of a recorded page, edits applied in order). No edits means the
/// page as recorded.
pub type Mutated = (usize, Vec<Edit>);

fn edit() -> impl Gen<Value = Edit> {
    (
        gens::int(0u16..=u16::MAX),
        gens::int(0u8..=4),
        gens::int(0u8..=u8::MAX),
    )
}

fn mutated(pages: usize) -> impl Gen<Value = Mutated> {
    (gens::int(0..=pages - 1), gens::vec(edit()).len(0..=8))
}

#[ephyra::generator(metrics = mutation_metrics)]
pub fn mutated_ipot_pages() -> impl Gen<Value = Mutated> {
    mutated(IPOT_PAGES.len())
}

#[ephyra::generator(metrics = mutation_metrics)]
pub fn mutated_idx_summaries() -> impl Gen<Value = Mutated> {
    mutated(IDX_SUMMARIES.len())
}

#[ephyra::generator(metrics = mutation_metrics)]
pub fn mutated_stext_pages() -> impl Gen<Value = Mutated> {
    mutated(STEXT_PAGES.len())
}

/// `edits`: edits applied (0 is the recorded page).
fn mutation_metrics(m: &Mutated, _size: usize) -> Vec<(&'static str, f64)> {
    vec![("edits", m.1.len() as f64)]
}

/// Apply `edits` to `page`: delete a char, delete a run, insert a snippet,
/// duplicate a run, or replace a char with a snippet. Works on chars, so the
/// result is always valid UTF-8.
pub fn apply(page: &str, edits: &[Edit]) -> String {
    let mut chars: Vec<char> = page.chars().collect();
    for (at, kind, arg) in edits {
        let at = usize::from(*at) % (chars.len() + 1);
        let snippet: Vec<char> = SNIPPETS[usize::from(*arg) % SNIPPETS.len()]
            .chars()
            .collect();
        let run = (usize::from(*arg) % 64 + 1).min(chars.len() - at);
        match kind {
            0 if at < chars.len() => {
                chars.remove(at);
            }
            1 => {
                chars.drain(at..at + run);
            }
            2 | 0 => {
                chars.splice(at..at, snippet);
            }
            3 => {
                let copy: Vec<char> = chars[at..at + run].to_vec();
                chars.splice(at..at, copy);
            }
            _ => {
                let end = (at + 1).min(chars.len());
                chars.splice(at..end, snippet);
            }
        }
    }
    chars.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Generated IDX stock summaries
// ---------------------------------------------------------------------------

/// Codes as IDX might send them: padded, lowercase, non-ASCII.
pub const STOCK_CODES: &[&str] = &["BBCA", " bbri ", "TLKM", "goto", "\u{e9}X", ""];

/// How a row is dated: the asked session, another session, a session with no
/// time, an unparsable date, too short to hold a date.
pub const ROW_DATES: &[&str] = &[
    "2026-10-16T00:00:00",
    "2026-10-15T00:00:00",
    "2026-10-16",
    "16/10/2026",
    "2026",
];

/// One row: (date kind, code, [previous, close, volume, foreign buy]).
pub type IdxRow = (usize, usize, [Option<f64>; 4]);

#[ephyra::generator(metrics = idx_row_metrics)]
pub fn idx_answers() -> impl Gen<Value = Vec<IdxRow>> {
    let figure = || {
        gens::option(gens::frequency(vec![
            (4, gens::f64_range(-1_000.0..=10_000_000_000_000.0).boxed()),
            (
                1,
                gens::pick_from(vec![
                    0.5, 1.5, 2.5, -0.5, -2.5, 1e300, -1e300, 9.3e18, 4_999.5,
                ])
                .boxed(),
            ),
        ]))
    };
    let row = (
        gens::int(0..=ROW_DATES.len() - 1),
        gens::int(0..=STOCK_CODES.len() - 1),
        [figure(), figure(), figure(), figure()],
    );
    gens::vec(row).len(0..=12)
}

/// `rows`: rows answered; `asked`: rows dated the asked session (0 with
/// rows > 0 is the "other days only" error).
fn idx_row_metrics(rows: &Vec<IdxRow>, _size: usize) -> Vec<(&'static str, f64)> {
    let asked = rows.iter().filter(|r| r.0 == 0 || r.0 == 2).count();
    vec![("rows", rows.len() as f64), ("asked", asked as f64)]
}

/// The JSON IDX would answer with these rows.
pub fn idx_json(rows: &[IdxRow]) -> String {
    let data: Vec<serde_json::Value> = rows
        .iter()
        .map(|(date, code, [previous, close, volume, foreign_buy])| {
            serde_json::json!({
                "Date": ROW_DATES[*date],
                "StockCode": STOCK_CODES[*code],
                "Previous": previous,
                "Close": close,
                "Volume": volume,
                "ForeignBuy": foreign_buy,
                "High": null,
            })
        })
        .collect();
    serde_json::json!({ "draw": 0, "data": data }).to_string()
}
