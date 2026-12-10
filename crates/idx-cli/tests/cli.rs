use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use assert_cmd::Command;
use predicates::prelude::*;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

fn bin() -> Command {
    let exe = resolve_idx_binary_path();
    Command::new(exe)
}

fn resolve_idx_binary_path() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_idx").map(PathBuf::from)
        && candidate_is_idx_binary(&path)
    {
        return path;
    }

    let target_debug = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join("debug")
        .join(format!("idx{}", std::env::consts::EXE_SUFFIX));
    if candidate_is_idx_binary(&target_debug) {
        return target_debug;
    }

    let current = std::env::current_exe().expect("current test executable path");
    let deps_dir = current.parent().expect("deps directory");
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let mut candidates: Vec<PathBuf> = fs::read_dir(deps_dir)
        .expect("read deps dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| is_executable(path))
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                return false;
            };
            name.starts_with("idx-")
                && !name.ends_with(".d")
                && (exe_suffix.is_empty() || name.ends_with(exe_suffix))
        })
        .collect();

    candidates.sort_by_key(|path| {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .expect("modified time")
    });
    candidates.reverse();

    for candidate in candidates {
        if candidate_is_idx_binary(&candidate) {
            return candidate;
        }
    }

    panic!("unable to resolve idx app binary in {}", deps_dir.display());
}

fn candidate_is_idx_binary(path: &Path) -> bool {
    if !path.is_file() || !is_executable(path) {
        return false;
    }

    let Ok(output) = std::process::Command::new(path)
        .args(["-o", "table", "version"])
        .output()
    else {
        return false;
    };

    output.status.success()
        && String::from_utf8_lossy(&output.stdout).trim() == env!("CARGO_PKG_VERSION")
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("exe"))
        .unwrap_or(true)
}

fn test_env_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("idx-cli-it-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn bin_with_root(root: &Path) -> Command {
    let config_home = root.join("config");
    let cache_home = root.join("cache");
    fs::create_dir_all(&config_home).expect("create config dir");
    fs::create_dir_all(&cache_home).expect("create cache dir");

    let mut cmd = bin();
    let mock_provider_fixture_root = core_dir();
    cmd.current_dir(mock_provider_fixture_root);
    let table_over_the_piped_json_default = "table";
    cmd.env("IDX_OUTPUT", table_over_the_piped_json_default);
    cmd.env("XDG_CONFIG_HOME", &config_home);
    cmd.env("XDG_CACHE_HOME", &cache_home);
    cmd
}

fn test_bin(name: &str) -> Command {
    let root = test_env_dir(name);
    bin_with_root(&root)
}

/// idx-core crate root, which owns the shared test fixtures.
fn core_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../idx-core")
}

fn fixture_path(name: &str) -> PathBuf {
    core_dir().join("tests").join("fixtures").join(name)
}

fn run_success_stdout(cmd: &mut Command) -> String {
    let output = cmd.output().expect("run command");
    assert!(
        output.status.success(),
        "command failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8(output.stdout).expect("utf8 stdout")
}

fn run_success_json(cmd: &mut Command) -> Value {
    serde_json::from_str(&run_success_stdout(cmd)).expect("stdout contains only JSON")
}

fn run_error_json(cmd: &mut Command, code: &str) {
    run_error_json_for(cmd, code, "");
}

fn run_error_json_for(cmd: &mut Command, code: &str, case: &str) -> Value {
    let output = cmd.output().expect("run failing command");
    assert!(
        !output.status.success(),
        "{case}: unexpected success: {output:?}"
    );
    assert!(
        output.stdout.is_empty(),
        "{case}: error polluted stdout: {output:?}"
    );
    let mut lines = json_lines(&output.stderr);
    let error = lines.pop().expect("stderr contains JSON error");
    for diagnostic in &lines {
        assert!(
            ["info", "warning"].contains(&diagnostic["level"].as_str().unwrap_or_default()),
            "{case}: only diagnostics come before the error: {diagnostic}"
        );
    }
    assert_eq!(error["error"], true, "{case}");
    assert_eq!(error["code"], code, "{case}");
    error
}

fn json_lines(stderr: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(stderr)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("every stderr line is JSON"))
        .collect()
}

fn spawn_single_response_server(content_type: &str, body: impl Into<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
    let addr = listener.local_addr().expect("local addr");
    let content_type = content_type.to_string();
    let body = body.into();

    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept test connection");
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);

        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream
            .write_all(headers.as_bytes())
            .expect("write response headers");
        stream.write_all(&body).expect("write response body");
    });

    format!("http://{addr}")
}

fn fake_pdf_bytes() -> Vec<u8> {
    b"%PDF-1.7\n% idx-cli test fixture\n".to_vec()
}

fn install_fake_mutool(root: &Path, xml: &str) -> PathBuf {
    let bin_dir = root.join("fake-bin");
    fs::create_dir_all(&bin_dir).expect("create fake bin dir");
    let mutool_path = bin_dir.join("mutool");
    let script = format!(
        "#!/bin/sh\n\
if [ \"$1\" = \"--help\" ]; then\n\
  exit 0\n\
fi\n\
if [ \"$1\" = \"convert\" ]; then\n\
  cat <<'__IDX_XML__'\n\
{xml}\n\
__IDX_XML__\n\
  exit 0\n\
fi\n\
echo \"unexpected mutool args: $@\" >&2\n\
exit 1\n"
    );
    fs::write(&mutool_path, script).expect("write fake mutool");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&mutool_path)
            .expect("fake mutool metadata")
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mutool_path, perms).expect("set fake mutool perms");
    }
    bin_dir
}

fn install_fake_mutool_routes(root: &Path, routes: &[(&str, &str)]) -> PathBuf {
    let bin_dir = root.join("fake-bin-routes");
    fs::create_dir_all(&bin_dir).expect("create fake route bin dir");
    let mutool_path = bin_dir.join("mutool");

    let mut script = String::from(
        "#!/bin/sh\n\
if [ \"$1\" = \"--help\" ]; then\n\
  exit 0\n\
fi\n\
if [ \"$1\" != \"convert\" ]; then\n\
  echo \"unexpected mutool args: $@\" >&2\n\
  exit 1\n\
fi\n\
last=\"\"\n\
for arg in \"$@\"; do\n\
  last=\"$arg\"\n\
done\n\
case \"$last\" in\n",
    );

    for (index, (suffix, xml)) in routes.iter().enumerate() {
        script.push_str(&format!(
            "  *{suffix})\n\
    cat <<'__IDX_XML_{index}__'\n\
{xml}\n\
__IDX_XML_{index}__\n\
    exit 0\n\
    ;;\n"
        ));
    }

    script.push_str(
        "  *)\n\
    echo \"unexpected mutool target: $last\" >&2\n\
    exit 1\n\
    ;;\n\
esac\n",
    );

    fs::write(&mutool_path, script).expect("write fake routed mutool");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&mutool_path)
            .expect("fake routed mutool metadata")
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mutool_path, perms).expect("set fake routed mutool perms");
    }

    bin_dir
}

fn prepend_path(dir: &Path) -> String {
    match std::env::var("PATH") {
        Ok(current) if !current.is_empty() => format!("{}:{current}", dir.display()),
        _ => dir.display().to_string(),
    }
}

fn pdf_url(base: &str, name: &str) -> String {
    format!("{base}/{name}.pdf")
}

fn write_zip_with_text(zip_path: &Path, entry_name: &str, text: &str) {
    let file = fs::File::create(zip_path).expect("create zip fixture");
    let mut writer = zip::ZipWriter::new(file);
    writer
        .start_file(entry_name, SimpleFileOptions::default())
        .expect("start zip file");
    writer
        .write_all(text.as_bytes())
        .expect("write zip fixture text");
    writer.finish().expect("finish zip fixture");
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn snapshot_metadata(db_path: &Path) -> (usize, String, String, usize, usize) {
    let conn = Connection::open(db_path).expect("open snapshot sqlite");
    let release_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM ownership_releases", [], |row| {
            row.get(0)
        })
        .expect("snapshot release count");
    let (latest_as_of_date, latest_release_sha256, latest_row_count): (String, String, i64) = conn
        .query_row(
            "SELECT as_of_date, sha256, row_count
             FROM ownership_releases
             ORDER BY as_of_date DESC, imported_at DESC
             LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("snapshot latest release metadata");
    let ticker_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickers", [], |row| row.get(0))
        .expect("snapshot ticker count");

    (
        usize::try_from(release_count).expect("release_count fits usize"),
        latest_as_of_date,
        latest_release_sha256,
        usize::try_from(latest_row_count).expect("row_count fits usize"),
        usize::try_from(ticker_count).expect("ticker_count fits usize"),
    )
}

fn write_snapshot_manifest(path: &Path, db_path: &Path, checksum_override: Option<&str>) {
    let bytes = fs::read(db_path).expect("read snapshot sqlite");
    let (release_count, latest_as_of_date, latest_release_sha256, latest_row_count, ticker_count) =
        snapshot_metadata(db_path);
    let manifest = serde_json::json!({
        "schema_version": 1,
        "generated_at": "2026-03-31T12:00:00Z",
        "snapshot": {
            "kind": "sqlite",
            "compression": "none",
            "version": latest_as_of_date,
            "download_url": db_path.to_str().expect("snapshot db path"),
            "sqlite_sha256": checksum_override.unwrap_or(&sha256_hex(&bytes)),
            "size_bytes": bytes.len(),
            "release_count": release_count,
            "latest_as_of_date": latest_as_of_date,
            "latest_release_sha256": latest_release_sha256,
            "latest_row_count": latest_row_count,
            "ticker_count": ticker_count
        }
    });

    fs::write(
        path,
        serde_json::to_string_pretty(&manifest).expect("serialize snapshot manifest"),
    )
    .expect("write snapshot manifest");
}

fn prepare_snapshot_fixture(root: &Path) -> (PathBuf, PathBuf) {
    let source_db = root.join("published-ownership.db");
    let manifest_path = root.join("ownership-snapshot-manifest.json");
    let first_pdf = root.join("release-2026-01-31.pdf");
    let second_pdf = root.join("release-2026-02-27.pdf");
    fs::write(&first_pdf, b"%PDF-1.7\n% snapshot fixture jan\n").expect("write jan pdf");
    fs::write(&second_pdf, b"%PDF-1.7\n% snapshot fixture feb\n").expect("write feb pdf");

    let fake_mutool_dir = install_fake_mutool_routes(
        root,
        &[
            (
                "release-2026-01-31.pdf",
                include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt_prev.xml"),
            ),
            (
                "release-2026-02-27.pdf",
                include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt.xml"),
            ),
        ],
    );

    bin_with_root(root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            source_db.to_str().expect("UTF-8 temp path"),
        ])
        .assert()
        .success();

    for file in [&first_pdf, &second_pdf] {
        bin_with_root(root)
            .env("PATH", prepend_path(&fake_mutool_dir))
            .args([
                "ownership",
                "import",
                "--file",
                file.to_str().expect("UTF-8 temp path"),
            ])
            .assert()
            .success();
    }

    write_snapshot_manifest(&manifest_path, &source_db, None);
    (source_db, manifest_path)
}

