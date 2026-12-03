use proptest::prelude::*;
use proptest::sample::Index;

#[derive(Debug, Clone)]
pub(crate) enum Edit {
    Delete(Index, usize),
    Insert(Index, String),
    Repeat(Index, usize),
}

pub(crate) fn edits(tokens: &'static [&'static str]) -> impl Strategy<Value = Vec<Edit>> {
    let inserted = prop_oneof![
        3 => prop::sample::select(tokens).prop_map(str::to_string),
        1 => "\\PC{0,8}",
    ];
    let edit = prop_oneof![
        (any::<Index>(), 1..40usize).prop_map(|(at, len)| Edit::Delete(at, len)),
        (any::<Index>(), inserted).prop_map(|(at, text)| Edit::Insert(at, text)),
        (any::<Index>(), 1..300usize).prop_map(|(at, len)| Edit::Repeat(at, len)),
    ];
    prop::collection::vec(edit, 1..6)
}

pub(crate) fn apply(original: &str, edits: &[Edit]) -> String {
    edits.iter().fold(original.to_string(), |mut text, edit| {
        match edit {
            Edit::Delete(at, len) => {
                let start = floor_boundary(&text, at.index(text.len() + 1));
                let end = ceil_boundary(&text, start + len);
                text.replace_range(start..end, "");
            }
            Edit::Insert(at, inserted) => {
                let position = floor_boundary(&text, at.index(text.len() + 1));
                text.insert_str(position, inserted);
            }
            Edit::Repeat(at, len) => {
                let start = floor_boundary(&text, at.index(text.len() + 1));
                let end = ceil_boundary(&text, start + len);
                let repeated = text[start..end].to_string();
                text.insert_str(end, &repeated);
            }
        }
        text
    })
}

pub(crate) fn corrupt(bytes: &[u8], writes: &[(Index, u8)], cut: Option<Index>) -> Vec<u8> {
    let mut corrupted = bytes.to_vec();
    for (at, byte) in writes.iter().filter(|_| !bytes.is_empty()) {
        let position = at.index(corrupted.len());
        corrupted[position] = *byte;
    }
    if let Some(cut) = cut {
        corrupted.truncate(cut.index(corrupted.len() + 1));
    }
    corrupted
}

fn floor_boundary(text: &str, mut position: usize) -> usize {
    position = position.min(text.len());
    while !text.is_char_boundary(position) {
        position -= 1;
    }
    position
}

fn ceil_boundary(text: &str, mut position: usize) -> usize {
    position = position.min(text.len());
    while !text.is_char_boundary(position) {
        position += 1;
    }
    position
}

#[derive(Debug, Clone)]
pub(crate) enum JsonEdit {
    Replace(Index, serde_json::Value),
    Remove(Index),
    Duplicate(Index),
}

pub(crate) fn json_edits() -> impl Strategy<Value = Vec<JsonEdit>> {
    use serde_json::json;
    let odd_value = prop::sample::select(vec![
        json!(null),
        json!(true),
        json!(0),
        json!(-1),
        json!(0.5),
        json!(-1e300),
        json!(1e300),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(""),
        json!("Infinity"),
        json!("-Infinity"),
        json!("NaN"),
        json!("-1"),
        json!("1e400"),
        json!("12,5"),
        json!("2026-13-45T25:61:00Z"),
        json!("0001-01-01T00:00:00Z"),
        json!("9999-12-31T23:59:59+14:00"),
        json!([]),
        json!({}),
        json!([null]),
        json!({ "data": null }),
    ]);
    let edit = prop_oneof![
        4 => (any::<Index>(), odd_value).prop_map(|(at, value)| JsonEdit::Replace(at, value)),
        2 => any::<Index>().prop_map(JsonEdit::Remove),
        1 => any::<Index>().prop_map(JsonEdit::Duplicate),
    ];
    prop::collection::vec(edit, 1..6)
}

pub(crate) fn apply_json(raw: &str, edits: &[JsonEdit]) -> String {
    let mut root: serde_json::Value = serde_json::from_str(raw).expect("fixture is JSON");
    for edit in edits {
        let nodes = count_children(&root);
        if nodes == 0 {
            continue;
        }
        let at = match edit {
            JsonEdit::Replace(at, _) | JsonEdit::Remove(at) | JsonEdit::Duplicate(at) => at,
        };
        let mut remaining = at.index(nodes);
        edit_child(&mut root, &mut remaining, edit);
    }
    root.to_string()
}

fn count_children(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::Array(items) => items.iter().map(|item| 1 + count_children(item)).sum(),
        serde_json::Value::Object(map) => map.values().map(|item| 1 + count_children(item)).sum(),
        _ => 0,
    }
}

fn edit_child(value: &mut serde_json::Value, remaining: &mut usize, edit: &JsonEdit) -> bool {
    match value {
        serde_json::Value::Array(items) => {
            for index in 0..items.len() {
                if *remaining == 0 {
                    match edit {
                        JsonEdit::Replace(_, replacement) => items[index] = replacement.clone(),
                        JsonEdit::Remove(_) => {
                            items.remove(index);
                        }
                        JsonEdit::Duplicate(_) => items.insert(index, items[index].clone()),
                    }
                    return true;
                }
                *remaining -= 1;
                if edit_child(&mut items[index], remaining, edit) {
                    return true;
                }
            }
            false
        }
        serde_json::Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if *remaining == 0 {
                    match edit {
                        JsonEdit::Replace(_, replacement) => {
                            map.insert(key, replacement.clone());
                        }
                        JsonEdit::Remove(_) => {
                            map.remove(&key);
                        }
                        JsonEdit::Duplicate(_) => {
                            let child = map[&key].clone();
                            map.insert(key, serde_json::Value::Array(vec![child.clone(), child]));
                        }
                    }
                    return true;
                }
                *remaining -= 1;
                if edit_child(
                    map.get_mut(&key).expect("key listed above"),
                    remaining,
                    edit,
                ) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}
