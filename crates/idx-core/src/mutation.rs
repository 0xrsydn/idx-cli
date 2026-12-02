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