#[test]
fn version_prints_cargo_version() {
    test_bin("version")
        .arg("version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn version_flags_print_cargo_version() {
    for flag in ["--version", "-V"] {
        test_bin("version-flag")
            .arg(flag)
            .assert()
            .success()
            .stdout(format!("idx {}\n", env!("CARGO_PKG_VERSION")));
    }
}

#[test]
fn quote_table_with_mock_contains_expected_columns() {
    test_bin("quote-table")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_CACHE_QUOTE_TTL", "0")
        .args(["stocks", "quote", "BBCA"])
        .assert()
        .success()
        .stdout(predicate::str::contains("SYMBOL"))
        .stdout(predicate::str::contains("PRICE"))
        .stdout(predicate::str::contains("CHG%"));
}

#[test]
fn quote_with_mock_provider_json() {
    let quotes = run_success_json(
        test_bin("quote-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "quote", "BBCA"]),
    );
    assert_eq!(quotes.as_array().unwrap().len(), 1);
    let quote = &quotes[0];
    assert_eq!(quote["symbol"], "BBCA.JK");
    assert_eq!(quote["price"].as_i64(), Some(9875));
    assert_eq!(quote["change"].as_i64(), Some(117));
    assert_eq!(quote["volume"].as_u64(), Some(12_300_000));
    assert_eq!(quote["prev_close"].as_i64(), Some(9758));
    assert_eq!(quote["week52_high"].as_i64(), Some(10250));
}

#[test]
fn test_quote_lists_unknown_symbols_on_stderr_and_fails_only_when_all_fail() {
    let output = test_bin("quote-partial")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["-o", "json", "--provider", "stockbit"])
        .args(["stocks", "quote", "BBCA,ZZZZ,MABA"])
        .output()
        .expect("run partial quote");
    assert!(output.status.success(), "{output:?}");
    let quotes: Value = serde_json::from_slice(&output.stdout).expect("JSON on stdout");
    let symbols: Vec<_> = quotes
        .as_array()
        .unwrap()
        .iter()
        .map(|quote| quote["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(
        symbols,
        ["BBCA.JK", "MABA.JK"],
        "good symbols keep input order"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ZZZZ.JK"), "{stderr}");

    run_error_json(
        test_bin("quote-all-failed")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--provider", "stockbit"])
            .args(["stocks", "quote", "ZZZZ,NOPE"]),
        "SYMBOLNOTFOUND",
    );
}

#[test]
fn history_with_mock_provider_table_contains_columns() {
    test_bin("history-table")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["stocks", "history", "BBCA", "--period", "1mo"])
        .assert()
        .success()
        .stdout(predicate::str::contains("DATE"))
        .stdout(predicate::str::contains("OPEN"))
        .stdout(predicate::str::contains("VOLUME"));
}

#[test]
fn technical_json_matches_history_and_auto_provider_fallback() {
    let yahoo = run_success_json(
        test_bin("technical-yahoo-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "technical", "BBCA"]),
    );
    let msn_auto = run_success_json(
        test_bin("technical-msn-auto-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "technical", "BBCA"]),
    );
    assert_eq!(yahoo, msn_auto);
    let history = run_success_json(
        test_bin("history-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "history", "BBCA", "--period", "3mo"]),
    );
    let rows = history.as_array().unwrap();
    let latest = rows.last().unwrap();
    assert_eq!(yahoo["symbol"], "BBCA.JK");
    assert_eq!(yahoo["current_price"], latest["close"]);
    assert_eq!(yahoo["as_of"], latest["date"]);
    assert_eq!(
        history,
        serde_json::json!([
            {"date": "2024-03-01", "open": 9800, "high": 9900, "low": 9750, "close": 9875, "volume": 12300000},
            {"date": "2024-03-02", "open": 9850, "high": 9920, "low": 9800, "close": 9880, "volume": 11000000},
            {"date": "2024-03-03", "open": 9860, "high": 9950, "low": 9820, "close": 9925, "volume": 14000000}
        ])
    );
    assert_eq!(yahoo.get("sma20"), Some(&Value::Null));
    assert_eq!(yahoo.get("sma200"), Some(&Value::Null));
    let msn_history = run_success_json(
        test_bin("history-msn-auto-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "history", "BBCA", "--period", "3mo"]),
    );
    assert_eq!(history, msn_history);
}

#[test]
fn technical_reports_the_last_traded_session_of_a_suspended_stock() {
    let history_fixture = fixture_path("chart_truk_suspended_3mo.json");
    let report = run_success_json(
        test_bin("technical-suspended-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .env("IDX_MOCK_YAHOO_HISTORY_FIXTURE", &history_fixture)
            .args(["-o", "json", "stocks", "technical", "TRUK"]),
    );
    assert_eq!(report["as_of"], "2026-10-21");
    assert_eq!(report["behind_session"], true);
    assert_eq!(report["current_price"], 6025);
    assert_eq!(report["volume"]["current"], 621_800);

    let history = run_success_json(
        test_bin("history-suspended-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .env("IDX_MOCK_YAHOO_HISTORY_FIXTURE", &history_fixture)
            .args(["-o", "json", "stocks", "history", "TRUK", "--period", "3mo"]),
    );
    assert_eq!(
        history.as_array().and_then(|rows| rows.last()),
        Some(&serde_json::json!({
            "date": "2026-12-03", "open": 6025, "high": 6025, "low": 6025, "close": 6025, "volume": 0
        })),
        "history keeps Yahoo's bars as served; only the technical report skips the no-trade filler"
    );
}

#[test]
fn explicit_msn_history_provider_uses_msn_chart_fixture() {
    test_bin("msn-history-explicit")
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args([
            "stocks",
            "history",
            "BBCA",
            "--period",
            "3mo",
            "--history-provider",
            "msn",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("History for BBCA.JK"))
        .stdout(predicate::str::contains("8,000"));
}

#[test]
fn msn_profile_json_preserves_company_fields() {
    let profile = run_success_json(
        test_bin("msn-profile-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "profile", "BBCA"]),
    );
    assert_eq!(profile["symbol"], "BBCA");
    assert_eq!(profile["long_name"], "PT Bank Central Asia Tbk");
    assert_eq!(profile["industry"], "Banking Services");
    assert_eq!(profile["country"], "Indonesia");
    assert_eq!(profile["website"], "https://www.bca.co.id/");
}

#[test]
fn msn_financials_with_statement_filter_table_only_shows_requested_section() {
    test_bin("msn-financials-statement-table")
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["stocks", "financials", "BBCA", "--statement", "cashflow"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Cash Flow"))
        .stdout(predicate::str::contains("Cash From Operating Activities"))
        .stdout(predicate::str::contains("Income Statement").not())
        .stdout(predicate::str::contains("Balance Sheet").not());
}

#[test]
fn msn_financials_offline_ignores_statements_cached_before_scale_normalization() {
    let root = test_env_dir("msn-financials-pre-normalization-cache");
    let pre_normalization_bucket = root.join("cache").join("idx").join("msn-financials");
    fs::create_dir_all(&pre_normalization_bucket).expect("create old financials bucket");
    fs::write(
        pre_normalization_bucket.join("BBCA.JK.json"),
        serde_json::json!({
            "fetched_at": "2026-12-01T00:00:00Z",
            "ttl_secs": 3600,
            "schema_version": 1,
            "idx_version": env!("CARGO_PKG_VERSION"),
            "data": {
                "instrument": {"id": "bn91jc", "symbol": "BBCA.JK", "name": "Bank Central Asia Tbk PT"},
                "balance_sheet": {
                    "values": {"fullTimeEmployees": 27_682_000_000.0},
                    "currency": "IDR",
                    "report_date": "2026-03-31T00:00:00Z",
                    "end_date": "2026-03-31T00:00:00Z"
                },
                "cash_flow": null,
                "income_statement": null
            }
        })
        .to_string(),
    )
    .expect("write old financials entry");

    run_error_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--offline", "stocks", "financials", "BBCA"]),
        "CACHEMISS",
    );
}

#[test]
fn a_quote_cached_before_idx_versions_were_recorded_misses_quietly_unless_verbose() {
    let root = test_env_dir("quote-cached-without-idx-version");
    let bucket = root.join("cache").join("idx").join("yahoo-quote");
    fs::create_dir_all(&bucket).expect("create quote bucket");
    let entry = bucket.join("BBCA.JK.json");
    let cached_by_an_older_idx = serde_json::json!({
        "fetched_at": chrono::Utc::now().to_rfc3339(),
        "ttl_secs": 3600,
        "schema_version": 1,
        "data": {"symbol": "BBCA.JK", "price": 1}
    })
    .to_string();
    fs::write(&entry, &cached_by_an_older_idx).expect("write pre-0.6.0 entry");
    let quote = |args: &[&str]| {
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(args)
            .output()
            .expect("run quote")
    };

    run_error_json_for(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--offline", "stocks", "quote", "BBCA"]),
        "CACHEMISS",
        "offline, the old entry is a miss and stderr holds only the error",
    );
    let verbose = quote(&["-v", "--offline", "stocks", "quote", "BBCA"]);
    let said = String::from_utf8_lossy(&verbose.stderr);
    assert!(
        said.contains("was cached by an older version of idx (schema 1), treating as miss"),
        "{said}"
    );
    assert!(!said.contains("idx \"\""), "{said}");
    assert_eq!(
        fs::read_to_string(&entry).expect("read entry"),
        cached_by_an_older_idx,
        "--offline never rewrites the cache"
    );

    let online = quote(&["stocks", "quote", "BBCA"]);
    assert!(online.status.success(), "{online:?}");
    let said = String::from_utf8_lossy(&online.stderr);
    assert!(!said.contains("cached by"), "{said}");
    let rewritten: Value =
        serde_json::from_str(&fs::read_to_string(&entry).expect("read entry")).expect("json");
    assert_eq!(
        rewritten["idx_version"],
        env!("CARGO_PKG_VERSION"),
        "the next fetch overwrites the old entry"
    );
}

#[test]
fn msn_financials_with_statement_filter_json_keeps_context_and_nulls_filtered_sections() {
    let full = run_success_json(
        test_bin("msn-financials-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "financials", "BBCA"]),
    );
    assert_eq!(full["instrument"]["symbol"], "BBCA.JK");
    assert_eq!(full["income_statement"]["currency"], "IDR");
    assert_eq!(
        full["income_statement"]["report_date"],
        "2026-03-31T00:00:00Z"
    );
    assert_eq!(
        full["income_statement"]["values"]["incomeAvailableToComExclExtraOrd"].as_f64(),
        Some(14_684_123_000_000.0)
    );
    assert_eq!(
        full["income_statement"]["values"]["netInterestIncome"].as_f64(),
        Some(21_108_433_000_000.0),
        "MSN's million-scaled fields reach JSON as absolute IDR"
    );
    assert!(
        full["income_statement"]["values"]
            .get("minorityInterest")
            .is_none(),
        "the income statement's minorityInterest repeats EPS and is withheld"
    );
    assert_eq!(
        full["balance_sheet"]["values"]["fullTimeEmployees"].as_f64(),
        Some(27_682.0),
        "headcount reaches JSON as a plain count"
    );
    assert_eq!(
        full["cash_flow"]["values"]["cashFromOperatingActivities"].as_f64(),
        Some(47_920_728_000_000.0)
    );
    for (filter, omitted) in [
        ("income,balance", vec!["cash_flow"]),
        ("cashflow", vec!["income_statement", "balance_sheet"]),
    ] {
        let filtered = run_success_json(
            test_bin(&format!("financial-filter-{filter}"))
                .env("IDX_PROVIDER", "msn")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args([
                    "-o",
                    "json",
                    "stocks",
                    "financials",
                    "BBCA",
                    "--statement",
                    filter,
                ]),
        );
        let mut expected = full.clone();
        for section in omitted {
            expected[section] = Value::Null;
        }
        assert_eq!(filtered, expected);
    }
}

#[test]
fn msn_earnings_with_filters_table_limits_scope_and_period() {
    test_bin("msn-earnings-filter-table")
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["stocks", "earnings", "BBCA", "--history", "--quarterly"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Earnings History"))
        .stdout(predicate::str::contains("Q4 2025"))
        .stdout(predicate::str::contains("FY2025").not())
        .stdout(predicate::str::contains("Earnings Forecast").not())
        .stdout(predicate::str::contains("Q1 2026").not());
}

#[test]
fn msn_earnings_without_coverage_is_an_empty_report() {
    let report = run_success_json(
        test_bin("msn-earnings-no-coverage-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "earnings", "FUTR"]),
    );
    assert_eq!(
        report,
        serde_json::json!({
            "symbol": "FUTR.JK",
            "eps_year_ago_quarter": null,
            "revenue_year_ago_quarter": null,
            "forecast": [],
            "history": [],
        }),
        "MSN's [] for an uncovered stock is an empty report, not a PARSEERROR"
    );

    let table = run_success_stdout(
        test_bin("msn-earnings-no-coverage-table")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["stocks", "earnings", "FUTR"]),
    );
    assert_eq!(table.trim(), "No earnings data available for this stock.");
}

#[test]
fn msn_earnings_json_filters_preserve_values() {
    let full = run_success_json(
        test_bin("msn-earnings-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "earnings", "BBCA"]),
    );
    assert_eq!(full["symbol"], "BBCA.JK");
    assert_eq!(full["eps_year_ago_quarter"].as_f64(), Some(1200.0));
    assert_eq!(full["forecast"].as_array().unwrap().len(), 2);
    assert_eq!(full["history"].as_array().unwrap().len(), 2);
    for (scope, period, key, period_type, field, value) in [
        (
            "--forecast",
            "--annual",
            "forecast",
            "2026",
            "eps_forecast",
            1300.0,
        ),
        (
            "--history",
            "--quarterly",
            "history",
            "Q42025",
            "eps_actual",
            320.0,
        ),
    ] {
        let filtered = run_success_json(
            test_bin(&format!("earnings-{scope}-{period}"))
                .env("IDX_PROVIDER", "msn")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "stocks", "earnings", "BBCA", scope, period]),
        );
        let mut expected = full.clone();
        expected["forecast"] = serde_json::json!([]);
        expected["history"] = serde_json::json!([]);
        let row = full[key]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["period_type"] == period_type)
            .unwrap();
        assert_eq!(row[field].as_f64(), Some(value));
        expected[key] = serde_json::json!([row]);
        assert_eq!(filtered, expected);
    }
}

#[test]
fn msn_sentiment_json_preserves_counts() {
    let data = run_success_json(
        test_bin("msn-sentiment-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "sentiment", "BBCA"]),
    );
    assert_eq!(data["symbol"], "BBCA.JK");
    let day = data["statistics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["time_range"] == "1D")
        .unwrap();
    assert_eq!(day["bullish"].as_i64(), Some(10));
    assert_eq!(day["neutral"].as_i64(), Some(3));
}

#[test]
fn msn_insights_and_news_json_preserve_fixture_content() {
    let insights = run_success_json(
        test_bin("msn-insights-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "insights", "BBCA"]),
    );
    assert_eq!(insights["symbol"], "BBCA.JK");
    assert_eq!(insights["last_updated"], "2026-03-26T04:14:57.9197955Z");
    assert!(
        insights["risks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|risk| risk == "Quarterly Revenue YoY Growth: Revenue grew worse than peers")
    );
    let news = run_success_json(
        test_bin("msn-news-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "news", "BBCA", "--limit", "1"]),
    );
    assert_eq!(news.as_array().unwrap().len(), 1);
    assert_eq!(news[0]["id"], "news-1");
    assert_eq!(news[0]["symbol"], "BBCA.JK");
    assert_eq!(news[0]["title"], "BCA reports steady growth");
    assert_eq!(news[0]["provider"], "Contoso News");
    assert_eq!(news[0]["published_at"], "2026-03-20T10:00:00Z");
}

#[test]
fn analysis_json_preserves_metrics_across_reports_and_compare() {
    let fundamental = run_success_json(
        test_bin("fundamental-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "fundamental", "BBCA"]),
    );
    assert_eq!(fundamental["symbol"], "BBCA.JK");
    assert_eq!(
        fundamental["growth"]["revenue_growth"].as_f64(),
        Some(0.118)
    );
    assert_eq!(fundamental["valuation"]["pe_trailing"].as_f64(), Some(25.4));
    assert_eq!(fundamental["risk"]["current_ratio"].as_f64(), Some(1.21));
    for command in ["growth", "valuation", "risk"] {
        let report = run_success_json(
            test_bin(&format!("analysis-{command}"))
                .env("IDX_PROVIDER", "yahoo")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "stocks", command, "BBCA"]),
        );
        assert_eq!(report, fundamental[command]);
    }
    let comparison = run_success_json(
        test_bin("compare-json")
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "compare", "BBCA,BBRI"]),
    );
    assert_eq!(comparison.as_array().unwrap().len(), 2);
    assert_eq!(comparison[0], fundamental);
    assert_eq!(comparison[1]["symbol"], "BBRI.JK");
}

#[test]
fn compare_partial_offline_success_preserves_data_and_diagnostics() {
    let root = test_env_dir("compare-partial-offline");
    let expected = run_success_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "fundamental", "BBCA"]),
    );
    for quiet in [false, true] {
        let mut cmd = bin_with_root(&root);
        cmd.env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .env("IDX_MOCK_ERROR", "1")
            .args(["-o", "json", "--offline", "stocks", "compare", "BBRI,BBCA"]);
        if quiet {
            cmd.arg("--quiet");
        }
        let output = cmd.output().expect("partial comparison");
        assert!(output.status.success(), "{output:?}");
        let actual: Value = serde_json::from_slice(&output.stdout).expect("clean JSON stdout");
        assert_eq!(actual.as_array().unwrap(), std::slice::from_ref(&expected));
        assert_eq!(output.stderr.is_empty(), quiet);
    }
}

#[test]
fn nonfinite_msn_fundamentals_are_null_in_analysis_json() {
    for fixture in [
        "msn_keyratios_infinity.json",
        "msn_keyratios_negative_infinity.json",
    ] {
        for command in ["growth", "valuation", "risk", "fundamental", "compare"] {
            let report = run_success_json(
                test_bin(&format!("{fixture}-{command}"))
                    .env("IDX_PROVIDER", "msn")
                    .env("IDX_USE_MOCK_PROVIDER", "1")
                    .env("IDX_MOCK_MSN_KEYRATIOS_FIXTURE", fixture_path(fixture))
                    .args([
                        "-o",
                        "json",
                        "stocks",
                        command,
                        if command == "compare" {
                            "BBCA,BBRI"
                        } else {
                            "BBCA"
                        },
                    ]),
            );
            match command {
                "valuation" => assert_eq!(report.get("pe_trailing"), Some(&Value::Null)),
                "risk" if fixture.contains("negative") => {
                    assert_eq!(report.get("debt_to_equity"), Some(&Value::Null))
                }
                "fundamental" => {
                    assert_eq!(report["symbol"], "BBCA.JK");
                    assert_eq!(report["valuation"].get("pe_trailing"), Some(&Value::Null));
                }
                "compare" => {
                    assert_eq!(report.as_array().unwrap().len(), 2);
                    assert_eq!(report[0]["symbol"], "BBCA.JK");
                    assert_eq!(report[1]["symbol"], "BBRI.JK");
                    for row in report.as_array().unwrap() {
                        assert_eq!(row["valuation"].get("pe_trailing"), Some(&Value::Null));
                    }
                }
                "growth" => {
                    assert_eq!(report["revenue_growth_pct"].as_f64(), Some(8.1));
                    assert_eq!(report["earnings_growth_pct"].as_f64(), Some(12.1));
                }
                "risk" => assert_eq!(report["current_ratio"].as_f64(), Some(1.4)),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn config_path_prints_path() {
    test_bin("config-path")
        .args(["config", "path"])
        .assert()
        .success()
        .stdout(predicate::str::contains("config.toml"));
}

#[test]
fn config_init_creates_file() {
    let root = test_env_dir("config-init");
    let config_home = root.join("cfg");

    bin_with_root(&root)
        .env("XDG_CONFIG_HOME", &config_home)
        .args(["config", "init"])
        .assert()
        .success();

    assert!(config_home.join("idx/config.toml").exists());
    let raw = fs::read_to_string(config_home.join("idx/config.toml")).expect("read config");
    assert!(raw.contains("provider = \"msn\""));
    assert!(raw.contains("history_provider = \"auto\""));
}

#[test]
fn cache_lifecycle_preserves_json_data_and_stderr_diagnostics() {
    for (command, provider) in [
        ("quote", "yahoo"),
        ("history", "yahoo"),
        ("technical", "yahoo"),
        ("profile", "msn"),
    ] {
        let root = test_env_dir(&format!("cache-lifecycle-{command}"));
        run_error_json(
            bin_with_root(&root)
                .env("IDX_PROVIDER", provider)
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "--offline", "stocks", command, "BBCA"]),
            "CACHEMISS",
        );
        let warm = run_success_json(
            bin_with_root(&root)
                .env("IDX_PROVIDER", provider)
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .env("IDX_CACHE_QUOTE_TTL", "0")
                .env("IDX_CACHE_FUNDAMENTAL_TTL", "0")
                .args(["-o", "json", "stocks", command, "BBCA"]),
        );
        for offline in [true, false] {
            let mut cmd = bin_with_root(&root);
            cmd.env("IDX_PROVIDER", provider)
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .env("IDX_MOCK_ERROR", "1")
                .env("IDX_CACHE_QUOTE_TTL", "0")
                .env("IDX_CACHE_FUNDAMENTAL_TTL", "0")
                .args(["-o", "json"]);
            if offline {
                cmd.arg("--offline");
            }
            let output = cmd.args(["stocks", command, "BBCA"]).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                !output.stderr.is_empty(),
                "missing cache diagnostic for {command}"
            );
            let cached: Value = serde_json::from_slice(&output.stdout).expect("clean JSON stdout");
            assert_eq!(cached, warm, "{command}: offline={offline}");
        }
        run_error_json(
            bin_with_root(&root)
                .env("IDX_PROVIDER", provider)
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "--offline", "stocks", command, "BBRI"]),
            "CACHEMISS",
        );
    }
}

#[test]
fn quote_and_compare_require_symbols() {
    test_bin("quote-no-symbols")
        .args(["stocks", "quote"])
        .assert()
        .failure();
    test_bin("compare-no-symbols")
        .args(["stocks", "compare"])
        .assert()
        .failure();
}

#[test]
fn version_and_cache_emit_json_in_json_mode() {
    let root = test_env_dir("json-meta");

    let version = run_success_stdout(bin_with_root(&root).args(["-o", "json", "version"]));
    let version: Value = serde_json::from_str(&version).expect("version json");
    assert_eq!(version["version"], env!("CARGO_PKG_VERSION"));

    let empty = run_success_json(bin_with_root(&root).args(["-o", "json", "cache", "info"]));
    assert_eq!(empty["files"].as_u64(), Some(0));
    run_success_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "quote", "BBCA"]),
    );
    let populated = run_success_json(bin_with_root(&root).args(["-o", "json", "cache", "info"]));
    let files = populated["files"].as_u64().expect("cache file count");
    assert!(files > 0, "successful quote must populate the cache");
    let cleared = run_success_json(bin_with_root(&root).args(["-o", "json", "cache", "clear"]));
    assert_eq!(cleared["removed"].as_u64(), Some(files));
    let empty = run_success_json(bin_with_root(&root).args(["-o", "json", "cache", "info"]));
    assert_eq!(empty["files"].as_u64(), Some(0));
    run_error_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--offline", "stocks", "quote", "BBCA"]),
        "CACHEMISS",
    );
}

#[test]
fn config_set_and_get_provider_round_trip() {
    let root = test_env_dir("config-provider");

    bin_with_root(&root)
        .args(["config", "set", "general.provider", "msn"])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["config", "get", "general.provider"])
        .assert()
        .success()
        .stdout(predicate::str::contains("msn"));
}

#[test]
fn config_prints_json_only_when_json_is_asked_for() {
    let root = test_env_dir("config-output-format");
    bin_with_root(&root)
        .args(["config", "set", "general.provider", "msn"])
        .assert()
        .success()
        .stdout("ok\n");
    bin_with_root(&root)
        .args(["config", "get", "general.provider"])
        .assert()
        .success()
        .stdout("msn\n");

    let flag = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "config",
        "get",
        "general.provider",
    ]));
    assert_eq!(
        flag,
        serde_json::json!({"key": "general.provider", "value": "msn"})
    );
    let env = run_success_json(
        bin_with_root(&root)
            .env("IDX_OUTPUT", "json")
            .args(["config", "path"]),
    );
    assert!(
        env["path"].as_str().unwrap().ends_with("config.toml"),
        "{env}"
    );

    let piped_auto = bin_with_root(&root)
        .env("IDX_OUTPUT", "auto")
        .args(["config", "path"])
        .output()
        .unwrap();
    assert!(piped_auto.status.success(), "{piped_auto:?}");
    let path = String::from_utf8(piped_auto.stdout).unwrap();
    assert!(
        path.trim_end().ends_with("config.toml") && !path.starts_with('{'),
        "scripts read `$(idx config path)`, so piped auto output stays plain text: {path}"
    );
}

fn default_output_bin(root: &Path) -> Command {
    let mut cmd = bin_with_root(root);
    cmd.env_remove("IDX_OUTPUT")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_CACHE_QUOTE_TTL", "0");
    cmd
}

fn assert_quote_table(cmd: &mut Command, case: &str) {
    let output = cmd.output().expect("run quote");
    assert!(output.status.success(), "{case}: {output:?}");
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert!(
        stdout.contains("SYMBOL") && !stdout.starts_with('[') && !stdout.starts_with('{'),
        "{case}: expected a table, got {stdout}"
    );
}

#[test]
fn output_defaults_to_json_and_a_fresh_config_does_not_pin_it() {
    let root = test_env_dir("default-json-output");
    let quotes = run_success_json(default_output_bin(&root).args(["stocks", "quote", "BBCA"]));
    assert_eq!(quotes[0]["symbol"], "BBCA.JK", "{quotes}");

    default_output_bin(&root)
        .args(["config", "init"])
        .assert()
        .success();
    let raw = fs::read_to_string(root.join("config/idx/config.toml")).unwrap();
    assert!(
        !raw.contains("output"),
        "a generated config leaves output to the built-in json default: {raw}"
    );
    let quotes = run_success_json(default_output_bin(&root).args(["stocks", "quote", "BBCA"]));
    assert_eq!(quotes[0]["symbol"], "BBCA.JK", "{quotes}");

    let path = default_output_bin(&root)
        .args(["config", "path"])
        .output()
        .unwrap();
    let path = String::from_utf8(path.stdout).unwrap();
    assert!(
        path.trim_end().ends_with("config.toml") && !path.starts_with('{'),
        "`$(idx config path)` stays plain text under the json default: {path}"
    );

    run_error_json_for(
        default_output_bin(&root).args(["stocks", "quote", "../x"]),
        "INVALIDINPUT",
        "errors on stderr follow the json default",
    );
}

#[test]
fn table_flag_prints_tables_over_env_and_config_json() {
    let root = test_env_dir("table-flag");
    default_output_bin(&root)
        .args(["config", "set", "general.output", "json"])
        .assert()
        .success();
    for (case, args) in [
        (
            "before the subcommand",
            &["--table", "stocks", "quote", "BBCA"][..],
        ),
        (
            "after the subcommand",
            &["stocks", "quote", "BBCA", "--table"][..],
        ),
    ] {
        assert_quote_table(
            default_output_bin(&root)
                .env("IDX_OUTPUT", "json")
                .args(args),
            case,
        );
    }
    assert_quote_table(
        default_output_bin(&root).args(["--table", "stocks", "quote", "BBCA"]),
        "over config output = json",
    );

    let error = default_output_bin(&root)
        .env("IDX_OUTPUT", "json")
        .args(["--table", "stocks", "quote", "../x"])
        .output()
        .unwrap();
    assert!(!error.status.success(), "{error:?}");
    let stderr = String::from_utf8(error.stderr).unwrap();
    assert!(
        stderr.starts_with("Error: "),
        "--table errors are human text: {stderr}"
    );
}

#[test]
fn table_flag_conflicts_with_output_flag() {
    let root = test_env_dir("table-flag-conflict");
    for args in [
        &["--table", "-o", "json", "stocks", "quote", "BBCA"][..],
        &["-o", "jsonl", "stocks", "quote", "BBCA", "--table"][..],
        &["stocks", "--table", "quote", "BBCA", "-o", "json"][..],
    ] {
        let error = run_error_json_for(
            default_output_bin(&root).args(args),
            "INVALIDINPUT",
            "--table with -o is a clap conflict",
        );
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|message| message.contains("cannot be used with")),
            "{error}"
        );
    }
    default_output_bin(&root)
        .args(["--table", "-o", "table", "stocks", "quote", "BBCA"])
        .assert()
        .failure()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn explicit_auto_output_is_still_json_when_piped() {
    let root = test_env_dir("explicit-auto-output");
    for (case, cmd) in [
        (
            "-o auto",
            default_output_bin(&root).args(["-o", "auto", "stocks", "quote", "BBCA"]),
        ),
        (
            "IDX_OUTPUT=auto",
            default_output_bin(&root)
                .env("IDX_OUTPUT", "auto")
                .args(["stocks", "quote", "BBCA"]),
        ),
    ] {
        let quotes = run_success_json(cmd);
        assert_eq!(quotes[0]["symbol"], "BBCA.JK", "{case}: {quotes}");
    }
}

