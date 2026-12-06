use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use toml::Table;

const DATA_ACCESS_CRATES: [&str; 15] = [
    "ureq",
    "reqwest",
    "hyper",
    "curl",
    "attohttpc",
    "rusqlite",
    "sqlx",
    "diesel",
    "scraper",
    "quick-xml",
    "calamine",
    "zip",
    "sha2",
    "directories",
    "base64",
];

const IMPURE_CALLS: [&str; 6] = [
    "ureq::",
    "std::fs",
    "fs::read",
    "Command::new",
    "Connection::open",
    "std::env::var",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn manifest(relative: &str) -> Table {
    let path = workspace_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .parse()
        .unwrap_or_else(|e| panic!("{} is not TOML: {e}", path.display()))
}

fn shipped_dependencies(manifest: &Table) -> Vec<String> {
    let mut names: Vec<String> = manifest
        .get("dependencies")
        .and_then(|deps| deps.as_table())
        .map(|deps| deps.keys().cloned().collect())
        .unwrap_or_default();
    if let Some(targets) = manifest.get("target").and_then(|t| t.as_table()) {
        for target in targets.values() {
            if let Some(deps) = target.get("dependencies").and_then(|d| d.as_table()) {
                names.extend(deps.keys().cloned());
            }
        }
    }
    names
}

#[test]
fn frontends_reach_data_only_through_idx_core() {
    let core = shipped_dependencies(&manifest("crates/idx-core/Cargo.toml"));
    for owned in ["ureq", "rusqlite", "scraper", "quick-xml", "zip"] {
        assert!(
            core.iter().any(|name| name == owned),
            "idx-core no longer lists {owned}; update DATA_ACCESS_CRATES so this check still bites"
        );
    }
    for frontend in ["crates/idx-cli/Cargo.toml", "crates/idx-mcp/Cargo.toml"] {
        let leaked: Vec<String> = shipped_dependencies(&manifest(frontend))
            .into_iter()
            .filter(|name| DATA_ACCESS_CRATES.contains(&name.as_str()))
            .collect();
        assert!(
            leaked.is_empty(),
            "{frontend} depends on {leaked:?}: data access belongs in idx-core; \
             add a provider or domain API there and call it from the frontend"
        );
    }
}

fn is_pure_parser(name: &str) -> bool {
    matches!(name, "parse.rs" | "map.rs" | "raw_types.rs") || name.ends_with("_parse.rs")
}

fn pure_parser_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("list {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            pure_parser_files(&path, found);
        } else if entry.file_name().to_str().is_some_and(is_pure_parser) {
            found.push(path);
        }
    }
}

fn skip_quoted(chars: &[char], start: usize) -> usize {
    let mut i = start + 1;
    while i < chars.len() && chars[i] != '"' {
        i += if chars[i] == '\\' { 2 } else { 1 };
    }
    i + 1
}

fn skip_raw_string(chars: &[char], start: usize) -> Option<usize> {
    let after_r = start + 1;
    let hashes = chars[after_r..].iter().take_while(|&&c| c == '#').count();
    if chars.get(after_r + hashes) != Some(&'"') {
        return None;
    }
    let mut i = after_r + hashes + 1;
    while i < chars.len() {
        if chars[i] == '"' && chars[i + 1..].iter().take(hashes).all(|&c| c == '#') {
            return Some(i + 1 + hashes);
        }
        i += 1;
    }
    Some(i)
}

fn end_of_item(chars: &[char], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        let starts_token = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == 'r'
            && starts_token
            && let Some(end) = skip_raw_string(chars, i)
        {
            i = end;
            continue;
        }
        match c {
            '"' => {
                i = skip_quoted(chars, i);
                continue;
            }
            '\'' if chars.get(i + 2) == Some(&'\'') => {
                i += 3;
                continue;
            }
            '\'' if chars.get(i + 1) == Some(&'\\') => {
                i += 2;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
            }
            ';' if depth == 0 => return i + 1,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

fn without_test_items(source: &str) -> String {
    const MARKER: &str = "#[cfg(test)]";
    let chars: Vec<char> = source.chars().collect();
    let marker: Vec<char> = MARKER.chars().collect();
    let mut kept = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i..].starts_with(&marker) {
            i = end_of_item(&chars, i + marker.len());
        } else {
            kept.push(chars[i]);
            i += 1;
        }
    }
    kept
}

#[test]
fn test_items_are_cut_and_production_code_after_them_is_kept() {
    let source = r##"fn parse() {}
#[cfg(test)]
use std::fs;
#[cfg(test)]
fn fixture() -> String {
    let brace = '}';
    let text = "}}} \" {";
    let raw = r#"{"a": "}"}"#;
    std::fs::read_to_string("x").unwrap()
}
fn after() { let _ = 1; }
#[cfg(test)]
mod tests {
    fn inner() { std::env::var("X"); }
}
"##;
    let kept = without_test_items(source);
    assert!(kept.contains("fn parse() {}"), "{kept}");
    assert!(kept.contains("fn after() { let _ = 1; }"), "{kept}");
    for gone in ["std::fs", "read_to_string", "std::env::var", "fn inner"] {
        assert!(!kept.contains(gone), "{gone} survived: {kept}");
    }
}

#[test]
fn parsers_and_mappers_stay_pure() {
    let mut files = Vec::new();
    pure_parser_files(&workspace_root().join("crates/idx-core/src"), &mut files);
    assert!(
        files.len() >= 5,
        "found only {files:?}: did the parse/map/raw_types layout change?"
    );
    let mut impure = Vec::new();
    for file in &files {
        let source =
            fs::read_to_string(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let production = without_test_items(&source);
        for call in IMPURE_CALLS {
            if production.contains(call) {
                impure.push(format!("{}: {call}", file.display()));
            }
        }
    }
    assert!(
        impure.is_empty(),
        "parse.rs, map.rs and raw_types.rs turn bytes already fetched into types; \
         do I/O in the provider's client and pass the result in:\n{}",
        impure.join("\n")
    );
}

fn json_version(relative: &str) -> String {
    let path = workspace_root().join(relative);
    let package: Value = serde_json::from_str(
        &fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display())),
    )
    .unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()));
    package["version"]
        .as_str()
        .unwrap_or_else(|| panic!("{} has no version", path.display()))
        .to_string()
}

#[test]
fn every_published_package_carries_the_workspace_version() {
    let workspace = manifest("Cargo.toml");
    let version = workspace["workspace"]["package"]["version"]
        .as_str()
        .expect("workspace.package.version");
    let core_pin = workspace["workspace"]["dependencies"]["idx-core"]["version"]
        .as_str()
        .expect("workspace.dependencies.idx-core.version");
    assert_eq!(
        core_pin,
        format!("={version}"),
        "the frontends must pin the idx-core released alongside them"
    );
    for package in ["package.json", "npm/idx-mcp/package.json"] {
        assert_eq!(
            json_version(package),
            version,
            "{package} must match Cargo.toml's workspace version; bump them together"
        );
    }
}
