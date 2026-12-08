//! Terminal-safe table cells; see [`idx_core::text`].

use comfy_table::Cell;

pub use idx_core::text::terminal_safe;

/// A table cell whose content is made [`terminal_safe`].
pub fn cell(value: impl ToString) -> Cell {
    Cell::new(terminal_safe(&value.to_string()))
}

/// A cell for text idx produced itself (labels, numbers) that may carry its
/// own color codes, which [`cell`] would strip. Never for provider text.
pub fn painted(styled: String) -> Cell {
    Cell::new(styled)
}

/// At most `max` characters of `text` (never splitting one), with `...`
/// appended when it was cut.
pub fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{painted, truncate_chars};

    #[test]
    fn painted_cells_keep_idx_color_codes() {
        let green = "\u{1b}[32mBullish\u{1b}[39m".to_string();
        assert!(
            painted(green.clone()).content().starts_with(&green),
            "comfy-table may append a reset, but the color codes must survive"
        );
    }

    #[test]
    fn truncation_never_splits_a_character() {
        let text = format!("{}é tail", "a".repeat(199));
        assert_eq!(
            truncate_chars(&text, 200),
            format!("{}é...", "a".repeat(199))
        );
        assert_eq!(truncate_chars("short", 200), "short");
        assert_eq!(truncate_chars("ééé", 2), "éé...");
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{terminal_safe, truncate_chars};

        fn awkward_text() -> impl Strategy<Value = String> {
            prop_oneof![
                any::<String>(),
                prop::collection::vec(
                    prop::sample::select(vec![
                        "a",
                        "é",
                        "e\u{301}",
                        "👍🏽",
                        "👨‍👩‍👧",
                        "🇮🇩",
                        "\u{1b}[2J",
                        "\u{1b}]0;t\u{7}",
                        "\u{9b}",
                        "\u{202e}",
                        "\u{2066}",
                        "\r",
                        "\n",
                        "\t",
                        "\0",
                        "\u{7f}",
                        "字",
                        "\u{fffd}",
                    ]),
                    0..40,
                )
                .prop_map(|pieces| pieces.concat()),
            ]
        }

        proptest! {
            #[test]
            fn truncation_keeps_a_whole_character_prefix_of_at_most_max(
                text in awkward_text(),
                max in 0usize..60,
            ) {
                let cut = truncate_chars(&text, max);
                let length = text.chars().count();
                if length <= max {
                    prop_assert_eq!(cut, text);
                } else {
                    let kept = cut.strip_suffix("...").unwrap();
                    prop_assert_eq!(kept.chars().count(), max);
                    prop_assert!(text.starts_with(kept), "{:?} is not a prefix of {:?}", kept, text);
                }
            }

            #[test]
            fn terminal_safe_text_carries_no_control_or_bidi_override(text in awkward_text()) {
                let safe = terminal_safe(&text);
                prop_assert_eq!(safe.chars().count(), text.chars().count(), "one character for one");
                prop_assert!(
                    safe.chars().all(|ch| ch == '\n' || !(ch.is_control()
                        || matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))),
                    "{:?}",
                    safe
                );
                prop_assert_eq!(terminal_safe(&safe), safe.clone(), "safe text stays as it is");
                if text.chars().all(|ch| ch == '\n' || !ch.is_control()) && !text.chars().any(|ch| matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')) {
                    prop_assert_eq!(safe, text, "text without controls is untouched");
                }
            }
        }
    }
}