#[test]
fn config_set_and_get_ownership_db_path_round_trip() {
    let root = test_env_dir("config-ownership-db-path");

    bin_with_root(&root)
        .args(["config", "set", "ownership.db_path", "/tmp/ownership.db"])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["config", "get", "ownership.db_path"])
        .assert()
        .success()
        .stdout(predicate::str::contains("/tmp/ownership.db"));
}

#[test]
fn config_set_and_get_ownership_snapshot_manifest_round_trip() {
    let root = test_env_dir("config-ownership-snapshot-manifest");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.snapshot_manifest",
            "/tmp/ownership-latest.json",
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["config", "get", "ownership.snapshot_manifest"])
        .assert()
        .success()
        .stdout(predicate::str::contains("/tmp/ownership-latest.json"));
}

#[test]
fn config_set_mixed_case_provider_does_not_break_future_loads() {
    let root = test_env_dir("config-mixed-case-provider");

    bin_with_root(&root)
        .args(["config", "init"])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["config", "set", "general.provider", "Msn"])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["version"])
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn ownership_import_fetch_bing_reports_unsupported() {
    run_error_json(
        test_bin("ownership-fetch-bing-unsupported").args([
            "-o",
            "json",
            "ownership",
            "import",
            "--fetch-bing",
            "BBCA",
        ]),
        "UNSUPPORTED",
    );
}

#[test]
fn ownership_releases_uses_xdg_data_home_default_db_path() {
    let root = test_env_dir("ownership-xdg-data-home");
    let data_home = root.join("xdg-data");

    bin_with_root(&root)
        .env("XDG_DATA_HOME", &data_home)
        .args(["ownership", "releases"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "No ownership releases imported yet.",
        ));

    assert!(
        data_home.join("idx").join("ownership.db").exists(),
        "ownership db should be created under XDG_DATA_HOME when no custom path is configured"
    );
}

/// Answers every request like Cloudflare's challenge and counts them. Without
/// `mitigated` it is a plain 403 from the origin. Returns the URL and the count.
fn spawn_403_server(mitigated: bool) -> (String, Arc<AtomicUsize>) {
    let extra = if mitigated {
        "cf-mitigated: challenge\r\n"
    } else {
        ""
    };
    let body = "<html><title>Just a moment...</title></html>";
    spawn_counting_server(format!(
        "HTTP/1.1 403 Forbidden\r\nServer: cloudflare\r\n{extra}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ))
}

/// Answers every request with `response`, counting them.
fn spawn_counting_server(response: String) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
    let addr = listener.local_addr().expect("local addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&hits);

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(response.as_bytes());
        }
    });

    (format!("http://{addr}"), hits)
}

fn discover_with(
    name: &str,
    announcements: &str,
    page: &str,
    extra: &[&str],
) -> std::process::Output {
    test_bin(name)
        .env("IDX_CURL_IMPERSONATE_BIN", "curl")
        .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", announcements)
        .env("IDX_OWNERSHIP_DATA_LIST_URL", page)
        .args(["-o", "json", "ownership", "discover"])
        .args(extra)
        .output()
        .expect("ownership discover output")
}

/// The one JSON error on stderr, after any diagnostic JSON lines.
fn stderr_error(output: &std::process::Output) -> Value {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr.lines().last().unwrap_or_default();
    serde_json::from_str(line).unwrap_or_else(|_| panic!("stderr is not JSON: {stderr}"))
}

#[test]
fn ownership_discover_names_a_cloudflare_challenge_after_one_round() {
    let (announcements, announcement_hits) = spawn_403_server(true);
    let (page, page_hits) = spawn_403_server(true);

    let output = discover_with("ownership-discover-challenge", &announcements, &page, &[]);

    assert_eq!(output.status.code(), Some(6));
    assert!(output.stdout.is_empty());
    let error = stderr_error(&output);
    assert_eq!(error["code"], "CLOUDFLARECHALLENGE");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("cf-mitigated: challenge"),
        "{error}"
    );
    assert!(
        !error["message"]
            .as_str()
            .unwrap()
            .contains("idx-curl-probe"),
        "{error}"
    );
    assert_eq!(announcement_hits.load(Ordering::SeqCst), 1);
    assert_eq!(page_hits.load(Ordering::SeqCst), 1);
}

#[test]
fn ownership_discover_plain_403_stays_http_and_keeps_retrying() {
    let (announcements, announcement_hits) = spawn_403_server(false);
    let (page, page_hits) = spawn_403_server(false);

    let output = discover_with("ownership-discover-plain-403", &announcements, &page, &[]);

    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
    assert_eq!(stderr_error(&output)["code"], "HTTP");
    assert_eq!(announcement_hits.load(Ordering::SeqCst), 2);
    assert_eq!(page_hits.load(Ordering::SeqCst), 2);
}

fn announcement_fixture_url() -> String {
    let raw = r#"{
      "Items": [{
        "PublishDate": "2026-03-10T12:09:09",
        "Title": "Pemegang Saham di atas 1% (KSEI)",
        "AnnouncementType": "",
        "Code": "Semua Emiten Saham",
        "Attachments": [{
          "PDFFilename": "above1.pdf",
          "FullSavePath": "https://www.idx.co.id/StaticData/above1.pdf",
          "IsAttachment": 1,
          "OriginalFilename": "above1_lamp1.pdf"
        }],
        "PdfPath": ""
      }],
      "ItemCount": 1,
      "PageSize": 10,
      "PageNumber": 1,
      "PageCount": 1
    }"#;
    spawn_single_response_server("application/json", raw)
}

#[test]
fn ownership_discover_warns_on_a_challenged_data_page_by_default() {
    let (page, _) = spawn_403_server(true);

    let output = discover_with(
        "ownership-discover-partial",
        &announcement_fixture_url(),
        &page,
        &[],
    );

    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cf-mitigated: challenge"),
        "{output:?}"
    );
}

#[test]
fn ownership_discover_require_data_page_fails_on_a_challenged_page() {
    let (page, _) = spawn_403_server(true);

    let output = discover_with(
        "ownership-discover-require-challenge",
        &announcement_fixture_url(),
        &page,
        &["--require-data-page"],
    );

    assert_eq!(output.status.code(), Some(6));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "CLOUDFLARECHALLENGE");
}

#[test]
fn ownership_discover_require_data_page_keeps_other_page_failures_distinct() {
    let unreachable = discover_with(
        "ownership-discover-require-unreachable",
        &announcement_fixture_url(),
        UNREACHABLE_DATA_LIST_URL,
        &["--require-data-page"],
    );
    assert_eq!(unreachable.status.code(), Some(4));
    assert!(unreachable.stdout.is_empty(), "{unreachable:?}");
    assert_eq!(stderr_error(&unreachable)["code"], "HTTP");

    let list_without_reports = spawn_single_response_server("application/json", r#"{"items":[]}"#);
    let unparsed = discover_with(
        "ownership-discover-require-unparsed",
        &announcement_fixture_url(),
        &list_without_reports,
        &["--require-data-page"],
    );
    assert_eq!(unparsed.status.code(), Some(1));
    assert!(unparsed.stdout.is_empty(), "{unparsed:?}");
    assert_eq!(
        stderr_error(&unparsed)["code"],
        "PARSEERROR",
        "a well-formed list with no reports loads but parses to nothing"
    );
}

#[test]
fn ownership_discover_require_data_page_passes_with_the_page() {
    let page = fs::read_to_string(fixture_path("idx_share_ownership_list_excerpt.json"))
        .expect("read share ownership list fixture");
    let page_url = spawn_single_response_server("application/json", page);

    let output = discover_with(
        "ownership-discover-require-ok",
        "http://127.0.0.1:9/announcements",
        &page_url,
        &["--require-data-page", "--limit", "1"],
    );

    assert!(output.status.success(), "{output:?}");
    let reports: Value = serde_json::from_slice(&output.stdout).expect("parse discover json");
    assert_eq!(reports[0]["as_of_date"], "2026-10-30");
}

#[test]
fn ownership_discover_logs_the_passing_profile_only_when_verbose() {
    let page = fs::read_to_string(fixture_path("idx_share_ownership_list_excerpt.json"))
        .expect("read share ownership list fixture");
    let run = |name: &str, flags: &[&str]| {
        test_bin(name)
            .env("IDX_CURL_IMPERSONATE_BIN", "curl")
            .env(
                "IDX_OWNERSHIP_ANNOUNCEMENT_API_URL",
                "http://127.0.0.1:9/announcements",
            )
            .env(
                "IDX_OWNERSHIP_DATA_LIST_URL",
                spawn_single_response_server("application/json", page.clone()),
            )
            .args(flags)
            .args(["-o", "json", "ownership", "discover", "--limit", "1"])
            .output()
            .expect("ownership discover output")
    };

    let verbose = run("ownership-discover-verbose", &["-v"]);
    assert!(verbose.status.success(), "{verbose:?}");
    assert!(
        String::from_utf8_lossy(&verbose.stderr).contains("fetched with curl"),
        "{verbose:?}"
    );

    let default = run("ownership-discover-not-verbose", &[]);
    assert!(default.status.success(), "{default:?}");
    assert!(
        !String::from_utf8_lossy(&default.stderr).contains("fetched with"),
        "{default:?}"
    );
}

/// A directory holding only curl-impersonate profiles, which are real curl
/// routed to a local port, so the code's own fallback list picks them up.
#[cfg(unix)]
fn fake_profiles(name: &str, profiles: &[(&str, &str)]) -> PathBuf {
    let curl = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|dir| dir.join("curl"))
        .find(|path| path.is_file())
        .expect("curl on PATH");
    let dir = test_env_dir(name).join("profiles");
    fs::create_dir_all(&dir).expect("create profile dir");
    for (profile, server) in profiles {
        let port = server.rsplit(':').next().expect("server port");
        let path = dir.join(profile);
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nexec {} --connect-to ::127.0.0.1:{port} \"$@\"\n",
                curl.display()
            ),
        )
        .expect("write fake profile");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake profile");
    }
    dir
}

/// Discovery using the profile fallback list, not a pinned binary.
#[cfg(unix)]
fn discover_with_profiles(name: &str, profiles: &Path, flags: &[&str]) -> std::process::Output {
    test_bin(name)
        .env_remove("IDX_CURL_IMPERSONATE_BIN")
        .env("PATH", profiles)
        .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", "http://idx.test/api")
        .env("IDX_OWNERSHIP_DATA_LIST_URL", "http://idx.test/list")
        .args(flags)
        .args(["-o", "json", "ownership", "discover"])
        .output()
        .expect("ownership discover output")
}

#[cfg(unix)]
#[test]
fn challenged_profiles_get_one_round_per_url() {
    let (server, hits) = spawn_403_server(true);
    let profiles = fake_profiles(
        "fallback-challenged",
        &[("curl_chrome142", &server), ("curl_firefox144", &server)],
    );

    let output = discover_with_profiles("fallback-challenged-run", &profiles, &[]);

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "CLOUDFLARECHALLENGE");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        4,
        "two urls, each tried once by each of two profiles"
    );
}

#[cfg(unix)]
#[test]
fn plain_403_profiles_keep_both_rounds() {
    let (server, hits) = spawn_403_server(false);
    let profiles = fake_profiles(
        "fallback-plain-403",
        &[("curl_chrome142", &server), ("curl_firefox144", &server)],
    );

    let output = discover_with_profiles("fallback-plain-403-run", &profiles, &[]);

    assert_eq!(output.status.code(), Some(4), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "HTTP");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        8,
        "two urls, two profiles, two rounds"
    );
}

#[cfg(unix)]
#[test]
fn a_profile_can_pass_after_another_is_challenged_and_is_logged() {
    let (challenged, _) = spawn_403_server(true);
    let page = fs::read_to_string(fixture_path("idx_share_ownership_list_excerpt.json"))
        .expect("read share ownership list fixture");
    let (passing, _) = spawn_counting_server(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    ));
    let profiles = fake_profiles(
        "fallback-passes",
        &[
            ("curl_chrome142", &challenged),
            ("curl_firefox144", &passing),
        ],
    );

    let output = discover_with_profiles("fallback-passes-run", &profiles, &["-v"]);

    assert!(output.status.success(), "{output:?}");
    let reports: Value = serde_json::from_slice(&output.stdout).expect("parse discover json");
    assert_eq!(reports[0]["as_of_date"], "2026-10-30");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("IDX share ownership data page discovery: fetched with curl_firefox144"),
        "{output:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_challenge_outranks_a_later_profile_failing() {
    let (challenged, _) = spawn_403_server(true);
    let profiles = fake_profiles(
        "fallback-later-failure",
        &[
            ("curl_chrome142", &challenged),
            ("curl_firefox144", UNREACHABLE_DATA_PAGE_PORT),
        ],
    );

    let output = discover_with_profiles("fallback-later-failure-run", &profiles, &[]);

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "CLOUDFLARECHALLENGE");
}

#[test]
fn ownership_discover_keeps_the_challenge_past_an_announcement_miss() {
    let announcements = spawn_single_response_server("application/json", r#"{"Items":[]}"#);
    let (page, _) = spawn_403_server(true);

    let output = discover_with("discover-miss-and-challenge", &announcements, &page, &[]);

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "CLOUDFLARECHALLENGE");
}

