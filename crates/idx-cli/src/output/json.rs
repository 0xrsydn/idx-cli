use std::sync::atomic::{AtomicU8, Ordering};

use serde::Serialize;

use idx_core::error::IdxError;

const PRETTY: u8 = 0;
const COMPACT: u8 = 1;
const LINES: u8 = 2;

static STYLE: AtomicU8 = AtomicU8::new(PRETTY);

/// Pretty JSON only for a human at a terminal; compact for pipes and
/// captured output; JSON Lines when requested.
pub fn configure(format: super::OutputFormat, stdout_is_terminal: bool) {
    let style = match format {
        super::OutputFormat::Jsonl => LINES,
        _ if stdout_is_terminal => PRETTY,
        _ => COMPACT,
    };
    STYLE.store(style, Ordering::Relaxed);
}

pub fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<(), IdxError> {
    let to_err = |e: serde_json::Error| IdxError::ParseError(e.to_string());
    match STYLE.load(Ordering::Relaxed) {
        PRETTY => println!("{}", serde_json::to_string_pretty(value).map_err(to_err)?),
        COMPACT => println!("{}", serde_json::to_string(value).map_err(to_err)?),
        _ => {
            for line in json_lines(value).map_err(to_err)? {
                println!("{line}");
            }
        }
    }
    Ok(())
}

fn json_lines<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<String>> {
    let compact = serde_json::to_string(value)?;
    Ok(
        match serde_json::from_str::<Vec<&serde_json::value::RawValue>>(&compact) {
            Ok(items) => items.iter().map(|item| item.get().to_string()).collect(),
            Err(_) => vec![compact],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::json_lines;

    #[derive(serde::Serialize)]
    struct Row {
        symbol: &'static str,
        close: i64,
    }

    #[test]
    fn json_lines_keep_the_key_order_of_json_output() {
        let rows = [
            Row {
                symbol: "BBCA",
                close: 9000,
            },
            Row {
                symbol: "BBRI",
                close: 4000,
            },
        ];
        assert_eq!(
            json_lines(&rows).unwrap(),
            [
                r#"{"symbol":"BBCA","close":9000}"#,
                r#"{"symbol":"BBRI","close":4000}"#
            ]
        );
    }

    #[test]
    fn json_lines_print_a_non_array_as_one_line() {
        let row = Row {
            symbol: "BBCA",
            close: 9000,
        };
        assert_eq!(
            json_lines(&row).unwrap(),
            [r#"{"symbol":"BBCA","close":9000}"#]
        );
    }

    mod properties {
        use proptest::prelude::*;
        use serde_json::Value;

        use super::super::json_lines;

        fn json_value() -> impl Strategy<Value = Value> {
            let leaf = prop_oneof![
                Just(Value::Null),
                any::<bool>().prop_map(Value::Bool),
                any::<i64>().prop_map(Value::from),
                any::<u64>().prop_map(Value::from),
                any::<f64>().prop_map(Value::from),
                any::<String>().prop_map(Value::String),
                "[\\n\\r\\t\"\\\\{}\\[\\],:\u{2028}]{0,6}".prop_map(Value::String),
            ];
            leaf.prop_recursive(3, 24, 4, |inner| {
                prop_oneof![
                    prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
                    prop::collection::btree_map("\\PC{0,6}", inner, 0..4)
                        .prop_map(|map| Value::Object(map.into_iter().collect())),
                ]
            })
        }

        proptest! {
            #[test]
            fn json_lines_print_one_parseable_line_per_row(rows in prop::collection::vec(json_value(), 0..8)) {
                let lines = json_lines(&rows).unwrap();
                prop_assert_eq!(lines.len(), rows.len());
                for (line, row) in lines.iter().zip(&rows) {
                    prop_assert!(!line.contains('\n') && !line.contains('\r'), "{:?} spans lines", line);
                    prop_assert_eq!(line, &serde_json::to_string(row).unwrap());
                    let parsed: Result<Value, _> = serde_json::from_str(line);
                    prop_assert!(parsed.is_ok(), "{:?} does not read back: {:?}", line, parsed);
                }
                let printed = lines.iter().map(|line| format!("{line}\n")).collect::<String>();
                prop_assert_eq!(printed.lines().count(), rows.len());
            }

            #[test]
            fn json_lines_print_a_lone_row_on_one_line(
                row in json_value().prop_filter("a lone row is not an array", |row| !row.is_array()),
            ) {
                let lines = json_lines(&row).unwrap();
                prop_assert_eq!(lines, vec![serde_json::to_string(&row).unwrap()]);
            }
        }
    }
}
