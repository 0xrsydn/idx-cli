//! Investor names and Indonesian-locale numbers, for
//! `idx_core::ownership::entities`.

use ephyra::{BoxGen, Gen, GenExt, gens};

/// Pieces KSEI and Bing spell investor names with: words, legal forms,
/// punctuation, web addresses, apostrophes, Unicode that changes length when
/// uppercased, and whitespace. Concatenated as they come, so pieces also
/// join into new tokens (`x.com` + `'S`).
pub const NAME_PIECES: &[&str] = &[
    " ",
    "BANK",
    "Central",
    "asia",
    "LO",
    "KHENG",
    "HONG",
    "DRS.",
    "O'NEIL",
    "D\u{2019}ARCY",
    "INTRACO",
    "PENTA",
    "PT",
    "PT.",
    "pt",
    "Tbk",
    "TBK.",
    "(PERSERO)",
    "(Persero)",
    "PERSERO",
    "LIMITED",
    "PTE",
    "LTD",
    "PTE. LTD.",
    ",",
    ".",
    " . ",
    "(",
    ")",
    "()",
    "  ",
    "\t",
    "'",
    "\u{2019}",
    "'S",
    "Tokopedia.com",
    "bukalapak.NET",
    "acme.org",
    ".com",
    "x.comx",
    "\u{df}",
    "\u{130}",
    "2",
];

/// A raw investor name, as the pieces it is concatenated from. Keeping the
/// pieces (not the joined string) lets shrinking drop whole pieces.
#[ephyra::generator(metrics = name_metrics)]
pub fn investor_names() -> impl Gen<Value = Vec<String>> {
    let piece = gens::frequency(vec![
        (
            6,
            gens::pick_from(NAME_PIECES.iter().map(|p| (*p).to_string()).collect()).boxed(),
        ),
        // Arbitrary Unicode, so the pieces are not the whole support.
        (1, gens::string_len(gens::char(), 0..=4).boxed()),
    ]);
    gens::vec(piece)
}

/// `pieces`: pieces in the name (raw count, grows with size).
/// `chars`: characters in the joined name.
/// `web pieces`: pieces holding a `.com`/`.net`/`.org` address; 0 means
/// the run never exercised web-address preservation.
fn name_metrics(pieces: &Vec<String>, _size: usize) -> Vec<(&'static str, f64)> {
    let chars: usize = pieces.iter().map(|p| p.chars().count()).sum();
    let web = pieces
        .iter()
        .filter(|p| {
            let upper = p.to_ascii_uppercase();
            [".COM", ".NET", ".ORG"]
                .iter()
                .any(|tld| upper.contains(tld))
        })
        .count();
    vec![
        ("pieces", pieces.len() as f64),
        ("chars", chars as f64),
        ("web pieces", web as f64),
    ]
}

/// Words of a company's own name: none is a legal form `normalize_name`
/// strips, a web top-level domain, or `PT`.
pub const CORE_WORDS: &[&str] = &[
    "BANK", "CENTRAL", "ASIA", "LO", "KHENG", "HONG", "INTRACO", "PENTA", "ONEIL", "DARCY",
    "SINAR", "MAS", "2", "A", "GOTO", "PEDIA",
];
/// Separators between words that never form a web address: whitespace,
/// commas and dots not directly followed by `COM`, `NET` or `ORG`.
pub const SEPARATORS: &[&str] = &[" ", "  ", ", ", ",", " . ", ". ", " ,", "\t", ".", " ,. "];
/// Legal forms `normalize_name` strips from the end of a name.
pub const LEGAL_SUFFIXES: &[&str] = &[
    "TBK",
    "Tbk.",
    "(PERSERO)",
    "(Persero)",
    "PERSERO",
    "LIMITED",
    "PTE",
    "PTE.",
    "LTD",
    "LTD.",
    "PT",
    "PT.",
    "pt",
];
/// Spellings of the `PT` prefix.
pub const PT_PREFIXES: &[&str] = &["PT", "PT.", "pt", "Pt."];

/// One word of a name: (index into [`CORE_WORDS`], separator before it,
/// apostrophe position; 0 for none, else inserted before that char).
pub type NameWord = (usize, usize, usize);
/// A name and how to spell it: its words, `PT` prefixes (word, separator),
/// legal suffixes (separator, word), lowercase, curly apostrophes.
pub type NameSpelling = (
    Vec<NameWord>,
    Vec<(usize, usize)>,
    Vec<(usize, usize)>,
    bool,
    bool,
);