#[test]
fn ownership_discover_does_not_blame_a_challenge_for_a_changed_page() {
    let (announcements, _) = spawn_403_server(true);
    let list_without_reports = spawn_single_response_server("application/json", r#"{"items":[]}"#);

    let output = discover_with(
        "discover-challenge-and-parse",
        &announcements,
        &list_without_reports,
        &[],
    );

    assert_eq!(output.status.code(), Some(4), "{output:?}");
    assert_eq!(stderr_error(&output)["code"], "HTTP");
}

/// idx.co.id download URLs always go through curl, so a wrapper points real curl
/// at the local server, keeping this off the live network.
#[cfg(unix)]
#[test]
fn ownership_import_url_names_a_cloudflare_challenge() {
    let (server, hits) = spawn_403_server(true);
    let port = server.rsplit(':').next().expect("server port");
    let root = test_env_dir("ownership-import-challenge");
    let wrapper = root.join("curl-wrapper");
    fs::write(
        &wrapper,
        format!("#!/bin/sh\nexec curl --connect-to ::127.0.0.1:{port} \"$@\"\n"),
    )
    .expect("write curl wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod curl wrapper");

    let output = bin_with_root(&root)
        .env("IDX_CURL_IMPERSONATE_BIN", &wrapper)
        .args([
            "-o",
            "json",
            "ownership",
            "import",
            "--url",
            "http://www.idx.co.id/Media/fixture/peng-2026-09-00024-satu-persen.xlsx",
        ])
        .output()
        .expect("ownership import output");

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(stderr_error(&output)["code"], "CLOUDFLARECHALLENGE");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// A fake profile routed here fails to connect (nothing listens on port 9).
#[cfg(unix)]
const UNREACHABLE_DATA_PAGE_PORT: &str = "http://127.0.0.1:9";

/// Keeps discovery tests off the live IDX file list (nothing listens on port 9).
const UNREACHABLE_DATA_LIST_URL: &str = "http://127.0.0.1:9/primary/list/";

#[test]
fn ownership_discover_finds_xlsx_in_the_data_page_list() {
    let page = fs::read_to_string(fixture_path("idx_share_ownership_list_excerpt.json"))
        .expect("read share ownership list fixture");
    let page_url = spawn_single_response_server("application/json", page);

    let output = test_bin("ownership-discover-data-page")
        .env("IDX_CURL_IMPERSONATE_BIN", "curl")
        .env(
            "IDX_OWNERSHIP_ANNOUNCEMENT_API_URL",
            "http://127.0.0.1:9/announcements",
        )
        .env("IDX_OWNERSHIP_DATA_LIST_URL", &page_url)
        .args(["-o", "json", "ownership", "discover", "--limit", "1"])
        .output()
        .expect("ownership discover json output");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let reports: Value = serde_json::from_slice(&output.stdout).expect("parse discover json");
    let latest = &reports[0];
    assert_eq!(latest["family"], "above_one_percent");
    assert_eq!(latest["status"], "supported");
    assert_eq!(latest["format"], "xlsx");
    assert_eq!(latest["as_of_date"], "2026-10-30");
    assert_eq!(
        latest["pdf_url"],
        "https://www.idx.co.id/Media/wlef2nvt/peng-2026-10-00029-satu-persen.xlsx"
    );
    assert_eq!(
        latest["listing_page_url"],
        "https://www.idx.co.id/id/perusahaan-tercatat/data-kepemilikan-saham/",
        "provenance names the page people visit; the query is the list behind it"
    );
    assert!(
        latest["query_url"]
            .as_str()
            .unwrap()
            .ends_with("?lang=id&start=0&length=9999"),
        "{latest}"
    );
}

/// `--list-file` gives what a live `--require-data-page` discovery of the same
/// list gives, and contacts nothing: both IDX sources here count their hits.
#[test]
fn ownership_discover_reads_a_saved_list_without_the_network() {
    let list = fs::read_to_string(fixture_path("idx_share_ownership_list_excerpt.json"))
        .expect("read share ownership list fixture");
    let root = test_env_dir("ownership-discover-list-file");
    let saved = root.join("list.json");
    fs::write(&saved, &list).expect("write saved list");

    let run = |name: &str, list_url: &str, announcements: &str, extra: &[&str]| {
        test_bin(name)
            .env("IDX_CURL_IMPERSONATE_BIN", "curl")
            .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", announcements)
            .env("IDX_OWNERSHIP_DATA_LIST_URL", list_url)
            .args(["-o", "json", "ownership", "discover", "--limit", "50"])
            .args(extra)
            .output()
            .expect("ownership discover output")
    };

    let (list_server, list_hits) = spawn_counting_server(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}",
        list.len()
    ));
    let live = run(
        "ownership-discover-list-live",
        &list_server,
        "http://127.0.0.1:9/announcements",
        &["--require-data-page"],
    );
    assert!(live.status.success(), "{live:?}");
    assert_eq!(list_hits.load(Ordering::SeqCst), 1);

    let (announcement_server, announcement_hits) = spawn_403_server(true);
    let saved_arg = saved.to_str().expect("utf-8 path");
    let offline = run(
        "ownership-discover-list-offline",
        &list_server,
        &announcement_server,
        &["--list-file", saved_arg],
    );
    assert!(offline.status.success(), "{offline:?}");
    assert_eq!(
        list_hits.load(Ordering::SeqCst),
        1,
        "the saved list is not refetched"
    );
    assert_eq!(announcement_hits.load(Ordering::SeqCst), 0);

    let live: Value = serde_json::from_slice(&live.stdout).expect("parse live json");
    let offline: Value = serde_json::from_slice(&offline.stdout).expect("parse offline json");
    assert_eq!(offline, live);
    let dates: Vec<_> = offline
        .as_array()
        .unwrap()
        .iter()
        .map(|report| report["as_of_date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, ["2026-10-30", "2026-09-30", "2026-08-31"]);
}

#[test]
fn ownership_discover_list_file_errors() {
    let root = test_env_dir("ownership-discover-list-file-errors");
    let discover = |name: &str, file: &Path| {
        test_bin(name)
            .args(["-o", "json", "ownership", "discover", "--list-file"])
            .arg(file)
            .output()
            .expect("ownership discover output")
    };

    let missing = discover("ownership-discover-list-missing", &root.join("absent.json"));
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(missing.stdout.is_empty());
    assert_eq!(stderr_error(&missing)["code"], "IO");

    let cloudflare_page_saved_by_a_browser = root.join("challenge.json");
    fs::write(
        &cloudflare_page_saved_by_a_browser,
        "<!DOCTYPE html><title>Just a moment...</title>",
    )
    .expect("write challenge page");
    let not_json = discover(
        "ownership-discover-list-challenge",
        &cloudflare_page_saved_by_a_browser,
    );
    assert_eq!(not_json.status.code(), Some(1), "{not_json:?}");
    assert!(not_json.stdout.is_empty());
    assert_eq!(stderr_error(&not_json)["code"], "PARSEERROR");

    let only_above5 = root.join("above5.json");
    fs::write(
        &only_above5,
        r#"{"items":[{"Description":"Pemegang Saham di Atas 5% per 9 November 2026","Prospectus":"https://www.idx.co.id/Media/a/b-lima-persen.xlsx"}]}"#,
    )
    .expect("write above-5% list");
    let no_match = test_bin("ownership-discover-list-no-match")
        .args(["-o", "json", "ownership", "discover", "--family", "above1"])
        .arg("--list-file")
        .arg(&only_above5)
        .output()
        .expect("ownership discover output");
    assert_eq!(no_match.status.code(), Some(3), "{no_match:?}");
    assert!(no_match.stdout.is_empty());
    assert_eq!(
        stderr_error(&no_match)["code"],
        "NOMARKETDATA",
        "a list with no report in the family: nothing matched, not a network failure"
    );
}

#[test]
fn ownership_discover_lists_fixture_candidates() {
    let body = fs::read_to_string(fixture_path("idx_announcement_kepemilikan.json"))
        .expect("read ownership discovery fixture");
    let json_url = spawn_single_response_server("application/json", body);

    test_bin("ownership-discover")
        .env("IDX_CURL_IMPERSONATE_BIN", "curl")
        .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", &json_url)
        .env("IDX_OWNERSHIP_DATA_LIST_URL", UNREACHABLE_DATA_LIST_URL)
        .env(
            "IDX_OWNERSHIP_ANNOUNCEMENT_PAGE_URL",
            "http://127.0.0.1/pengumuman",
        )
        .args([
            "ownership",
            "discover",
            "--family",
            "above5",
            "--limit",
            "2",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Above 5%"))
        .stdout(predicate::str::contains(
            "20260327_Semua Emiten Saham_Pengumuman Bursa_32055594.pdf",
        ))
        .stdout(predicate::str::contains(
            "20260327_Semua Emiten Saham_Pengumuman Bursa_32055594_lamp1.pdf",
        ));
}

#[test]
fn ownership_discover_supports_above1_family() {
    let body = r#"{
      "Items": [
        {
          "PublishDate": "2026-03-10T12:09:09",
          "Title": "Pemegang Saham di atas 1% (KSEI)",
          "AnnouncementType": "",
          "Code": "Semua Emiten Saham",
          "Attachments": [
            {
              "PDFFilename": "d67ebf37e6_10d4080288.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/d67ebf37e6_10d4080288.pdf",
              "IsAttachment": 0,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554.pdf"
            },
            {
              "PDFFilename": "b9b638e5a8_8928aca255.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/b9b638e5a8_8928aca255.pdf",
              "IsAttachment": 1,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554_lamp1.pdf"
            }
          ],
          "PdfPath": ""
        }
      ],
      "ItemCount": 1,
      "PageSize": 10,
      "PageNumber": 1,
      "PageCount": 1
    }"#;
    let json_url = spawn_single_response_server("application/json", body.to_string());

    test_bin("ownership-discover-above1")
        .env("IDX_CURL_IMPERSONATE_BIN", "curl")
        .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", &json_url)
        .env("IDX_OWNERSHIP_DATA_LIST_URL", UNREACHABLE_DATA_LIST_URL)
        .env(
            "IDX_OWNERSHIP_ANNOUNCEMENT_PAGE_URL",
            "http://127.0.0.1/pengumuman",
        )
        .args([
            "ownership",
            "discover",
            "--family",
            "above1",
            "--limit",
            "2",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Above 1%"))
        .stdout(predicate::str::contains(
            "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554_lamp1.pdf",
        ))
        .stderr(predicate::str::contains("warning:"))
        .stderr(predicate::str::contains(
            "IDX share ownership data page discovery",
        ));
}

#[test]
fn ownership_discover_defaults_to_above1_and_prefers_supported_attachment() {
    let body = r#"{
      "Items": [
        {
          "PublishDate": "2026-03-10T12:09:09",
          "Title": "Pemegang Saham di atas 1% (KSEI)",
          "AnnouncementType": "",
          "Code": "Semua Emiten Saham",
          "Attachments": [
            {
              "PDFFilename": "d67ebf37e6_10d4080288.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/d67ebf37e6_10d4080288.pdf",
              "IsAttachment": 0,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554.pdf"
            },
            {
              "PDFFilename": "b9b638e5a8_8928aca255.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/b9b638e5a8_8928aca255.pdf",
              "IsAttachment": 1,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554_lamp1.pdf"
            }
          ],
          "PdfPath": ""
        }
      ],
      "ItemCount": 1,
      "PageSize": 10,
      "PageNumber": 1,
      "PageCount": 1
    }"#;
    let json_url = spawn_single_response_server("application/json", body.to_string());

    let output = test_bin("ownership-discover-default")
        .env("IDX_CURL_IMPERSONATE_BIN", "curl")
        .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", &json_url)
        .env("IDX_OWNERSHIP_DATA_LIST_URL", UNREACHABLE_DATA_LIST_URL)
        .env(
            "IDX_OWNERSHIP_ANNOUNCEMENT_PAGE_URL",
            "http://127.0.0.1/pengumuman",
        )
        .args(["ownership", "discover", "--limit", "1"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let stdout = String::from_utf8(output).expect("utf8 stdout");
    assert!(stdout.contains("Above 1%"));
    assert!(stdout.contains("supported"));
    assert!(stdout.contains("20260310_Semua Emiten Saham_Pengumuman Bursa_32052554_lamp1.pdf"));
    assert!(!stdout.contains("20260310_Semua Emiten Saham_Pengumuman Bursa_32052554.pdf\n"));
}

#[test]
fn ownership_discover_json_includes_status() {
    let body = r#"{
      "Items": [
        {
          "PublishDate": "2026-03-10T12:09:09",
          "Title": "Pemegang Saham di atas 1% (KSEI)",
          "AnnouncementType": "",
          "Code": "Semua Emiten Saham",
          "Attachments": [
            {
              "PDFFilename": "d67ebf37e6_10d4080288.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/d67ebf37e6_10d4080288.pdf",
              "IsAttachment": 0,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554.pdf"
            },
            {
              "PDFFilename": "b9b638e5a8_8928aca255.pdf",
              "FullSavePath": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/ANNOUNCEMENTSTOCK/From_EREP/202603/b9b638e5a8_8928aca255.pdf",
              "IsAttachment": 1,
              "OriginalFilename": "20260310_Semua Emiten Saham_Pengumuman Bursa_32052554_lamp1.pdf"
            }
          ],
          "PdfPath": ""
        }
      ],
      "ItemCount": 1,
      "PageSize": 10,
      "PageNumber": 1,
      "PageCount": 1
    }"#;
    let json_url = spawn_single_response_server("application/json", body.to_string());

    let discovered = run_success_json(
        test_bin("ownership-discover-json-status")
            .env("IDX_CURL_IMPERSONATE_BIN", "curl")
            .env("IDX_OWNERSHIP_ANNOUNCEMENT_API_URL", &json_url)
            .env("IDX_OWNERSHIP_DATA_LIST_URL", UNREACHABLE_DATA_LIST_URL)
            .env(
                "IDX_OWNERSHIP_ANNOUNCEMENT_PAGE_URL",
                "http://127.0.0.1/pengumuman",
            )
            .args(["-o", "json", "ownership", "discover", "--limit", "1"]),
    );
    assert_eq!(discovered[0]["status"], "supported");
}

#[test]
fn ownership_import_url_rejects_html_response_before_pdf_parse() {
    let html_base = spawn_single_response_server(
        "text/html; charset=utf-8",
        "<!doctype html><html><body>blocked</body></html>",
    );
    let html_url = pdf_url(&html_base, "blocked");

    test_bin("ownership-import-url-html")
        .args(["ownership", "import", "--url", &html_url])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "returned HTML instead of a PDF/direct attachment",
        ));
}

#[test]
fn ownership_import_url_rejects_listing_page_inputs() {
    test_bin("ownership-import-url-listing-page")
        .args([
            "ownership",
            "import",
            "--url",
            "https://www.idx.co.id/id/berita/pengumuman/",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "ownership import --url accepts direct XLSX or PDF URLs only",
        ))
        .stderr(predicate::str::contains("ownership discover"));
}

#[test]
fn ownership_import_url_supported_pdf_succeeds_with_fake_mutool() {
    let root = test_env_dir("ownership-import-supported-remote");
    let db_path = root.join("ownership.db");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt.xml"),
    );
    let pdf_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let pdf_url = pdf_url(&pdf_base, "supported");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .args(["ownership", "import", "--url", &pdf_url])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported 1 rows for 1 tickers"));

    bin_with_root(&root)
        .args(["ownership", "releases"])
        .assert()
        .success()
        .stdout(predicate::str::contains("2026-02-27"))
        .stdout(predicate::str::contains(&pdf_url));
}

#[test]
fn ownership_import_url_caches_download_under_xdg_cache_home() {
    let root = test_env_dir("ownership-import-xdg-cache");
    let db_path = root.join("ownership.db");
    let cache_home = root.join("xdg-cache");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt.xml"),
    );
    let pdf_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let pdf_url = pdf_url(&pdf_base, "cached-raw");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["ownership", "import", "--url", &pdf_url])
        .assert()
        .success();

    assert!(
        cache_home
            .join("idx")
            .join("ownership")
            .join("raw")
            .join("cached-raw.pdf")
            .exists(),
        "downloaded remote PDF should be cached under XDG_CACHE_HOME"
    );
}

#[test]
fn ownership_import_url_duplicate_release_is_skipped() {
    let root = test_env_dir("ownership-import-duplicate-release");
    let db_path = root.join("ownership.db");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt.xml"),
    );
    let first_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let second_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let first_url = pdf_url(&first_base, "supported-first");
    let second_url = pdf_url(&second_base, "supported-second");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .args(["ownership", "import", "--url", &first_url])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .args(["ownership", "import", "--url", &second_url])
        .assert()
        .success()
        .stdout(predicate::str::contains("Release already imported"));
}

#[test]
fn ownership_import_file_xlsx_supports_ticker_and_releases() {
    let root = test_env_dir("ownership-import-xlsx");
    let db_path = root.join("ownership.db");
    let xlsx_path = root.join("peng-2026-08-00017-satu-persen.xlsx");
    fs::write(
        &xlsx_path,
        include_bytes!("../../idx-core/tests/fixtures/ksei_above1_20260831_excerpt.xlsx"),
    )
    .expect("write xlsx fixture");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    let imported = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "import",
        "--file",
        xlsx_path.to_str().unwrap(),
    ]));
    assert_eq!(imported["as_of_date"], "2026-08-31");
    assert_eq!(imported["inserted_rows"].as_u64(), Some(17));
    let ticker =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "ticker", "BBCA"]));
    assert_eq!(ticker["ksei_as_of"], "2026-08-31");
    assert!(
        ticker["holders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "DWIMURIA INVESTAMA ANDALAN"
                && row["percentage_bps"].as_i64() == Some(5494))
    );
    let releases =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "releases"]));
    assert_eq!(releases.as_array().unwrap().len(), 1);
    assert_eq!(releases[0]["as_of_date"], "2026-08-31");
    assert_eq!(releases[0]["row_count"].as_u64(), Some(17));
}

#[test]
fn ownership_lookups_of_an_unknown_name_are_not_found_rather_than_parse_errors() {
    let root = test_env_dir("ownership-unknown-lookups");
    let db_path = root.join("ownership.db");
    let xlsx_path = root.join("peng-2026-08-00017-satu-persen.xlsx");
    fs::write(
        &xlsx_path,
        include_bytes!("../../idx-core/tests/fixtures/ksei_above1_20260831_excerpt.xlsx"),
    )
    .expect("write xlsx fixture");
    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "import",
        "--file",
        xlsx_path.to_str().unwrap(),
    ]));

    for args in [
        ["ownership", "entity", "ZZZZZZNOTANINVESTOR"],
        ["ownership", "ticker", "ZZZZ"],
        ["ownership", "graph", "ZZZZZZNOTANINVESTOR"],
    ] {
        let case = args.join(" ");
        let output = bin_with_root(&root)
            .args(["-o", "json"])
            .args(args)
            .output()
            .expect("run lookup");
        assert_eq!(output.status.code(), Some(3), "{case}: {output:?}");
        run_error_json_for(
            bin_with_root(&root).args(["-o", "json"]).args(args),
            "SYMBOLNOTFOUND",
            &case,
        );
    }

    let known = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "entity",
        "dwimuria",
    ]));
    assert_eq!(
        known["entity"]["canonical_name"],
        "DWIMURIA INVESTAMA ANDALAN"
    );
}

/// A report fetched by other means (a browser when IDX refuses curl) keeps its
/// provenance: `--source-url` is recorded as an import by `--url` would.
#[test]
fn ownership_import_file_with_source_url_records_provenance() {
    let root = test_env_dir("ownership-import-source-url");
    let db_path = root.join("ownership.db");
    let xlsx_path = root.join("peng-2026-08-00017-satu-persen.xlsx");
    fs::write(
        &xlsx_path,
        include_bytes!("../../idx-core/tests/fixtures/ksei_above1_20260831_excerpt.xlsx"),
    )
    .expect("write xlsx fixture");
    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    let xlsx = xlsx_path.to_str().unwrap();
    let url = "https://www.idx.co.id/Media/fahlw1o2/peng-2026-08-00017-satu-persen.xlsx";

    for (case, args) in [
        (
            "a source url of another format than the file",
            vec![
                "--file",
                xlsx,
                "--source-url",
                "https://www.idx.co.id/Media/x/r.pdf",
            ],
        ),
        (
            "a source url that is not http(s)",
            vec!["--file", xlsx, "--source-url", "/tmp/peng.xlsx"],
        ),
        (
            "a source url with no file to attach it to",
            vec!["--url", url, "--source-url", url],
        ),
    ] {
        let mut cmd = bin_with_root(&root);
        cmd.args(["-o", "json", "ownership", "import"]).args(&args);
        run_error_json_for(&mut cmd, "INVALIDINPUT", case);
    }
    let releases =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "releases"]));
    assert_eq!(
        releases.as_array().unwrap().len(),
        0,
        "a refused import wrote"
    );

    let imported = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "import",
        "--file",
        xlsx,
    ]));
    assert_eq!(imported["action"], "imported");
    assert!(
        imported["source_url"].is_null(),
        "imported first without a url, as the hand-built 2026-10-30 release was"
    );

    let import_with_url = |force: bool| {
        let mut cmd = bin_with_root(&root);
        cmd.args(["-o", "json", "ownership", "import", "--file", xlsx])
            .args(["--source-url", url]);
        if force {
            cmd.arg("--force");
        }
        run_success_json(&mut cmd)
    };
    let releases =
        || run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "releases"]));

    let skipped = import_with_url(false);
    assert_eq!(skipped["action"], "skipped_existing");
    assert!(
        skipped["source_url"].is_null(),
        "a skip reports the release as stored, not the url passed: {skipped}"
    );
    assert!(releases()[0]["source_url"].is_null());

    let reimported = import_with_url(true);
    assert_eq!(reimported["action"], "reimported");
    assert_eq!(reimported["source_url"], url);
    let releases = releases();
    assert_eq!(releases.as_array().unwrap().len(), 1);
    assert_eq!(releases[0]["source_url"], url);
    assert_eq!(releases[0]["as_of_date"], "2026-08-31");
    assert_eq!(releases[0]["row_count"].as_u64(), Some(17));

    assert_eq!(
        import_with_url(false)["source_url"],
        url,
        "skipped again, now with the stored url"
    );
}

/// IDX added a CONTROLLER_OR_AFFILIATE column to the register from October
/// 2026; it imports alongside an earlier 12-column month.
#[test]
fn ownership_import_file_xlsx_with_controller_column() {
    let root = test_env_dir("ownership-import-xlsx-controller");
    let db_path = root.join("ownership.db");
    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    for (name, bytes) in [
        (
            "peng-2026-08-00017-satu-persen.xlsx",
            &include_bytes!("../../idx-core/tests/fixtures/ksei_above1_20260831_excerpt.xlsx")[..],
        ),
        (
            "peng-2026-10-00029-satu-persen.xlsx",
            &include_bytes!("../../idx-core/tests/fixtures/ksei_above1_20261030_excerpt.xlsx")[..],
        ),
    ] {
        let path = root.join(name);
        fs::write(&path, bytes).expect("write xlsx fixture");
        run_success_json(bin_with_root(&root).args([
            "-o",
            "json",
            "ownership",
            "import",
            "--file",
            path.to_str().unwrap(),
        ]));
    }

    let ticker =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "ticker", "ZYRX"]));
    assert_eq!(ticker["ksei_as_of"], "2026-10-30");
    assert_eq!(ticker["holders"].as_array().unwrap().len(), 7);
    let releases =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "releases"]));
    assert_eq!(releases.as_array().unwrap().len(), 2);
    assert_eq!(releases[0]["as_of_date"], "2026-10-30");
    assert_eq!(releases[0]["row_count"].as_u64(), Some(11));
}

#[test]
fn ownership_import_file_rejects_above5_xlsx() {
    let root = test_env_dir("ownership-import-xlsx-above5");
    let db_path = root.join("ownership.db");
    let xlsx_path = root.join("peng-2026-09-23-00080-lima-persen.xlsx");
    fs::write(
        &xlsx_path,
        include_bytes!("../../idx-core/tests/fixtures/ksei_above5_20260923_excerpt.xlsx"),
    )
    .expect("write xlsx fixture");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["ownership", "import", "--file", xlsx_path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("above-1% holder register layout"));
}

#[test]
fn ownership_import_force_reimports_existing_release() {
    let root = test_env_dir("ownership-import-force");
    let db_path = root.join("ownership.db");
    let pdf_path = root.join("force.pdf");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_above1_stext_excerpt.xml"),
    );
    fs::write(&pdf_path, fake_pdf_bytes()).expect("write local pdf fixture");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .args(["ownership", "import", "--file", pdf_path.to_str().unwrap()])
        .assert()
        .success();

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .args([
            "ownership",
            "import",
            "--force",
            "--file",
            pdf_path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported 1 rows for 1 tickers"));

    let output = bin_with_root(&root)
        .args(["-o", "json", "ownership", "releases"])
        .output()
        .expect("ownership releases json output");
    assert!(output.status.success());
    let releases: Value = serde_json::from_slice(&output.stdout).expect("parse releases json");
    assert_eq!(releases.as_array().unwrap().len(), 1);
}

#[test]
fn ownership_import_url_rejects_legacy_above5_pdf_schema() {
    let root = test_env_dir("ownership-import-above5-unsupported");
    let data_home = root.join("data");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_above5_stext_excerpt.xml"),
    );
    let pdf_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let pdf_url = pdf_url(&pdf_base, "legacy-above5");

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .env("XDG_DATA_HOME", &data_home)
        .args(["ownership", "import", "--url", &pdf_url])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "legacy IDX `above5` ownership PDFs are not supported for import",
        ));
}

#[test]
fn ownership_import_url_rejects_legacy_investor_type_pdf_schema() {
    let root = test_env_dir("ownership-import-investor-type-unsupported");
    let data_home = root.join("data");
    let fake_mutool_dir = install_fake_mutool(
        &root,
        include_str!("../../idx-core/tests/fixtures/ksei_investor_type_stext_excerpt.xml"),
    );
    let pdf_base = spawn_single_response_server("application/pdf", fake_pdf_bytes());
    let pdf_url = pdf_url(&pdf_base, "legacy-investor-type");

    bin_with_root(&root)
        .env("PATH", prepend_path(&fake_mutool_dir))
        .env("XDG_DATA_HOME", &data_home)
        .args(["ownership", "import", "--url", &pdf_url])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "legacy IDX `investor-type` ownership PDFs are not supported for import",
        ));
}

