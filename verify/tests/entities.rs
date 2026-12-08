//! `idx_core::ownership::entities`: investor-name normalization and
//! Indonesian-locale numbers.

use idx_core::error::ErrorCode;
use idx_core::ownership::entities::{
    canonical_entity_name, normalize_name, parse_id_number, parse_id_percentage,
};
use idx_verify::names::{
    CORE_WORDS, LEGAL_SUFFIXES, NameSpelling, TLDS, WebName, indonesian_thousands, investor_names,
    name_spellings, numeric_texts, plain_name, spelled_name, web_names,
};

const STRIPPED_SUFFIXES: &[&str] = &["PT", "TBK", "PERSERO", "(PERSERO)", "LIMITED", "PTE", "LTD"];

#[ephyra::test(gen = investor_names(), tests = 5_000)]
fn normalize_name_is_idempotent(pieces: Vec<String>) {
    let raw = pieces.concat();
    let once = normalize_name(&raw);
    assert_eq!(
        normalize_name(&once),
        once,
        "normalizing {raw:?} twice changed it"
    );
    let canonical = canonical_entity_name(&raw);
    assert_eq!(
        canonical_entity_name(&canonical),
        canonical,
        "canonical name of {raw:?}"
    );
}

#[ephyra::test(gen = investor_names(), tests = 5_000)]
fn normalized_names_are_tidy(pieces: Vec<String>) {
    let raw = pieces.concat();
    let name = normalize_name(&raw);
    let tokens: Vec<&str> = name.split_whitespace().collect();
    assert_eq!(tokens.join(" "), name, "single spaces, trimmed");
    assert!(
        !name.contains([',', '\'', '\u{2019}']),
        "{name:?} kept punctuation"
    );
    assert_eq!(name.to_uppercase(), name, "{name:?} is not uppercase");
    assert_ne!(tokens.first(), Some(&"PT"), "{name:?} kept its PT prefix");
    if let Some(last) = tokens.last() {
        assert!(
            !STRIPPED_SUFFIXES.contains(last),
            "{name:?} kept a legal suffix"
        );
    }
    // A dot survives only inside a web address: `X.COM`, `X.NET`, `X.ORG`.
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c == '.' {
            let after: String = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_alphanumeric())
                .collect();
            assert!(
                i > 0
                    && chars[i - 1].is_alphanumeric()
                    && matches!(after.as_str(), "COM" | "NET" | "ORG"),
                "{name:?} (from {raw:?}) kept a dot outside a web address"
            );
        }
    }
}

#[ephyra::test(gen = name_spellings(), tests = 5_000)]
fn spellings_of_one_name_normalize_alike(spelling: NameSpelling) {
    let spelled = spelled_name(&spelling);
    assert_eq!(
        normalize_name(&spelled),
        plain_name(&spelling),
        "spelled {spelled:?}"
    );
}

#[ephyra::test(gen = web_names(), tests = 2_000)]
fn web_addresses_keep_their_dot(name: WebName) {
    let (before, host, tld, upper, after) = &name;
    let address = format!("{host}.{}", TLDS[*tld]);
    let address = if *upper {
        address.to_uppercase()
    } else {
        address
    };
    let words = |ids: &Vec<usize>| ids.iter().map(|i| CORE_WORDS[*i]).collect::<Vec<_>>();
    let raw = [words(before), vec![address.as_str()], words(after)]
        .concat()
        .join(" ");
    let normalized = normalize_name(&raw);
    let expected = address.to_uppercase();
    assert!(
        normalized.split(' ').any(|token| token == expected),
        "{raw:?} normalized to {normalized:?}, losing {expected:?}"
    );
    assert!(LEGAL_SUFFIXES.iter().all(|s| s.to_uppercase() != expected));
}

#[ephyra::test(tests = 5_000)]
fn indonesian_numbers_round_trip(n: u64, padded: bool) {
    let n = n >> 1; // every i64 >= 0
    let text = indonesian_thousands(n);
    let text = if padded { format!("  {text} ") } else { text };
    assert_eq!(
        parse_id_number(&text).ok(),
        i64::try_from(n).ok(),
        "{text:?}"
    );
}

#[ephyra::test(gen = numeric_texts(), tests = 5_000)]
fn indonesian_numbers_are_digits_or_errors(text: String) {
    let digits: String = text
        .trim()
        .chars()
        .filter(|c| *c != '.' && *c != ' ')
        .collect();
    match parse_id_number(&text) {
        Ok(n) => {
            assert!(n >= 0, "{text:?} parsed negative");
            assert!(
                digits.chars().all(|c| c.is_ascii_digit()),
                "{text:?} accepted a non-digit"
            );
            assert_eq!(digits.parse::<i64>().ok(), Some(n), "{text:?}");
        }
        Err(e) => assert_eq!(e.code(), ErrorCode::ParseError, "{text:?}: {e}"),
    }
}

#[ephyra::test(tests = 5_000)]
fn indonesian_percentages_round_trip(bps: u16, short: bool) {
    let bps = i64::from(bps % 10_001);
    let (whole, frac) = (bps / 100, bps % 100);
    let text = match (short, frac) {
        (true, 0) => format!("{whole}"),
        (true, f) if f % 10 == 0 => format!("{whole},{}", f / 10),
        _ => format!("{whole},{frac:02}"),
    };
    assert_eq!(parse_id_percentage(&text).ok(), Some(bps), "{text:?}");
    let over = format!("{},{frac:02}", whole + 101);
    assert!(parse_id_percentage(&over).is_err(), "{over:?} is over 100%");
}

#[ephyra::test(gen = numeric_texts(), tests = 5_000)]
fn indonesian_percentages_stay_within_100(text: String) {
    if let Ok(bps) = parse_id_percentage(&text) {
        assert!((0..=10_000).contains(&bps), "{text:?} parsed to {bps} bps");
    }
}