/// One company name and one of its many spellings. Every index is in range.
#[ephyra::generator(metrics = spelling_metrics)]
pub fn name_spellings() -> impl Gen<Value = NameSpelling> {
    let word = (
        gens::int(0..=CORE_WORDS.len() - 1),
        gens::int(0..=SEPARATORS.len() - 1),
        gens::int(0usize..=8),
    );
    (
        gens::vec(word).len(1..=6),
        gens::vec((
            gens::int(0..=PT_PREFIXES.len() - 1),
            gens::int(0..=SEPARATORS.len() - 1),
        ))
        .len(0..=2),
        gens::vec((
            gens::int(0..=SEPARATORS.len() - 1),
            gens::int(0..=LEGAL_SUFFIXES.len() - 1),
        ))
        .len(0..=3),
        gens::bool(),
        gens::bool(),
    )
}

/// `words`, `prefixes`, `suffixes`: raw counts of each part.
/// `apostrophes`: words with an apostrophe inserted.
fn spelling_metrics(spelling: &NameSpelling, _size: usize) -> Vec<(&'static str, f64)> {
    let (words, prefixes, suffixes, _, _) = spelling;
    let apostrophes = words.iter().filter(|(_, _, at)| *at > 0).count();
    vec![
        ("words", words.len() as f64),
        ("prefixes", prefixes.len() as f64),
        ("suffixes", suffixes.len() as f64),
        ("apostrophes", apostrophes as f64),
    ]
}

/// The plain name: core words, uppercase, single spaces.
pub fn plain_name(spelling: &NameSpelling) -> String {
    spelling
        .0
        .iter()
        .map(|(word, _, _)| CORE_WORDS[*word])
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name as a registry might spell it.
pub fn spelled_name(spelling: &NameSpelling) -> String {
    let (words, prefixes, suffixes, lowercase, curly) = spelling;
    let apostrophe = if *curly { '\u{2019}' } else { '\'' };
    let mut out = String::new();
    for (prefix, separator) in prefixes {
        out.push_str(PT_PREFIXES[*prefix]);
        out.push_str(SEPARATORS[*separator]);
    }
    for (i, (word, separator, at)) in words.iter().enumerate() {
        if i > 0 {
            out.push_str(SEPARATORS[*separator]);
        }
        let word = CORE_WORDS[*word];
        if *at > 0 && *at <= word.len() {
            out.push_str(&word[..*at - 1]);
            out.push(apostrophe);
            out.push_str(&word[*at - 1..]);
        } else {
            out.push_str(word);
        }
    }
    for (separator, suffix) in suffixes {
        // A separator with no whitespace would glue `.` + `ORG`-like words;
        // legal forms are never web domains, so any separator is fine.
        out.push_str(SEPARATORS[*separator]);
        out.push_str(LEGAL_SUFFIXES[*suffix]);
    }
    if *lowercase { out.to_lowercase() } else { out }
}

/// A web address inside a name: (words before, host label, top-level
/// domain index, uppercase, words after).
pub type WebName = (Vec<usize>, String, usize, bool, Vec<usize>);

pub const TLDS: &[&str] = &["com", "net", "org", "Com", "NET"];

#[ephyra::generator(metrics = web_metrics)]
pub fn web_names() -> impl Gen<Value = WebName> {
    (
        gens::vec(gens::int(0..=CORE_WORDS.len() - 1)).len(0..=3),
        gens::string_len(gens::alphanumeric(), 1..=10),
        gens::int(0..=TLDS.len() - 1),
        gens::bool(),
        gens::vec(gens::int(0..=CORE_WORDS.len() - 1)).len(0..=3),
    )
}

/// `before`, `after`: words around the address; `host`: its label length.
fn web_metrics(name: &WebName, _size: usize) -> Vec<(&'static str, f64)> {
    vec![
        ("before", name.0.len() as f64),
        ("host", name.1.chars().count() as f64),
        ("after", name.4.len() as f64),
    ]
}

/// Characters a hand-typed Indonesian number or percentage is made of, plus
/// the ones that should be rejected.
pub const NUMBER_CHARS: &[char] = &[
    '0', '1', '5', '9', '.', ',', ' ', '-', '+', '\t', 'e', '\u{a0}', '\u{661}',
];

/// Strings near the Indonesian number and percentage formats, mixed with
/// arbitrary Unicode.
#[ephyra::generator(metrics = numeric_metrics)]
pub fn numeric_texts() -> impl Gen<Value = String> {
    let near: BoxGen<String> =
        gens::string_len(gens::pick_from(NUMBER_CHARS.to_vec()), 0..=24).boxed();
    gens::frequency(vec![
        (4, near),
        (1, gens::string_len(gens::char(), 0..=12).boxed()),
    ])
}

/// `chars`: length; `digits`: ASCII digits in it.
fn numeric_metrics(text: &String, _size: usize) -> Vec<(&'static str, f64)> {
    vec![
        ("chars", text.chars().count() as f64),
        (
            "digits",
            text.chars().filter(char::is_ascii_digit).count() as f64,
        ),
    ]
}

/// `n` with `.` between groups of three digits, as KSEI prints it.
pub fn indonesian_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(digit);
    }
    out
}