#[test]
fn ownership_import_file_txt_archive_succeeds() {
    let root = test_env_dir("ownership-import-txt-archive");
    let db_path = root.join("ownership.db");
    let txt_path = root.join("Balancepos20260227.txt");
    fs::write(
        &txt_path,
        include_str!("../../idx-core/tests/fixtures/ksei_balancepos_20260227_excerpt.txt"),
    )
    .expect("write txt archive fixture");

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&root)
        .args(["ownership", "import", "--file", txt_path.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported 18 rows for 1 tickers"));

    bin_with_root(&root)
        .args(["ownership", "ticker", "AADI", "--source", "ksei"])
        .assert()
        .success()
        .stdout(predicate::str::contains("KSEI AGGREGATE LOCAL CP"))
        .stdout(predicate::str::contains("64.67%"));
}

#[test]
fn ownership_import_file_zip_archive_supports_releases_ticker_and_changes() {
    let root = test_env_dir("ownership-import-zip-archive");
    let db_path = root.join("ownership.db");
    let jan_zip = root.join("BalanceposEfek20260130.zip");
    let feb_zip = root.join("BalanceposEfek20260227.zip");

    write_zip_with_text(
        &jan_zip,
        "Balancepos20260130.txt",
        include_str!("../../idx-core/tests/fixtures/ksei_balancepos_20260130_excerpt.txt"),
    );
    write_zip_with_text(
        &feb_zip,
        "Balancepos20260227.txt",
        include_str!("../../idx-core/tests/fixtures/ksei_balancepos_20260227_excerpt.txt"),
    );

    bin_with_root(&root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            db_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    for (file, date) in [(&jan_zip, "2026-01-30"), (&feb_zip, "2026-02-27")] {
        let imported = run_success_json(bin_with_root(&root).args([
            "-o",
            "json",
            "ownership",
            "import",
            "--file",
            file.to_str().unwrap(),
        ]));
        assert_eq!(imported["inserted_rows"].as_u64(), Some(18));
        assert_eq!(imported["ticker_count"].as_u64(), Some(1));
        assert_eq!(imported["as_of_date"], date);
    }
    let releases =
        run_success_json(bin_with_root(&root).args(["-o", "json", "ownership", "releases"]));
    assert_eq!(releases.as_array().unwrap().len(), 2);
    assert_eq!(releases[0]["as_of_date"], "2026-02-27");
    assert_eq!(releases[1]["as_of_date"], "2026-01-30");
    let ticker = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "ticker",
        "AADI",
        "--source",
        "ksei",
    ]));
    let holders = ticker["holders"].as_array().expect("holders array");
    assert_eq!(ticker["ksei_as_of"].as_str(), Some("2026-02-27"));
    assert_eq!(holders.len(), 18);
    assert_eq!(ticker["concentration"]["top1_bps"].as_i64(), Some(6467));
    assert!(holders.iter().any(|row| {
        row["name"].as_str() == Some("KSEI AGGREGATE LOCAL CP")
            && row["percentage_bps"].as_i64() == Some(6467)
    }));
    assert!(!holders.iter().any(|row| {
        row["name"].as_str() == Some("KSEI AGGREGATE LOCAL CP")
            && row["percentage_bps"].as_i64() == Some(6481)
    }));

    let changes = run_success_json(bin_with_root(&root).args([
        "-o",
        "json",
        "ownership",
        "changes",
        "--from",
        "2026-01-30",
        "--to",
        "2026-02-27",
    ]));
    let local_cp = changes
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["ticker_code"] == "AADI" && row["entity_name"] == "KSEI AGGREGATE LOCAL CP")
        .unwrap();
    assert_eq!(local_cp["change_type"], "decreased");
    assert_eq!(local_cp["old_bps"].as_i64(), Some(6481));
    assert_eq!(local_cp["new_bps"].as_i64(), Some(6467));
    assert_eq!(local_cp["delta_bps"].as_i64(), Some(-14));

    let changes_for = |ticker: &str| {
        run_success_json(bin_with_root(&root).args([
            "-o",
            "json",
            "ownership",
            "changes",
            "--from",
            "2026-01-30",
            "--to",
            "2026-02-27",
            "--ticker",
            ticker,
        ]))
    };
    for ticker in ["AADI", "aadi", " aadi.jk "] {
        assert_eq!(changes_for(ticker), changes, "--ticker {ticker:?}");
    }
    let unknown = bin_with_root(&root)
        .args([
            "-o",
            "json",
            "ownership",
            "changes",
            "--from",
            "2026-01-30",
            "--to",
            "2026-02-27",
            "--ticker",
            "bbca",
        ])
        .output()
        .expect("run changes");
    assert_eq!(unknown.status.code(), Some(3), "{unknown:?}");
    run_error_json(
        bin_with_root(&root).args([
            "-o",
            "json",
            "ownership",
            "changes",
            "--from",
            "2026-01-30",
            "--to",
            "2026-02-27",
            "--ticker",
            "zzzz.jk",
        ]),
        "SYMBOLNOTFOUND",
    );
    Connection::open(&db_path)
        .expect("open ownership db")
        .execute("INSERT INTO tickers (code) VALUES ('BBCA')", [])
        .expect("a ticker from another import");
    assert_eq!(changes_for("BBCA"), serde_json::json!([]));
    bin_with_root(&root)
        .args([
            "ownership",
            "changes",
            "--from",
            "2026-01-30",
            "--to",
            "2026-02-27",
            "--ticker",
            "bbca",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "No changes found for BBCA between 2026-01-30 and 2026-02-27.",
        ));
}

#[test]
fn ownership_sync_downloads_snapshot_larger_than_ten_mib_over_http() {
    let publisher_root = test_env_dir("ownership-sync-large-publisher");
    let (source_db, manifest_path) = prepare_snapshot_fixture(&publisher_root);
    {
        let conn = Connection::open(&source_db).expect("open snapshot db");
        conn.execute_batch("CREATE TABLE test_padding (data BLOB)")
            .expect("create padding table");
        conn.execute(
            "INSERT INTO test_padding (data) VALUES (zeroblob(?1))",
            [11 * 1024 * 1024],
        )
        .expect("insert padding");
    }
    let snapshot_bytes = fs::read(&source_db).expect("read padded snapshot");
    assert!(
        snapshot_bytes.len() > 10 * 1024 * 1024,
        "past ureq's default 10 MiB body limit"
    );

    write_snapshot_manifest(&manifest_path, &source_db, None);
    let snapshot_url = spawn_single_response_server("application/octet-stream", snapshot_bytes);
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    manifest["snapshot"]["download_url"] = Value::String(format!("{snapshot_url}/snapshot.sqlite"));
    fs::write(&manifest_path, manifest.to_string()).expect("write http manifest");

    let sync_root = test_env_dir("ownership-sync-large-consumer");
    let target_db = sync_root.join("ownership.db");
    bin_with_root(&sync_root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            target_db.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin_with_root(&sync_root)
        .args([
            "ownership",
            "sync",
            "--manifest",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Installed ownership snapshot"));
}

#[test]
fn ownership_sync_rejects_body_larger_than_manifest_size() {
    let publisher_root = test_env_dir("ownership-sync-oversized-body");
    let (source_db, manifest_path) = prepare_snapshot_fixture(&publisher_root);
    write_snapshot_manifest(&manifest_path, &source_db, None);
    let mut body = fs::read(&source_db).expect("read snapshot");
    body.extend_from_slice(&[0u8; 4096]);
    let snapshot_url = spawn_single_response_server("application/octet-stream", body);
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    manifest["snapshot"]["download_url"] = Value::String(format!("{snapshot_url}/snapshot.sqlite"));
    fs::write(&manifest_path, manifest.to_string()).expect("write http manifest");

    let sync_root = test_env_dir("ownership-sync-oversized-body-consumer");
    bin_with_root(&sync_root)
        .args([
            "config",
            "set",
            "ownership.db_path",
            sync_root.join("ownership.db").to_str().unwrap(),
        ])
        .assert()
        .success();
    bin_with_root(&sync_root)
        .args([
            "ownership",
            "sync",
            "--manifest",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "larger than the manifest's size_bytes",
        ));
}

#[test]
fn ownership_sync_installs_snapshot_and_preserves_query_behavior() {
    let publisher_root = test_env_dir("ownership-sync-publisher");
    let (source_db, manifest_path) = prepare_snapshot_fixture(&publisher_root);
    let sync_root = test_env_dir("ownership-sync-consumer");
    let target_db = sync_root.join("ownership.db");
    run_success_stdout(bin_with_root(&sync_root).args([
        "config",
        "set",
        "ownership.db_path",
        target_db.to_str().unwrap(),
    ]));
    run_success_stdout(bin_with_root(&sync_root).args([
        "config",
        "set",
        "ownership.snapshot_manifest",
        manifest_path.to_str().unwrap(),
    ]));
    let queries = [
        vec!["-o", "json", "ownership", "releases"],
        vec![
            "-o",
            "json",
            "ownership",
            "ticker",
            "AADI",
            "--source",
            "ksei",
        ],
        vec![
            "-o",
            "json",
            "ownership",
            "changes",
            "--from",
            "2026-01-31",
            "--to",
            "2026-02-27",
        ],
    ];
    let expected: Vec<Value> = queries
        .iter()
        .map(|args| run_success_json(bin_with_root(&publisher_root).args(args)))
        .collect();
    assert_eq!(expected[0].as_array().unwrap().len(), 2);
    assert_eq!(expected[0][0]["as_of_date"], "2026-02-27");
    assert_eq!(expected[1]["ksei_as_of"], "2026-02-27");
    assert!(
        expected[1]["holders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "ADARO STRATEGIC INVESTMENTS"
                && row["percentage_bps"].as_i64() == Some(4110))
    );
    assert!(
        expected[2]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["ticker_code"] == "AADI"
                && row["change_type"] == "increased"
                && row["delta_bps"].as_i64() == Some(128))
    );
    for (force, action) in [
        (false, "installed"),
        (false, "no_change"),
        (true, "refreshed"),
    ] {
        let mut cmd = bin_with_root(&sync_root);
        cmd.args(["-o", "json", "ownership", "sync"]);
        if force {
            cmd.arg("--force");
        }
        let result = run_success_json(&mut cmd);
        assert_eq!(result["action"], action);
        assert_eq!(result["snapshot_version"], "2026-02-27");
        assert_eq!(result["release_count"].as_u64(), Some(2));
        for (args, expected) in queries.iter().zip(&expected) {
            assert_eq!(
                run_success_json(bin_with_root(&sync_root).args(args)),
                *expected
            );
        }
    }

    let bytes = fs::read(&target_db).unwrap();
    let backup_left_by_interrupted_pre_0_3_3_sync = sync_root.join(".ownership.db.sync-backup");
    let backup = &backup_left_by_interrupted_pre_0_3_3_sync;
    fs::rename(&target_db, backup).unwrap();
    let result =
        run_success_json(bin_with_root(&sync_root).args(["-o", "json", "ownership", "sync"]));
    assert_eq!(
        result["action"], "no_change",
        "the backup is restored before deciding and kept like any local database"
    );
    assert_eq!(fs::read(&target_db).unwrap(), bytes);
    assert!(!backup.exists());

    write_snapshot_manifest(
        &manifest_path,
        &source_db,
        Some("cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"),
    );
    fs::rename(&target_db, backup).unwrap();
    run_error_json(
        bin_with_root(&sync_root).args(["-o", "json", "ownership", "sync", "--force"]),
        "PARSEERROR",
    );
    assert_eq!(
        fs::read(&target_db).unwrap(),
        bytes,
        "the installed snapshot, restored from its backup, survives a failed download"
    );
    for (args, expected) in queries.iter().zip(&expected) {
        assert_eq!(
            run_success_json(bin_with_root(&sync_root).args(args)),
            *expected
        );
    }

    let invalid = b"not a SQLite database";
    let invalid_url = spawn_single_response_server("application/octet-stream", invalid.to_vec());
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["snapshot"]["download_url"] = invalid_url.into();
    manifest["snapshot"]["sqlite_sha256"] = sha256_hex(invalid).into();
    manifest["snapshot"]["size_bytes"] = invalid.len().into();
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    run_error_json(
        bin_with_root(&sync_root).args(["-o", "json", "ownership", "sync", "--force"]),
        "DATABASEERROR",
    );
    assert_eq!(
        fs::read(&target_db).unwrap(),
        bytes,
        "a matching checksum does not make an invalid download installable"
    );
    for (args, expected) in queries.iter().zip(&expected) {
        assert_eq!(
            run_success_json(bin_with_root(&sync_root).args(args)),
            *expected
        );
    }
}

#[test]
fn quiet_suppresses_non_essential_history_messages() {
    let root = test_env_dir("quiet-history-messages");
    let cache_home = root.join("cache");

    bin_with_root(&root)
        .env("XDG_CACHE_HOME", &cache_home)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_CACHE_QUOTE_TTL", "0")
        .args(["stocks", "technical", "BBCA"])
        .assert()
        .success();

    bin_with_root(&root)
        .env("XDG_CACHE_HOME", &cache_home)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_CACHE_QUOTE_TTL", "0")
        .env("IDX_MOCK_ERROR", "1")
        .args(["--quiet", "stocks", "technical", "BBCA"])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:").not())
        .stderr(predicate::str::contains("warning:").not());
}

#[test]
fn cache_namespace_isolated_by_provider() {
    let root = test_env_dir("provider-cache");
    let yahoo = run_success_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "yahoo")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "quote", "BBCA"]),
    );
    run_error_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--offline", "stocks", "quote", "BBCA"]),
        "CACHEMISS",
    );
    run_error_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .env("IDX_MOCK_ERROR", "1")
            .args(["-o", "json", "stocks", "quote", "BBCA"]),
        "PROVIDERUNAVAILABLE",
    );
    let msn = run_success_json(
        bin_with_root(&root)
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "quote", "BBCA"]),
    );
    assert_ne!(
        yahoo, msn,
        "provider-specific percentage values must remain distinct"
    );
    for (provider, expected) in [("yahoo", yahoo), ("msn", msn)] {
        assert_eq!(
            run_success_json(
                bin_with_root(&root)
                    .env("IDX_PROVIDER", provider)
                    .env("IDX_USE_MOCK_PROVIDER", "1")
                    .env("IDX_MOCK_ERROR", "1")
                    .args(["-o", "json", "--offline", "stocks", "quote", "BBCA"])
            ),
            expected
        );
    }
}

#[test]
fn invalid_symbol_returns_non_zero() {
    test_bin("invalid-symbol")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_ERROR", "1")
        .args(["stocks", "quote", "INVALID"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Error:"));
}

#[test]
fn invalid_provider_env_returns_non_zero() {
    test_bin("invalid-provider")
        .env("IDX_PROVIDER", "bogus")
        .args(["version"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid provider"));
}

#[test]
fn invalid_provider_env_honors_json_output() {
    run_error_json(
        test_bin("invalid-provider-json")
            .env("IDX_PROVIDER", "bogus")
            .args(["-o", "json", "version"]),
        "CONFIGERROR",
    );
}

#[test]
fn provider_flag_overrides_env() {
    let quotes = run_success_json(
        test_bin("provider-flag")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args([
                "-o",
                "json",
                "--provider",
                "stockbit",
                "stocks",
                "quote",
                "BBCA",
            ]),
    );
    assert_eq!(
        quotes[0]["market_status"], "close",
        "only stockbit reports the market's state"
    );
    assert_eq!(
        quotes[0]["market_cap"],
        Value::Null,
        "msn has a market cap, stockbit does not"
    );
}

#[test]
fn stockbit_login_stores_a_private_session_and_logout_removes_it() {
    let root = test_env_dir("stockbit-login");
    let cookie = fs::read_to_string(fixture_path(
        "stockbit_exodus_credential_storage_cookie_constructed.txt",
    ))
    .expect("cookie fixture");
    let session = root.join("config/idx/stockbit-session.json");

    let status = run_success_json(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stockbit", "login"])
            .write_stdin(cookie.clone()),
    );
    assert_eq!(status["logged_in"], true);
    assert_eq!(status["refresh"]["present"], true);
    let stored = fs::read_to_string(&session).expect("session file");
    assert!(stored.contains("\"refresh\""));
    assert!(
        !serde_json::to_string(&status).unwrap().contains("eyJ"),
        "status shows expiries, never a token"
    );
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&session).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let book = run_success_json(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "orderbook", "BBCA"]),
    );
    assert_eq!(book["offers"][0]["shares"], 264_462_500);

    let out = run_success_json(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stockbit", "logout"]),
    );
    assert_eq!(out["removed"], true);
    assert!(!session.exists());
    run_error_json_for(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "--no-cache", "stocks", "orderbook", "BBCA"]),
        "AUTHERROR",
        "--no-cache, since the book fetched above is still cached for a few seconds",
    );

    run_error_json_for(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stockbit", "login"])
            .write_stdin("not a token"),
        "INVALIDINPUT",
        "anything that is not a session is refused",
    );
    assert!(!session.exists(), "a refused login stores nothing");
}

/// A session file Stockbit no longer accepts does not break `auto` history:
/// it falls back to Yahoo with a warning. An explicit Stockbit choice fails.
#[test]
fn auto_history_falls_back_to_yahoo_when_the_session_is_refused() {
    for args in [
        &["stocks", "history", "BBCA", "--period", "1mo"][..],
        &["stocks", "technical", "BBCA"][..],
    ] {
        let root = test_env_dir(&format!("stockbit-refused-{}", args[1]));
        let output = mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .env("IDX_MOCK_STOCKBIT_STATUS", "401")
            .args(["-o", "json", "--provider", "stockbit"])
            .args(args)
            .output()
            .expect("run history");
        assert!(output.status.success(), "{args:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("falls back to yahoo"), "{stderr}");
        serde_json::from_slice::<Value>(&output.stdout).expect("JSON on stdout");
        let _ = fs::remove_dir_all(root);
    }
    let root = test_env_dir("stockbit-refused-explicit");
    run_error_json(
        mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .env("IDX_MOCK_STOCKBIT_STATUS", "401")
            .args([
                "-o",
                "json",
                "--provider",
                "stockbit",
                "stocks",
                "history",
                "BBCA",
            ])
            .args(["--period", "1mo", "--history-provider", "stockbit"]),
        "AUTHERROR",
    );
    let _ = fs::remove_dir_all(root);
}

/// Stockbit answers an unknown code with an empty list; idx says the symbol
/// is not found, and keeps the empty list for a stock with nothing to show.
#[test]
fn movements_of_an_unknown_symbol_are_not_an_empty_list() {
    let root = test_env_dir("movements-unknown");
    run_error_json(
        mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .args(["-o", "json", "ownership", "movements", "ZZZZ"]),
        "SYMBOLNOTFOUND",
    );
    let none = run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .args(["-o", "json", "ownership", "movements", "BBCA"])
            .args(["--from", "2031-01-01"]),
    );
    assert_eq!(none["movements"].as_array().unwrap().len(), 0);
    let _ = fs::remove_dir_all(root);
}

/// A page after the first that fails keeps the rows read before it, says
/// why, and is not cached; a query's pages are cached as one answer.
#[test]
fn movements_keep_the_pages_read_when_a_later_one_fails() {
    let root = test_env_dir("movements-partial");
    let run = |fail_page: Option<&str>| {
        let mut cmd = mock_bin_with_root(&root);
        cmd.env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .args(["-o", "json", "ownership", "movements", "--pages", "2"]);
        if let Some(page) = fail_page {
            cmd.env("IDX_MOCK_MOVEMENTS_FAIL_PAGE", page);
        }
        run_success_json(&mut cmd)
    };
    let partial = run(Some("2"));
    assert_eq!(partial["movements"].as_array().unwrap().len(), 8);
    assert_eq!(partial["more"], true);
    assert!(partial["incomplete"].is_string(), "{partial}");
    let full = run(None);
    assert_eq!(
        full["movements"].as_array().unwrap().len(),
        14,
        "the partial answer is not cached, so the next run reads both pages"
    );
    assert!(full.get("incomplete").is_none());
    assert_eq!(
        run(Some("2")),
        full,
        "the pages are cached as one answer, so a failing page 2 changes nothing"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_stockbit_login_takes_a_copied_curl_and_stores_only_the_two_tokens() {
    let root = test_env_dir("stockbit-login-curl");
    let session = root.join("config/idx/stockbit-session.json");
    let curl = format!(
        "curl 'https://exodus.api.stockbit.com/auth/v1/session' \\\n  \
         -H 'accept: application/json' \\\n  \
         -b '_ga=GA1.1.visitor; player-id=device-secret; \
         sb_social_access_token={STOCKBIT_TOKEN_EXPIRED_IN_2001}; \
         sb_social_refresh_token={FAKE_STOCKBIT_TOKEN}; isLoggedIn=true' \\\n  \
         -H 'origin: https://stockbit.com'\n"
    );
    let status = run_success_json(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stockbit", "login"])
            .write_stdin(curl),
    );
    assert_eq!(status["logged_in"], true);
    let stored: Value =
        serde_json::from_str(&fs::read_to_string(&session).expect("session file")).unwrap();
    assert_eq!(
        stored,
        serde_json::json!({
            "access": STOCKBIT_TOKEN_EXPIRED_IN_2001,
            "refresh": FAKE_STOCKBIT_TOKEN,
        }),
        "only the two tokens are stored, never the other cookies"
    );

    let cookie_only_store = "%7B%22state%22%3A%7B%22user%22%3A%7B%22id%22%3A1%2C%22username%22%3A%22someone%22%7D%7D%2C%22version%22%3A0%7D";
    let err = run_error_json_for(
        bin_with_root(&root)
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stockbit", "login"])
            .write_stdin(cookie_only_store),
        "INVALIDINPUT",
        "a cookie-only account's credentialStorage holds no tokens",
    );
    let message = err["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("exodus.api.stockbit.com") && !message.contains("someone"),
        "{message}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&fs::read_to_string(&session).unwrap()).unwrap(),
        stored,
        "a refused paste leaves the stored session"
    );
    let _ = fs::remove_dir_all(root);
}

/// A test session, signed by nobody, that expires in 2100.
const FAKE_STOCKBIT_TOKEN: &str = "eyJhbGciOiJub25lIn0.eyJleHAiOiA0MTAyNDQ0ODAwLCAibm90ZSI6ICJ0ZXN0IHRva2VuLCBzaWduZWQgYnkgbm9ib2R5In0.c2ln";

const STOCKBIT_TOKEN_EXPIRED_IN_2001: &str =
    "eyJhbGciOiJub25lIn0.eyJleHAiOiAxMDAwMDAwMDAwLCAibm90ZSI6ICJleHBpcmVkIHRlc3QgdG9rZW4ifQ.c2ln";

#[test]
fn stockbit_status_is_logged_out_once_every_token_has_expired() {
    let root = test_env_dir("stockbit-status-expired");
    let status = |access: &str, refresh: &str| {
        run_success_json(
            bin_with_root(&root)
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .env("IDX_STOCKBIT_ACCESS_TOKEN", access)
                .env("IDX_STOCKBIT_REFRESH_TOKEN", refresh)
                .args(["-o", "json", "stockbit", "status"]),
        )
    };

    let expired = status(
        STOCKBIT_TOKEN_EXPIRED_IN_2001,
        STOCKBIT_TOKEN_EXPIRED_IN_2001,
    );
    assert_eq!(expired["logged_in"], false, "{expired}");
    assert_eq!(expired["expired"], true, "{expired}");
    assert_eq!(expired["refresh"]["present"], true, "{expired}");
    assert!(expired["refresh"]["expires_in_secs"].as_i64().unwrap() < 0);

    let refreshable = status(STOCKBIT_TOKEN_EXPIRED_IN_2001, FAKE_STOCKBIT_TOKEN);
    assert_eq!(
        refreshable["logged_in"], true,
        "a live refresh token renews an expired access token: {refreshable}"
    );
    assert!(refreshable.get("expired").is_none(), "{refreshable}");

    let table = bin_with_root(&root)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_STOCKBIT_REFRESH_TOKEN", STOCKBIT_TOKEN_EXPIRED_IN_2001)
        .args(["stockbit", "status"])
        .output()
        .expect("run status");
    assert!(table.status.success());
    let table = String::from_utf8(table.stdout).unwrap();
    assert!(
        table.contains("logged in:     no (session expired)")
            && table.contains("idx stockbit login"),
        "{table}"
    );

    let output = bin_with_root(&root)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["-o", "json", "--no-cache", "stocks", "orderbook", "BBCA"])
        .output()
        .expect("run orderbook");
    let error: Value = serde_json::from_slice(&output.stderr).expect("JSON error");
    assert_eq!(error["code"], "AUTHERROR");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("run `idx stockbit login`"),
        "the CLI names its own login command: {error}"
    );
    let _ = fs::remove_dir_all(root);
}

/// An agent on a headless box gets told how to log in, not "nothing pasted".
#[test]
fn stockbit_login_with_empty_stdin_says_how_to_log_in() {
    let root = test_env_dir("stockbit-login-empty");
    let output = bin_with_root(&root)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["-o", "json", "stockbit", "login"])
        .output()
        .expect("run login");
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stderr).expect("JSON error");
    assert_eq!(error["code"], "INVALIDINPUT");
    let message = error["message"].as_str().unwrap();
    for hint in ["idx stockbit login", "IDX_STOCKBIT_REFRESH_TOKEN"] {
        assert!(message.contains(hint), "{message}");
    }
}

#[test]
fn invalid_quote_ttl_env_returns_non_zero() {
    test_bin("invalid-quote-ttl")
        .env("IDX_CACHE_QUOTE_TTL", "bogus")
        .args(["version"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "invalid IDX_CACHE_QUOTE_TTL value",
        ));
}

#[test]
fn invalid_fundamental_ttl_env_honors_json_output() {
    run_error_json(
        test_bin("invalid-fundamental-ttl-json")
            .env("IDX_CACHE_FUNDAMENTAL_TTL", "bogus")
            .args(["-o", "json", "version"]),
        "CONFIGERROR",
    );
}

#[test]
fn offline_and_no_cache_flags_are_rejected() {
    run_error_json(
        test_bin("offline-no-cache").args([
            "-o",
            "json",
            "--offline",
            "--no-cache",
            "stocks",
            "quote",
            "BBCA",
        ]),
        "INVALIDINPUT",
    );
}

#[test]
fn argument_errors_follow_the_output_format_clap_resolves() {
    for (case, args) in [
        (
            "the last -o wins at any subcommand level, as on success",
            &["-o", "table", "config", "-o", "json", "get"][..],
        ),
        (
            "-o may sit in a flag cluster, as on success",
            &["-qojson", "config", "get"][..],
        ),
    ] {
        run_error_json_for(
            test_bin("argument-error-json").args(args),
            "INVALIDINPUT",
            case,
        );
    }
    run_error_json_for(
        test_bin("argument-error-json")
            .env("IDX_OUTPUT", "table")
            .args(["config", "get", "--bogus", "-o", "json"]),
        "INVALIDINPUT",
        "an -o after an unknown argument still counts, over IDX_OUTPUT too",
    );
    for (case, args) in [
        (
            "an -o before an unknown argument counts when --help follows",
            &["-o", "json", "config", "get", "--bogus", "--help"][..],
        ),
        (
            "an -o before an unknown argument counts when --version follows",
            &["-o", "json", "--bogus", "--version"][..],
        ),
    ] {
        run_error_json_for(
            test_bin("argument-error-json")
                .env("IDX_OUTPUT", "table")
                .args(args),
            "INVALIDINPUT",
            case,
        );
    }
    test_bin("argument-error-table")
        .env("IDX_OUTPUT", "json")
        .args(["-o", "table", "config", "get", "--bogus", "--help"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::starts_with("error: "));
    test_bin("argument-error-table")
        .args(["config", "get", "--bogus", "-o", "table"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::starts_with("error: "));
    for args in [
        &["-o", "json", "config", "-o", "table", "get"][..],
        &["-qotable", "config", "get"][..],
    ] {
        test_bin("argument-error-table")
            .args(args)
            .assert()
            .failure()
            .stdout("")
            .stderr(predicate::str::starts_with("error: "));
    }
}

#[test]
fn msn_screen_rejects_invalid_filter() {
    test_bin("msn-screen-invalid-filter")
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["stocks", "screen", "--filter", "bogus"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid screener filter"));
}

#[test]
fn msn_screen_covers_idx_only_and_takes_no_region() {
    run_error_json(
        test_bin("msn-screen-no-region-json")
            .env("IDX_PROVIDER", "msn")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "screen", "--region", "us"]),
        "INVALIDINPUT",
    );
}

#[test]
fn verbose_history_surfaces_yahoo_dropped_row_diagnostics() {
    let history_fixture = fixture_path("chart_bbca_with_gap.json");

    test_bin("verbose-history-diagnostics")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_YAHOO_HISTORY_FIXTURE", &history_fixture)
        .args(["-v", "stocks", "history", "BBCA", "--period", "3mo"])
        .assert()
        .success()
        .stderr(predicate::str::contains("dropped 1 OHLC row(s)"));
}

#[test]
fn yahoo_provider_rejects_msn_only_stock_commands() {
    let cases = [
        (
            "yahoo-profile-unsupported",
            vec!["stocks", "profile", "BBCA"],
        ),
        (
            "yahoo-financials-unsupported",
            vec!["stocks", "financials", "BBCA"],
        ),
        (
            "yahoo-earnings-unsupported",
            vec!["stocks", "earnings", "BBCA"],
        ),
        (
            "yahoo-sentiment-unsupported",
            vec!["stocks", "sentiment", "BBCA"],
        ),
        (
            "yahoo-insights-unsupported",
            vec!["stocks", "insights", "BBCA"],
        ),
        ("yahoo-news-unsupported", vec!["stocks", "news", "BBCA"]),
        ("yahoo-screen-unsupported", vec!["stocks", "screen"]),
    ];

    for (name, args) in cases {
        run_error_json(
            test_bin(name)
                .env("IDX_PROVIDER", "yahoo")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json"])
                .args(args),
            "UNSUPPORTED",
        );
    }
}

#[test]
fn company_data_commands_report_an_index_as_unsupported() {
    for (command, what) in [
        ("profile", "profiles"),
        ("financials", "financial statements"),
        ("earnings", "earnings"),
        ("sentiment", "sentiment"),
        ("insights", "insights"),
        ("news", "news"),
    ] {
        for (symbol, resolved) in [("IHSG", "^JKSE"), ("^JKSE", "^JKSE"), ("LQ45", "^JKLQ45")] {
            let case = format!("stocks {command} {symbol}");
            let error = run_error_json_for(
                test_bin(&format!("index-{command}-unsupported"))
                    .env("IDX_USE_MOCK_PROVIDER", "1")
                    .args(["-o", "json", "stocks", command, symbol]),
                "UNSUPPORTED",
                &case,
            );
            assert_eq!(
                error["message"],
                format!("unsupported: {resolved}: indices do not have {what}"),
                "{case}"
            );
        }
    }
}

#[test]
fn industry_only_msn_mock_fundamentals_are_rejected_for_analysis_commands() {
    let fixture = fixture_path("msn_keyratios_industry_only.json");
    let fixture_str = fixture
        .to_str()
        .expect("fixture path should be valid unicode")
        .to_string();
    let cases = [
        ("growth-industry-only", vec!["stocks", "growth", "BBCA"]),
        (
            "valuation-industry-only",
            vec!["stocks", "valuation", "BBCA"],
        ),
        ("risk-industry-only", vec!["stocks", "risk", "BBCA"]),
        (
            "fundamental-industry-only",
            vec!["stocks", "fundamental", "BBCA"],
        ),
        (
            "compare-industry-only",
            vec!["stocks", "compare", "BBCA,BBRI"],
        ),
    ];

    for (name, args) in cases {
        run_error_json(
            test_bin(name)
                .env("IDX_PROVIDER", "msn")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .env("IDX_MOCK_MSN_KEYRATIOS_FIXTURE", &fixture_str)
                .args(["-o", "json"])
                .args(args),
            "PARSEERROR",
        );
    }
}

fn write_large_screener_fixture(root: &Path, count: Option<usize>) -> PathBuf {
    let quotes: Vec<_> = (0..503)
        .map(|i| {
            serde_json::json!({
                "symbol": format!("S{i:04}"),
                "price": 1000,
                "pricePreviousClose": 900,
                "priceChangePercent": ((i + 2) % 503) as i64 - 251,
                "accumulatedVolume": 1000 + (i + 1) % 503,
                "marketCap": 1000000 - (i + 1) % 503,
                "timeLastTraded": "2026-01-02T09:00:00Z"
            })
        })
        .collect();
    let mut raw = serde_json::json!({ "quote": quotes });
    if let Some(count) = count {
        raw["count"] = serde_json::json!(count);
    }
    let path = root.join("screener.json");
    fs::write(
        &path,
        serde_json::to_vec(&raw).expect("JSON value serializes"),
    )
    .expect("write the fixture");
    path
}

fn screener_fixture_command(root: &Path, fixture: &Path, filter: &str, limit: usize) -> Command {
    let mut cmd = bin_with_root(root);
    cmd.env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_MSN_SCREENER_FIXTURE", fixture)
        .args([
            "-o", "json", "stocks", "screen", "--filter", filter, "--limit",
        ])
        .arg(limit.to_string());
    cmd
}

fn screener_symbols(value: &serde_json::Value) -> Vec<&str> {
    value
        .as_array()
        .expect("screen array")
        .iter()
        .map(|quote| quote["symbol"].as_str().expect("normalized symbol"))
        .collect()
}

#[test]
fn msn_screen_ranks_complete_candidates_and_caches_before_limit() {
    let cases: [(&str, Vec<usize>); 4] = [
        (
            "top-performers",
            (0..=500).rev().chain([502, 501]).collect(),
        ),
        (
            "worst-performers",
            [501, 502].into_iter().chain(0..=500).collect(),
        ),
        ("high-volume", (0..=501).rev().chain([502]).collect()),
        ("large-cap", [502].into_iter().chain(0..=501).collect()),
    ];
    for (filter, indices) in cases {
        let root = test_env_dir(&format!("screen-complete-{filter}"));
        let fixture = write_large_screener_fixture(&root, Some(503));
        let expected: Vec<_> = indices.iter().map(|i| format!("S{i:04}.JK")).collect();
        let small = run_success_json(&mut screener_fixture_command(&root, &fixture, filter, 3));
        assert_eq!(screener_symbols(&small), expected[..3], "{filter}");
        assert_eq!(small[0]["price"], 1000);
        assert_eq!(small[0]["change"], 100);
        fs::remove_file(&fixture).unwrap();
        let mut full_cmd = screener_fixture_command(&root, &fixture, filter, 600);
        full_cmd.env("IDX_MOCK_ERROR", "1").arg("--offline");
        let full = run_success_json(&mut full_cmd);
        assert_eq!(
            screener_symbols(&full),
            expected,
            "{filter}: the tiny first request cached all candidates, including beyond row 500"
        );
        let rows = full.as_array().unwrap();
        for limit in [1, 3, 17, 500, 503, 600] {
            let mut cmd = screener_fixture_command(&root, &fixture, filter, limit);
            cmd.env("IDX_MOCK_ERROR", "1").arg("--offline");
            let offline = run_success_json(&mut cmd);
            assert_eq!(
                offline.as_array().unwrap(),
                &rows[..limit.min(503)],
                "{filter}: {limit}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn yahoo_history_outside_idx_keeps_the_cents() {
    let history_fixture = fixture_path("chart_d05_si_5d.json");
    let output = test_bin("yahoo-history-sgd")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_YAHOO_HISTORY_FIXTURE", &history_fixture)
        .args([
            "-o", "json", "stocks", "history", "D05.SI", "--period", "5d",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let bars: Value = serde_json::from_slice(&output.stdout).unwrap();
    let closes: Vec<f64> = bars
        .as_array()
        .unwrap()
        .iter()
        .map(|bar| bar["close"].as_f64().unwrap())
        .collect();
    assert_eq!(closes, [66.2, 66.6, 66.55, 66.65, 67.01]);
}

#[test]
fn stockbit_index_codes_quote_and_chart_the_index_to_two_decimals() {
    for alias in ["IHSG", "^JKSE"] {
        let quotes = run_success_json(
            test_bin("index-quote")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "stocks", "quote", alias]),
        );
        let quote = &quotes[0];
        assert_eq!(quote["symbol"], "^JKSE", "{alias}");
        assert_eq!(quote["price"].as_f64(), Some(5387.24), "{alias}");
        assert_eq!(quote["prev_close"].as_f64(), Some(5413.11), "{alias}");
        assert_eq!(quote["change"].as_f64(), Some(-25.87), "{alias}");
        assert_eq!(quote["change_pct"].as_f64(), Some(-0.478), "{alias}");

        let bars = run_success_json(
            test_bin("index-history")
                .env("IDX_USE_MOCK_PROVIDER", "1")
                .args(["-o", "json", "stocks", "history", alias, "--period", "5d"]),
        );
        let closes: Vec<f64> = bars
            .as_array()
            .unwrap()
            .iter()
            .map(|bar| bar["close"].as_f64().unwrap())
            .collect();
        assert_eq!(
            closes,
            [5394.3, 5476.18, 5434.58, 5413.14, 5390.81],
            "{alias}"
        );
    }

    let day = run_success_json(
        test_bin("index-intraday")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "intraday", "IHSG"]),
    );
    assert_eq!(day["quote"]["symbol"], "^JKSE");
    assert_eq!(day["quote"]["price"].as_f64(), Some(5387.9));

    let halted = run_success_json(
        test_bin("intraday-suspended")
            .env("IDX_USE_MOCK_PROVIDER", "1")
            .args(["-o", "json", "stocks", "intraday", "MABA"]),
    );
    assert_eq!(
        halted["quote"]["session_note"],
        "Stockbit lists the stock as suspended"
    );
    assert!(halted["quote"]["as_of"].is_null());
    assert!(halted["points"].as_array().unwrap().is_empty());
    assert_eq!(
        halted["quote"]["behind_session"], true,
        "issue #107: a suspended stock with no last-trade time was reported current"
    );
}

#[test]
fn msn_large_cap_and_high_volume_rank_every_listed_stock() {
    let root = test_env_dir("screen-every-listed-stock");
    let fixture = fixture_path("msn_screener_id_universe.json");
    for (filter, expected) in [
        (
            "large-cap",
            ["BBCA.JK", "BBRI.JK", "BREN.JK", "BMRI.JK", "BYAN.JK"],
        ),
        (
            "high-volume",
            ["BUMI.JK", "GOTO.JK", "BRMS.JK", "DEWA.JK", "KOTA.JK"],
        ),
    ] {
        let rows = run_success_json(&mut screener_fixture_command(&root, &fixture, filter, 5));
        assert_eq!(
            screener_symbols(&rows),
            expected,
            "{filter} ranks the whole market, not the top-performers list"
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn msn_screen_with_no_matching_stocks_is_an_empty_result() {
    let root = test_env_dir("screen-empty-list");
    let fixture = fixture_path("msn_screener_id_lowpe.json");
    let output = screener_fixture_command(&root, &fixture, "low-pe", 50)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("MSN's low-pe list currently has no IDX entries"),
        "{output:?}"
    );
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows, serde_json::json!([]));

    let mut table = bin_with_root(&root);
    table
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_MSN_SCREENER_FIXTURE", &fixture)
        .args(["-o", "table", "stocks", "screen", "--filter", "low-pe"]);
    assert_eq!(
        run_success_stdout(&mut table).trim(),
        "No stocks matched this screen."
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn msn_week52_screens_return_only_stocks_at_that_end_of_their_range() {
    let root = test_env_dir("screen-week52");
    let fixture = fixture_path("msn_screener_id_universe.json");
    let positions = |rows: &Value| -> Vec<f64> {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["week52_position"].as_f64().unwrap())
            .collect()
    };

    let high = run_success_json(&mut screener_fixture_command(
        &root, &fixture, "52w-high", 50,
    ));
    let mut symbols = screener_symbols(&high);
    symbols.sort_unstable();
    assert_eq!(
        symbols,
        [
            "AYAM.JK", "BDMN.JK", "BIKE.JK", "IBST.JK", "IDEA.JK", "TRUK.JK"
        ],
        "every listed stock within 5% of its 52-week high, and no other"
    );
    assert!(positions(&high).iter().all(|p| *p >= 0.95), "{high}");

    let low = run_success_json(&mut screener_fixture_command(
        &root, &fixture, "52w-low", 50,
    ));
    let low_positions = positions(&low);
    assert!(!low_positions.is_empty());
    assert!(low_positions.iter().all(|p| *p <= 0.05), "{low}");
    assert!(screener_symbols(&low).contains(&"FILM.JK"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn msn_high_dividend_ranks_by_trailing_dividend_yield() {
    let root = test_env_dir("screen-high-dividend");
    let fixture = fixture_path("msn_screener_id_highdividend.json");
    let rows = run_success_json(&mut screener_fixture_command(
        &root,
        &fixture,
        "high-dividend",
        3,
    ));
    assert_eq!(screener_symbols(&rows), ["PSAB.JK", "DMAS.JK", "ASGR.JK"]);
    let yields: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["dividend_yield_pct"].as_f64().unwrap())
        .collect();
    assert_eq!(yields, [36.6282, 27.0833, 21.7094]);

    let mut table = bin_with_root(&root);
    table
        .env("IDX_PROVIDER", "msn")
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .env("IDX_MOCK_MSN_SCREENER_FIXTURE", &fixture)
        .args([
            "-o",
            "table",
            "stocks",
            "screen",
            "--filter",
            "high-dividend",
            "--limit",
            "1",
        ]);
    let table = run_success_stdout(&mut table);
    assert!(table.contains("DIV YIELD"), "{table}");
    assert!(table.contains("36.63%"), "{table}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn msn_screen_flags_idx_rows_behind_the_session() {
    let root = test_env_dir("screen-behind-session");
    let fixture = write_large_screener_fixture(&root, Some(503));
    let behind = |rows: &serde_json::Value| -> Vec<bool> {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["behind_session"].as_bool().unwrap())
            .collect()
    };
    let fresh = run_success_json(&mut screener_fixture_command(
        &root,
        &fixture,
        "top-performers",
        3,
    ));
    assert_eq!(
        behind(&fresh),
        [true; 3],
        "every fixture row last traded on 2026-01-02, long before any session now"
    );
    let mut offline = screener_fixture_command(&root, &fixture, "top-performers", 3);
    offline.env("IDX_MOCK_ERROR", "1").arg("--offline");
    assert_eq!(behind(&run_success_json(&mut offline)), [true; 3]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn quote_read_from_a_0_3_3_cache_entry_is_behind_the_session() {
    for (symbol, file, behind) in [
        ("BBCA", "BBCA.JK.json", true),
        ("AAPL.US", "AAPL.US.json", false),
    ] {
        let root = test_env_dir(&format!("quote-behind-session-{symbol}"));
        let mut warm = mock_bin_with_root(&root);
        run_success_json(warm.args(["-o", "json", "stocks", "quote", symbol]));
        let entry = fs::read_dir(root.join("cache"))
            .unwrap()
            .flat_map(|dir| fs::read_dir(dir.unwrap().path()).unwrap())
            .flat_map(|bucket| fs::read_dir(bucket.unwrap().path()).unwrap())
            .map(|file| file.unwrap().path())
            .find(|path| path.ends_with(file))
            .expect("cached quote");
        let mut cached_as_0_3_3_wrote_it: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&entry).unwrap()).unwrap();
        let data = cached_as_0_3_3_wrote_it["data"].as_object_mut().unwrap();
        data.remove("behind_session")
            .expect("field is cached unmarked");
        let last_traded_long_ago = "2026-01-02T16:15:00+07:00";
        data.insert("as_of".into(), last_traded_long_ago.into());
        fs::write(&entry, cached_as_0_3_3_wrote_it.to_string()).unwrap();
        let mut offline = mock_bin_with_root(&root);
        let quotes =
            run_success_json(offline.args(["--offline", "-o", "json", "stocks", "quote", symbol]));
        assert_eq!(
            quotes[0]["behind_session"], behind,
            "{symbol}: idx's session rule says nothing about other exchanges"
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn msn_screen_rejects_invalid_totals_without_populating_cache() {
    for (name, count) in [("missing", None), ("incomplete", Some(504))] {
        let root = test_env_dir(&format!("screen-total-{name}"));
        let fixture = write_large_screener_fixture(&root, count);
        run_error_json(
            &mut screener_fixture_command(&root, &fixture, "top-performers", 3),
            "PARSEERROR",
        );
        let mut offline = screener_fixture_command(&root, &fixture, "top-performers", 3);
        run_error_json(offline.arg("--offline"), "CACHEMISS");
        write_large_screener_fixture(&root, Some(503));
        let recovered = run_success_json(&mut screener_fixture_command(
            &root,
            &fixture,
            "top-performers",
            600,
        ));
        let expected: Vec<_> = (0..=500)
            .rev()
            .chain([502, 501])
            .map(|i| format!("S{i:04}.JK"))
            .collect();
        assert_eq!(screener_symbols(&recovered), expected);
        fs::remove_dir_all(root).unwrap();
    }
}

/// A command on the fixture-backed mock provider, never the network.
fn mock_bin(name: &str) -> Command {
    let mut cmd = test_bin(name);
    cmd.env("IDX_USE_MOCK_PROVIDER", "1");
    cmd
}

fn mock_bin_with_root(root: &Path) -> Command {
    let mut cmd = bin_with_root(root);
    cmd.env("IDX_USE_MOCK_PROVIDER", "1");
    cmd
}

#[test]
fn broker_summary_json_names_brokers_and_keeps_source_totals() {
    let summary = run_success_json(mock_bin("broker-json").args([
        "-o",
        "json",
        "stocks",
        "broker",
        "bbca",
        "--date",
        "2026-10-16",
    ]));
    assert_eq!(summary["symbol"], "BBCA.JK");
    assert_eq!(
        (summary["from"].as_str(), summary["to"].as_str()),
        (Some("2026-10-16"), Some("2026-10-16"))
    );
    assert_eq!(summary["buyers"].as_array().unwrap().len(), 10);
    let top = &summary["buyers"][0];
    assert_eq!(top["code"], "MG");
    assert_eq!(top["name"], "SEMESTA INDOVEST SEKURITAS");
    assert_eq!(top["kind"], "local");
    assert_eq!(top["lots"], 1_600_000);
    assert_eq!(top["value"], 841_200_000_000_i64);
    assert_eq!(top["average_price"], 5_191);
    assert_eq!(summary["sellers"][0]["kind"], "state_owned");
    assert_eq!(summary["total_value"], 6_600_000_000_000_i64);
    assert_eq!(summary["foreign_net_value"], -2_300_000_000_000_i64);
    assert_eq!(summary["rounded"], true);

    let filtered = run_success_json(mock_bin("broker-filtered").args([
        "-o",
        "json",
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
        "--board",
        "regular",
    ]));
    assert_eq!(filtered["investor"], "foreign");
    assert_eq!(filtered["board"], "regular");
    assert_eq!(filtered["buyers"][0]["code"], "KZ");
    for field in [
        "total_value",
        "total_lots",
        "average_price",
        "sell_value",
        "foreign_net_value",
    ] {
        assert!(
            filtered[field].is_null(),
            "{field}: a filtered summary leaves out what the source does not filter: {filtered}"
        );
    }
    assert_eq!(filtered["buy_value"], 1_600_000_000_000_i64);
    let table = run_success_stdout(mock_bin("broker-filtered-table").args([
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
        "--board",
        "regular",
    ]));
    assert!(!table.contains("Total "), "{table}");
    assert!(
        table.contains("Foreign investors bought 1.6T IDR on the regular board"),
        "{table}"
    );

    let foreign = run_success_json(mock_bin("broker-foreign").args([
        "-o",
        "json",
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
    ]));
    assert!(foreign["total_value"].is_null());
    assert_eq!(foreign["buy_value"], 1_700_000_000_000_i64);
    assert_eq!(
        foreign["sell_value"], 4_000_000_000_000_i64,
        "on all boards, the foreign net gives foreign selling"
    );
    assert_eq!(foreign["foreign_net_value"], -2_300_000_000_000_i64);
}

#[test]
fn broker_summary_without_dates_finds_the_latest_session_offline() {
    let root = test_env_dir("broker-latest");
    run_success_json(mock_bin_with_root(&root).args([
        "-o",
        "json",
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-16",
    ]));
    let latest = run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_MOCK_TODAY", "2026-10-19")
            .args(["-o", "json", "--offline", "stocks", "broker", "BBCA"]),
    );
    assert_eq!(
        latest["from"], "2026-10-16",
        "monday is not cached and the weekend is skipped, so offline lands on friday"
    );
    assert_eq!(latest["buyers"][0]["code"], "MG");
    run_error_json(
        mock_bin_with_root(&root)
            .env("IDX_MOCK_TODAY", "2026-10-19")
            .args(["-o", "json", "--offline", "stocks", "broker", "BBRI"]),
        "CACHEMISS",
    );
}

#[test]
fn broker_summary_session_without_trades_is_empty_not_an_error() {
    let summary = run_success_json(mock_bin("broker-empty").args([
        "-o",
        "json",
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-17",
    ]));
    assert_eq!(summary["buyers"], serde_json::json!([]));
    assert_eq!(summary["total_value"], 0);
    assert!(summary["average_price"].is_null());

    let table = run_success_stdout(mock_bin("broker-empty-table").args([
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-17",
    ]));
    assert!(table.contains("No trades."), "{table}");
}

#[test]
fn broker_summary_errors_follow_the_output_contract() {
    for (args, code) in [
        (vec!["ZZZZ", "--date", "2026-10-16"], "SYMBOLNOTFOUND"),
        (vec!["BBCA.US", "--date", "2026-10-16"], "UNSUPPORTED"),
        (vec!["BBCA", "--date", "16/10/2026"], "INVALIDINPUT"),
        (
            vec!["BBCA", "--from", "2026-10-16", "--to", "2026-10-12"],
            "INVALIDINPUT",
        ),
        (vec!["BBCA", "--to", "2026-10-16"], "INVALIDINPUT"),
        (
            vec!["BBCA", "--date", "2026-10-16", "--from", "2026-10-12"],
            "INVALIDINPUT",
        ),
        (vec!["BBCA", "--date", "2999-01-01"], "INVALIDINPUT"),
    ] {
        let mut cmd = mock_bin("broker-errors");
        cmd.args(["-o", "json", "stocks", "broker"]).args(&args);
        run_error_json(&mut cmd, code);
    }
    let mut failing = mock_bin("broker-provider-error");
    failing.env("IDX_MOCK_ERROR", "1").args([
        "-o",
        "json",
        "stocks",
        "broker",
        "BBCA",
        "--date",
        "2026-10-16",
    ]);
    run_error_json(&mut failing, "PROVIDERUNAVAILABLE");
}

#[test]
fn bandar_reads_the_broker_summary_tiers() {
    let reports = run_success_json(mock_bin("bandar-json").args([
        "-o",
        "json",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
    ]));
    let report = &reports[0];
    assert_eq!(reports.as_array().unwrap().len(), 1);
    assert_eq!(report["symbol"], "BBCA.JK");
    assert_eq!(report["method"], "top_concentration_v1");
    let tiers: Vec<i64> = report["tiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tier| tier["top"].as_i64().unwrap())
        .collect();
    assert_eq!(tiers, [1, 3, 5, 10]);
    let top5 = &report["tiers"][2];
    assert_eq!(top5["buy_value"], 2_939_500_000_000_i64);
    assert_eq!(top5["sell_value"], 4_540_400_000_000_i64);
    assert_eq!(top5["imbalance_bps"], -2425);
    assert_eq!(report["top"], 5);
    assert_eq!(report["imbalance_bps"], -2425);
    assert_eq!(report["signal"], "big_distribution");
    assert_eq!(
        report["both_sides"],
        serde_json::json!(["AK", "CC", "MG", "XL", "YU", "ZP"])
    );
}

#[test]
fn bandar_screen_ranks_symbols_and_reports_failures_on_stderr() {
    let output = mock_bin("bandar-screen")
        .args([
            "-o",
            "json",
            "stocks",
            "bandar",
            "BBCA,ZZZZ",
            "TLKM",
            "BBRI",
            "--date",
            "2026-10-16",
            "--top",
            "3",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let reports: Value = serde_json::from_slice(&output.stdout).unwrap();
    let ranked: Vec<(&str, i64)> = reports
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["symbol"].as_str().unwrap(),
                r["imbalance_bps"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(ranked.len(), 3);
    assert!(
        ranked.windows(2).all(|pair| pair[0].1 >= pair[1].1),
        "{ranked:?}"
    );
    assert!(reports.as_array().unwrap().iter().all(|r| r["top"] == 3));
    let warning: Value = serde_json::from_slice(&output.stderr).expect("one JSON warning line");
    assert_eq!(warning["level"], "warning");
    assert!(warning["message"].as_str().unwrap().contains("ZZZZ.JK"));

    let table = run_success_stdout(mock_bin("bandar-screen-table").args([
        "--no-color",
        "stocks",
        "bandar",
        "BBCA,ZZZZ",
        "--date",
        "2026-10-16",
    ]));
    assert!(
        table.contains("TOP 5 NET %"),
        "a one-symbol screen that loses a symbol still prints the screen table: {table}"
    );
}

#[test]
fn bandar_errors_follow_the_output_contract() {
    let many: Vec<String> = (0..101).map(|i| format!("S{i}")).collect();
    for (args, code) in [
        (
            vec!["BBCA".to_string(), "--top".into(), "4".into()],
            "INVALIDINPUT",
        ),
        (vec![many.join(",")], "INVALIDINPUT"),
        (
            vec!["ZZZZ".to_string(), "--date".into(), "2026-10-16".into()],
            "SYMBOLNOTFOUND",
        ),
        (
            vec![
                "BBCA,BBRI".to_string(),
                "--date".into(),
                "2999-01-01".into(),
            ],
            "INVALIDINPUT",
        ),
        (
            vec![
                "BBCA".to_string(),
                "--date".into(),
                "2026-10-16".into(),
                "--investor".into(),
                "foreign".into(),
                "--board".into(),
                "regular".into(),
            ],
            "INVALIDINPUT",
        ),
    ] {
        let mut cmd = mock_bin("bandar-errors");
        cmd.args(["-o", "json", "stocks", "bandar"]).args(&args);
        run_error_json(&mut cmd, code);
    }
}

#[test]
fn an_ipot_outage_costs_one_request_not_one_per_symbol_or_session() {
    let root = test_env_dir("ipot-outage");
    let log = root.join("broker-requests.log");
    let requests = || {
        let count = fs::read_to_string(&log).unwrap_or_default().lines().count();
        let _ = fs::remove_file(&log);
        count
    };
    let down = |args: &[&str]| {
        let mut cmd = mock_bin_with_root(&root);
        cmd.env("IDX_MOCK_ERROR", "1")
            .env("IDX_MOCK_BROKER_LOG", &log)
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["-o", "json", "stocks"])
            .args(args);
        cmd
    };

    run_error_json(
        &mut down(&["bandar", "BBCA,BBRI,TLKM,ASII,BMRI,GOTO"]),
        "PROVIDERUNAVAILABLE",
    );
    assert_eq!(
        requests(),
        1,
        "issue #1: six tickers over the latest-session search ask a down IPOT once"
    );

    let cooling = run_error_json_for(
        &mut down(&["flow", "BBCA", "--days", "20", "--source", "ipot"]),
        "PROVIDERUNAVAILABLE",
        "flow within a minute of the outage",
    );
    assert_eq!(
        requests(),
        0,
        "IPOT failed seconds ago, so the next command does not ask it again"
    );
    assert!(
        cooling["message"]
            .as_str()
            .unwrap_or_default()
            .contains("idx waits 60 s before asking IPOT again"),
        "{cooling}"
    );

    run_error_json(
        &mut down(&["flow", "BBCA", "--days", "20", "--no-cache"]),
        "PROVIDERUNAVAILABLE",
    );
    assert_eq!(
        requests(),
        1,
        "--no-cache asks IPOT anyway, and a flow stops at the first unanswered session"
    );

    let fresh_root = test_env_dir("ipot-outage-flow");
    let mut flow = mock_bin_with_root(&fresh_root);
    flow.env("IDX_MOCK_ERROR", "1")
        .env("IDX_MOCK_BROKER_LOG", &log)
        .env("IDX_MOCK_TODAY", "2026-10-18")
        .args(["-o", "json", "stocks", "flow", "BBCA", "--days", "20"]);
    run_error_json(&mut flow, "PROVIDERUNAVAILABLE");
    assert_eq!(
        requests(),
        1,
        "a flow stops at the first unanswered session"
    );
}

#[test]
fn an_offline_flow_after_an_ipot_outage_reads_the_idx_sessions_the_fallback_cached() {
    let root = test_env_dir("flow-offline-after-fallback");
    let flow = |args: &[&str]| {
        let mut cmd = mock_bin_with_root(&root);
        cmd.env("IDX_MOCK_IPOT_ERROR", "1")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["-o", "json"])
            .args(args);
        cmd
    };
    let online = run_success_json(&mut flow(&["stocks", "flow", "BBRI", "--days", "3"]));
    assert_eq!(online["source"], "idx", "{online}");

    let output = flow(&["--offline", "stocks", "flow", "BBRI", "--days", "3"])
        .output()
        .expect("run the offline flow");
    assert!(output.status.success(), "{output:?}");
    let offline: Value = serde_json::from_slice(&output.stdout).expect("stdout is JSON");
    assert_eq!(offline["source"], "idx", "{offline}");
    assert_eq!(offline["days"], online["days"]);
    let warnings = json_lines(&output.stderr);
    assert!(
        warnings.iter().any(|line| line["level"] == "warning"
            && line["message"]
                == "no cached IPOT foreign flow for BBRI.JK; serving cached IDX trading summary"),
        "an offline fallback is never silent: {warnings:?}"
    );

    run_error_json_for(
        &mut flow(&[
            "--offline",
            "stocks",
            "flow",
            "BBRI",
            "--days",
            "3",
            "--source",
            "ipot",
        ]),
        "CACHEMISS",
        "--offline --source ipot reads IPOT's cache only",
    );
}

#[test]
fn foreign_flow_from_idx_reads_sessions_oldest_first() {
    let flow = run_success_json(
        mock_bin("flow-json")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o", "json", "stocks", "flow", "BBCA", "--days", "3", "--source", "idx",
            ]),
    );
    assert_eq!(flow["symbol"], "BBCA.JK");
    let dates: Vec<&str> = flow["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|day| day["date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, ["2026-10-14", "2026-10-15", "2026-10-16"]);
    let last = &flow["days"][2];
    assert_eq!(last["close"], 5175);
    assert_eq!(last["change_bps"], -1481);
    assert_eq!(last["foreign_net"], 309_392_800_i64 - 757_227_900_i64);
    assert_eq!(flow["from"], "2026-10-14");

    let range = run_success_json(
        mock_bin("flow-range")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o",
                "json",
                "stocks",
                "flow",
                "--source",
                "idx",
                "BBCA",
                "--from",
                "2026-10-12",
                "--to",
                "2026-10-17",
            ]),
    );
    assert_eq!(
        range["days"].as_array().unwrap().len(),
        5,
        "a range skips the weekend and the saturday without trading"
    );
    let net: i64 = range["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|day| day["foreign_net"].as_i64().unwrap())
        .sum();
    assert_eq!(range["foreign_net"], net);
}

#[test]
fn foreign_flow_from_idx_offline_uses_cached_sessions_only() {
    let root = test_env_dir("flow-offline");
    run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o",
                "json",
                "stocks",
                "flow",
                "--source",
                "idx",
                "BBCA",
                "--from",
                "2026-10-15",
                "--to",
                "2026-10-16",
            ]),
    );
    let offline = run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o",
                "json",
                "--offline",
                "stocks",
                "flow",
                "--source",
                "idx",
                "TLKM",
                "--days",
                "5",
            ]),
    );
    assert_eq!(
        offline["from"], "2026-10-15",
        "another stock's flow for the same sessions needs no new request"
    );
    assert_eq!(offline["days"].as_array().unwrap().len(), 2);
    run_error_json(
        mock_bin_with_root(&root)
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o",
                "json",
                "--offline",
                "stocks",
                "flow",
                "--source",
                "idx",
                "TLKM",
                "--from",
                "2026-10-12",
                "--to",
                "2026-10-16",
            ]),
        "CACHEMISS",
    );
}

#[test]
fn foreign_flow_from_ipot_by_default_gives_values_across_all_boards() {
    let flow = run_success_json(
        mock_bin("flow-ipot")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args([
                "-o",
                "json",
                "stocks",
                "flow",
                "BBCA",
                "--from",
                "2026-10-12",
                "--to",
                "2026-10-17",
            ]),
    );
    assert_eq!(flow["source"], "ipot");
    assert_eq!(flow["rounded"], true);
    let days = flow["days"].as_array().unwrap();
    assert_eq!(days.len(), 5, "the Saturday had no trading");
    let last = &days[4];
    assert_eq!(last["date"], "2026-10-16");
    assert_eq!(last["value"], 6_600_000_000_000_i64);
    assert_eq!(last["foreign_buy_value"], 1_700_000_000_000_i64);
    assert_eq!(last["foreign_sell_value"], 4_000_000_000_000_i64);
    assert_eq!(last["foreign_net_value"], -2_300_000_000_000_i64);
    for field in ["close", "foreign_buy", "foreign_net", "non_regular_bps"] {
        assert!(last[field].is_null(), "{field}");
    }
    let net: i64 = days
        .iter()
        .map(|day| day["foreign_net_value"].as_i64().unwrap())
        .sum();
    assert_eq!(flow["foreign_net_value"], net);
    assert!(flow["foreign_net"].is_null());

    let table = run_success_stdout(
        mock_bin("flow-ipot-table")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["stocks", "flow", "BBCA", "--days", "1"]),
    );
    assert!(table.contains("(1 session, IPOT)"), "{table}");
    assert!(table.contains("FOREIGN %"), "{table}");
}

#[test]
fn a_default_flow_falls_back_to_idx_when_ipot_is_down_and_says_so() {
    let output = mock_bin("flow-fallback")
        .env("IDX_MOCK_IPOT_ERROR", "1")
        .env("IDX_MOCK_TODAY", "2026-10-18")
        .args(["-o", "json", "stocks", "flow", "BBCA", "--days", "3"])
        .output()
        .expect("run idx");
    assert!(output.status.success(), "{output:?}");
    let flow: Value = serde_json::from_slice(&output.stdout).expect("stdout is JSON");
    assert_eq!(
        flow["source"], "idx",
        "the answer names the source that answered"
    );
    assert_eq!(flow["rounded"], false);
    assert_eq!(flow["days"][2]["date"], "2026-10-16");
    assert_eq!(flow["days"][2]["close"], 5175);
    let warnings: Vec<Value> = json_lines(&output.stderr)
        .into_iter()
        .filter(|line| line["level"] == "warning")
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "a fallback is never silent: {warnings:?}"
    );
    let warning = warnings[0]["message"].as_str().unwrap_or_default();
    assert!(
        warning.contains("IPOT") && warning.contains("IDX"),
        "{warning}"
    );

    let table = mock_bin("flow-fallback-table")
        .env("IDX_MOCK_IPOT_ERROR", "1")
        .env("IDX_MOCK_TODAY", "2026-10-18")
        .args(["-o", "table", "stocks", "flow", "BBCA", "--days", "1"])
        .output()
        .expect("run idx");
    assert!(table.status.success(), "{table:?}");
    let stdout = String::from_utf8_lossy(&table.stdout);
    assert!(stdout.contains("(1 session, IDX)"), "{stdout}");
    assert!(
        String::from_utf8_lossy(&table.stderr).starts_with("warning:"),
        "{table:?}"
    );
}

#[test]
fn an_explicit_ipot_source_never_falls_back_to_idx() {
    let root = test_env_dir("flow-no-fallback");
    let flow = |args: &[&str]| {
        let mut cmd = mock_bin_with_root(&root);
        cmd.env("IDX_MOCK_IPOT_ERROR", "1")
            .env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["-o", "json"])
            .args(args);
        cmd
    };
    run_success_json(&mut flow(&[
        "stocks", "flow", "BBCA", "--days", "3", "--source", "idx",
    ]));

    let explicit = run_error_json_for(
        &mut flow(&["stocks", "flow", "BBCA", "--days", "3", "--source", "ipot"]),
        "PROVIDERUNAVAILABLE",
        "--source ipot",
    );
    assert!(
        explicit["message"]
            .as_str()
            .unwrap_or_default()
            .contains("IPOT"),
        "{explicit}"
    );
    run_error_json_for(
        &mut flow(&[
            "--offline",
            "stocks",
            "flow",
            "BBCA",
            "--days",
            "3",
            "--source",
            "ipot",
        ]),
        "CACHEMISS",
        "offline: IDX sessions are cached, but --source ipot reads IPOT's cache only",
    );

    let mut both_down = flow(&["stocks", "flow", "TLKM", "--days", "3", "--no-cache"]);
    both_down.env("IDX_MOCK_ERROR", "1");
    let error = run_error_json_for(&mut both_down, "PROVIDERUNAVAILABLE", "both down");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("IPOT"),
        "with IDX down too, the error is IPOT's, the source asked for: {error}"
    );
}

#[test]
fn inverted_date_ranges_read_the_same_in_every_command() {
    let inverted = "from date 2026-10-16 is after to date 2026-10-12";
    for args in [
        vec!["stocks", "broker", "BBCA"],
        vec!["stocks", "bandar", "BBCA"],
        vec!["stocks", "flow", "BBCA"],
        vec!["stocks", "flow", "BBCA", "--source", "idx"],
        vec!["stocks", "calendar"],
        vec!["ownership", "movements", "BBCA"],
        vec!["ownership", "changes"],
    ] {
        let case = args.join(" ");
        let mut cmd = mock_bin("inverted-range");
        cmd.env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["-o", "json"])
            .args(&args)
            .args(["--from", "2026-10-16", "--to", "2026-10-12"]);
        let error = run_error_json_for(&mut cmd, "INVALIDINPUT", &case);
        assert_eq!(
            error["message"],
            format!("invalid input: {inverted}"),
            "{case}"
        );
    }
}

#[test]
fn foreign_flow_errors_follow_the_output_contract() {
    for (args, code) in [
        (vec!["ZZZZ", "--days", "2"], "SYMBOLNOTFOUND"),
        (vec!["BBCA.US"], "UNSUPPORTED"),
        (vec!["BBCA", "--days", "61"], "INVALIDINPUT"),
        (vec!["BBCA", "--days", "0"], "INVALIDINPUT"),
        (
            vec!["BBCA", "--days", "3", "--from", "2026-10-12"],
            "INVALIDINPUT",
        ),
        (
            vec!["BBCA", "--from", "2026-06-01", "--to", "2026-10-16"],
            "INVALIDINPUT",
        ),
        (vec!["BBCA", "--source", "stockbit"], "INVALIDINPUT"),
        (
            vec!["ZZZZ", "--days", "2", "--source", "idx"],
            "SYMBOLNOTFOUND",
        ),
    ] {
        let mut cmd = mock_bin("flow-errors");
        cmd.env("IDX_MOCK_TODAY", "2026-10-18")
            .args(["-o", "json", "stocks", "flow"])
            .args(&args);
        run_error_json(&mut cmd, code);
    }
    let mut failing = mock_bin("flow-provider-error");
    failing
        .env("IDX_MOCK_ERROR", "1")
        .env("IDX_MOCK_TODAY", "2026-10-18")
        .args(["-o", "json", "stocks", "flow", "BBCA"]);
    run_error_json(&mut failing, "PROVIDERUNAVAILABLE");
}

#[test]
fn bandar_reads_one_investor_side_against_its_own_trading() {
    let reports = run_success_json(mock_bin("bandar-foreign").args([
        "-o",
        "json",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
    ]));
    let report = &reports[0];
    assert_eq!(report["investor"], "foreign");
    assert_eq!(report["buy_value"], 1_700_000_000_000_i64);
    assert_eq!(report["sell_value"], 4_000_000_000_000_i64);
    let top5 = &report["tiers"][2];
    let (buy, sell) = (
        top5["buy_share_bps"].as_i64().unwrap(),
        top5["sell_share_bps"].as_i64().unwrap(),
    );
    assert!(
        (0..=10_000).contains(&buy) && (0..=10_000).contains(&sell),
        "shares of foreign buying and of foreign selling, each within 100%: {top5}"
    );
    assert!((top5["imbalance_bps"].as_i64().unwrap() - (buy - sell)).abs() <= 1);
    assert!(report["signal"].is_string());

    let table = run_success_stdout(mock_bin("bandar-foreign-table").args([
        "--no-color",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
    ]));
    assert!(
        table.contains("Foreign investors bought 1.7T IDR and sold 4.0T IDR (net -2.3T)."),
        "{table}"
    );
}

#[test]
fn bandar_caps_a_side_share_when_rounded_rows_sum_past_the_rounded_total() {
    let reports = run_success_json(mock_bin("bandar-foreign-top10").args([
        "-o",
        "json",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
        "--investor",
        "foreign",
        "--top",
        "10",
    ]));
    let report = &reports[0];
    assert_eq!(report["rounded"], true);
    assert_eq!(report["sell_value"], 4_000_000_000_000_i64);
    let top10 = &report["tiers"][3];
    assert_eq!(top10["top"], 10);
    assert_eq!(top10["sell_value"], 4_004_200_000_000_i64);
    assert_eq!(
        top10["sell_share_bps"], 10_000,
        "the top 10 sellers' rounded rows sum past the rounded 4.0 T: all of the selling, never 100.10%"
    );
    assert_eq!(top10["buy_share_bps"], 9820);
    assert_eq!(top10["imbalance_bps"], -179);
    assert_eq!(report["imbalance_bps"], -179);
    assert_eq!(report["signal"], "neutral");
    for tier in report["tiers"].as_array().unwrap() {
        for share in ["buy_share_bps", "sell_share_bps"] {
            assert!(
                (0..=10_000).contains(&tier[share].as_i64().unwrap()),
                "{tier}"
            );
        }
    }
}

#[test]
fn bandar_never_reads_a_broker_summary_cached_in_the_old_shape() {
    let root = test_env_dir("bandar-legacy-cache");
    let bucket = root.join("cache").join("idx").join("ipot-broker");
    fs::create_dir_all(&bucket).unwrap();
    let flow = |code: &str, value: i64| {
        serde_json::json!({"rank": 1, "code": code, "name": null, "kind": null,
            "lots": value / 100, "value": value, "average_price": 1})
    };
    let cached_before_buy_and_sell_values = serde_json::json!({
        "fetched_at": chrono::Utc::now().to_rfc3339(),
        "ttl_secs": 7 * 24 * 3600,
        "schema_version": 1,
        "idx_version": env!("CARGO_PKG_VERSION"),
        "data": {
            "symbol": "BBCA.JK", "from": "2026-10-16", "to": "2026-10-16",
            "investor": "all", "board": "all",
            "buyers": [flow("AA", 60_000)], "sellers": [flow("BB", 40_000)],
            "total_value": 100_000, "total_lots": 1_000, "average_price": 100,
            "foreign_net_value": null, "rounded": false
        }
    });
    fs::write(
        bucket.join("BBCA-2026-10-16-2026-10-16-all-all.json"),
        cached_before_buy_and_sell_values.to_string(),
    )
    .unwrap();

    run_error_json_for(
        mock_bin_with_root(&root).args([
            "-o",
            "json",
            "--offline",
            "stocks",
            "bandar",
            "BBCA",
            "--date",
            "2026-10-16",
        ]),
        "CACHEMISS",
        "offline, a week-fresh entry with trades but no buy or sell values is not served as complete",
    );
    let reports = run_success_json(mock_bin_with_root(&root).args([
        "-o",
        "json",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
    ]));
    assert_eq!(
        reports[0]["imbalance_bps"], -2425,
        "online, the summary is fetched again and read in full"
    );
    let table = run_success_stdout(mock_bin_with_root(&root).args([
        "--no-color",
        "stocks",
        "bandar",
        "BBCA",
        "--date",
        "2026-10-16",
    ]));
    assert!(!table.contains("No trades."), "{table}");
    assert!(table.contains("big distribution"), "{table}");
}

/// Stockbit answers the market's IPO list whatever symbol is asked for (the
/// fixture is that answer), so one stock's actions keep only its own rows.
#[test]
fn actions_lists_only_the_stock_asked_for() {
    let root = test_env_dir("actions-own-rows");
    let rows = run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .args(["-o", "json", "stocks", "actions", "RANS", "--kind", "ipo"]),
    );
    let symbols: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, ["RANS.JK"]);
    let _ = fs::remove_dir_all(root);
}

/// `--kind` takes the names JSON carried before they matched it, so a kind
/// copied from an older answer works here as it does over MCP.
#[test]
fn actions_kind_takes_the_old_json_names() {
    let root = test_env_dir("actions-old-kinds");
    let rows = run_success_json(
        mock_bin_with_root(&root)
            .env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
            .args(["-o", "json", "stocks", "actions", "BBCA", "--kind"])
            .arg("stock_dividend,reverse_split,public_expose,tender_offer"),
    );
    let kinds: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"expose"), "{kinds:?}");
    let _ = fs::remove_dir_all(root);
}

fn age_cache_entry(root: &Path, bucket: &str, key: &str, age: chrono::Duration) {
    let path = root
        .join("cache")
        .join("idx")
        .join(bucket)
        .join(format!("{key}.json"));
    let mut entry: Value = serde_json::from_str(&fs::read_to_string(&path).expect("cached entry"))
        .expect("cached entry is JSON");
    entry["fetched_at"] = (chrono::Utc::now() - age).to_rfc3339().into();
    fs::write(&path, entry.to_string()).expect("rewrite the cached entry");
}

fn stockbit_cmd(root: &Path, failure: Option<(&str, &str)>, args: &[&str]) -> Command {
    let mut cmd = mock_bin_with_root(root);
    cmd.env("IDX_STOCKBIT_REFRESH_TOKEN", FAKE_STOCKBIT_TOKEN)
        .args(["-o", "json"])
        .args(args);
    if let Some((name, value)) = failure {
        cmd.env(name, value);
    }
    cmd
}

#[test]
fn an_order_book_older_than_the_session_bound_is_an_error_not_a_stale_answer() {
    let root = test_env_dir("orderbook-stale-bound");
    let book = ["stocks", "orderbook", "BBCA"];
    let live = run_success_json(&mut stockbit_cmd(&root, None, &book));
    let refused = Some(("IDX_MOCK_STOCKBIT_STATUS", "401"));
    let unreachable = Some(("IDX_MOCK_ERROR", "1"));

    age_cache_entry(
        &root,
        "stockbit-orderbook",
        "BBCA.JK",
        chrono::Duration::days(20),
    );
    run_error_json_for(
        &mut stockbit_cmd(&root, refused, &book),
        "AUTHERROR",
        "issue #99: a refused session with a 20-day-old book cached",
    );
    run_error_json_for(
        &mut stockbit_cmd(&root, unreachable, &book),
        "PROVIDERUNAVAILABLE",
        "a 20-day-old book is past the live-session bound",
    );

    age_cache_entry(
        &root,
        "stockbit-orderbook",
        "BBCA.JK",
        chrono::Duration::minutes(5),
    );
    run_error_json_for(
        &mut stockbit_cmd(&root, refused, &book),
        "AUTHERROR",
        "a refused session is not masked even by a minutes-old book",
    );
    let output = stockbit_cmd(&root, unreachable, &book)
        .output()
        .expect("run orderbook");
    assert!(output.status.success(), "{output:?}");
    let stale: Value = serde_json::from_slice(&output.stdout).expect("JSON on stdout");
    assert_eq!(
        stale, live,
        "a minutes-old book stands in for a failed fetch"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("serving stale cache"), "{stderr}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn stockbit_announcements_answer_autherror_on_a_refused_session_whatever_is_cached() {
    let root = test_env_dir("stockbit-refused-cached");
    let refused = Some(("IDX_MOCK_STOCKBIT_STATUS", "401"));
    let unreachable = Some(("IDX_MOCK_ERROR", "1"));
    let cases: [(&[&str], &str, &str); 3] = [
        (
            &["stocks", "actions", "BBCA", "--kind", "dividend"],
            "stockbit-corpaction",
            "dividend:BBCA.JK",
        ),
        (
            &["stocks", "calendar", "--kind", "stock-dividend"],
            "stockbit-corpaction",
            "stock-dividend:market",
        ),
        (
            &["ownership", "movements", "BBCA"],
            "stockbit-movements-v2",
            "BBCA.JK:-:-:-:-:-:1p",
        ),
    ];
    for (args, bucket, key) in cases {
        let warm = run_success_json(&mut stockbit_cmd(&root, None, args));
        age_cache_entry(&root, bucket, key, chrono::Duration::hours(7));
        run_error_json_for(
            &mut stockbit_cmd(&root, refused, args),
            "AUTHERROR",
            &format!("{args:?}: expired by an hour and refused"),
        );
        assert_eq!(
            run_success_json(&mut stockbit_cmd(&root, unreachable, args)),
            warm,
            "{args:?}: within a week, an announcements entry stands in for a failed fetch"
        );
        age_cache_entry(&root, bucket, key, chrono::Duration::days(8));
        run_error_json_for(
            &mut stockbit_cmd(&root, unreachable, args),
            "PROVIDERUNAVAILABLE",
            &format!("{args:?}: past a week, announcements are too old to stand in"),
        );
    }
    let _ = fs::remove_dir_all(root);
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("list a test directory").flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn stockbit_tokens_never_leave_the_session_file() {
    let root = test_env_dir("stockbit-token-leak");
    let session = root.join("config/idx/stockbit-session.json");
    let assert_no_token = |what: &str, text: &str| {
        for token in [FAKE_STOCKBIT_TOKEN, STOCKBIT_TOKEN_EXPIRED_IN_2001] {
            assert!(
                !text.contains(token),
                "{what} shows a Stockbit token; tokens live only in {}",
                session.display()
            );
        }
    };
    let curl = format!(
        "curl 'https://exodus.api.stockbit.com/auth/v1/session' \
         -b 'sb_social_access_token={STOCKBIT_TOKEN_EXPIRED_IN_2001}; \
         sb_social_refresh_token={FAKE_STOCKBIT_TOKEN}'\n"
    );
    let login = bin_with_root(&root)
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .args(["-o", "json", "stockbit", "login"])
        .write_stdin(curl)
        .output()
        .expect("run stockbit login");
    assert!(login.status.success(), "{login:?}");
    assert_no_token("login stdout", &String::from_utf8_lossy(&login.stdout));
    assert_no_token("login stderr", &String::from_utf8_lossy(&login.stderr));
    assert!(
        fs::read_to_string(&session)
            .expect("login stores the session")
            .contains(FAKE_STOCKBIT_TOKEN),
        "the session file holds the token the rest of this test hunts for"
    );

    let commands: [&[&str]; 5] = [
        &["stocks", "orderbook", "BBCA"],
        &["stocks", "actions", "BBCA", "--kind", "dividend"],
        &["stocks", "calendar", "--kind", "stock-dividend"],
        &["ownership", "movements", "BBCA"],
        &["stockbit", "status"],
    ];
    let failures = [
        None,
        Some(("IDX_MOCK_STOCKBIT_STATUS", "401")),
        Some(("IDX_MOCK_ERROR", "1")),
    ];
    for args in commands {
        for failure in failures {
            for format in ["json", "table"] {
                let mut cmd = mock_bin_with_root(&root);
                cmd.args(["-o", format, "-vv"]).args(args);
                if let Some((name, value)) = failure {
                    cmd.env(name, value);
                }
                let output = cmd.output().expect("run a Stockbit command");
                let case = format!("{args:?} -o {format} with {failure:?}");
                if failure.is_none() {
                    assert!(output.status.success(), "{case}: {output:?}");
                }
                assert_no_token(
                    &format!("{case}: stdout"),
                    &String::from_utf8_lossy(&output.stdout),
                );
                assert_no_token(
                    &format!("{case}: stderr"),
                    &String::from_utf8_lossy(&output.stderr),
                );
            }
        }
        let env_session = stockbit_cmd(&root, None, args)
            .arg("-vv")
            .output()
            .expect("run a Stockbit command with the token in the environment");
        assert_no_token(
            &format!("{args:?} with IDX_STOCKBIT_REFRESH_TOKEN: stdout"),
            &String::from_utf8_lossy(&env_session.stdout),
        );
        assert_no_token(
            &format!("{args:?} with IDX_STOCKBIT_REFRESH_TOKEN: stderr"),
            &String::from_utf8_lossy(&env_session.stderr),
        );
    }

    let written = files_under(&root);
    assert!(
        written
            .iter()
            .any(|file| file.starts_with(root.join("cache"))),
        "the commands cached their answers, so the scan below reads real files"
    );
    for file in written {
        if file == session {
            continue;
        }
        let bytes = fs::read(&file).expect("read a file idx wrote");
        assert_no_token(
            &file.display().to_string(),
            &String::from_utf8_lossy(&bytes),
        );
    }
    let _ = fs::remove_dir_all(root);
}
