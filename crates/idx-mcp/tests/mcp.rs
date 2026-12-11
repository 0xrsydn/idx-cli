//! Drives the idx-mcp binary over stdio JSON-RPC with the mock provider and a
//! fixture-built ownership database.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use idx_core::config::CoreConfig;
use idx_core::investor::{ImportSource, Investor};
use serde_json::{Value, json};

const TOOLS: [&str; 21] = [
    "analyze_bandar",
    "analyze_stock",
    "compare_stocks",
    "get_broker_summary",
    "get_company",
    "get_corporate_actions",
    "get_corporate_calendar",
    "get_foreign_flow",
    "get_intraday",
    "get_investor_holdings",
    "get_orderbook",
    "get_ownership_changes",
    "get_price_history",
    "get_quotes",
    "get_shareholder_movements",
    "get_shareholders",
    "ownership_status",
    "screen_stocks",
    "search_investors",
    "stockbit_login",
    "stockbit_status",
];

/// An unsigned test token expiring in 2100, as a seeded Stockbit session.
const TEST_SESSION: (&str, &str) = (
    "IDX_STOCKBIT_REFRESH_TOKEN",
    "eyJhbGciOiJub25lIn0.eyJleHAiOiA0MTAyNDQ0ODAwLCAibm90ZSI6ICJ0ZXN0IHRva2VuLCBzaWduZWQgYnkgbm9ib2R5In0.c2ln",
);

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    instructions: String,
    _home: tempdir::Dir,
}

impl Client {
    fn start(args: &[&str], seed: bool) -> Self {
        Self::start_with_env(args, seed, &[])
    }

    fn start_with_env(args: &[&str], seed: bool, env: &[(&str, &str)]) -> Self {
        let home = tempdir::Dir::new();
        if seed {
            seed_ownership_db(&home.path().join("data/idx/ownership.db"));
        }
        let mut child = idx_mcp(home.path(), env)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn idx-mcp");
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let mut client = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
            instructions: String::new(),
            _home: home,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }),
        );
        assert_eq!(init["serverInfo"]["name"], "idx-mcp");
        client.instructions = init["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").expect("write request");
        self.stdin.flush().expect("flush request");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let message = self.message(method, params);
        assert!(message.get("error").is_none(), "{method}: {message}");
        message["result"].clone()
    }

    fn message(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            let read = self.stdout.read_line(&mut line).expect("read response");
            assert!(read > 0, "idx-mcp closed stdout");
            let message: Value = serde_json::from_str(&line).expect("JSON-RPC line");
            if message["id"] == id {
                return message;
            }
        }
    }

    fn tool_names(&mut self) -> Vec<String> {
        let result = self.request("tools/list", json!({}));
        let mut names: Vec<String> = result["tools"]
            .as_array()
            .expect("tools/list returns a tools array")
            .iter()
            .map(|tool| {
                tool["name"]
                    .as_str()
                    .expect("every tool has a name")
                    .to_string()
            })
            .collect();
        names.sort();
        names
    }

    /// Calls a tool, returning `(is_error, structured_content)`.
    fn call(&mut self, name: &str, arguments: Value) -> (bool, Value) {
        let result = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        let text = result["content"][0]["text"]
            .as_str()
            .expect("a text content block");
        let structured = result["structuredContent"].clone();
        assert_eq!(
            serde_json::from_str::<Value>(text).expect("the text block is JSON"),
            structured
        );
        (result["isError"] == true, structured)
    }

    fn ok(&mut self, name: &str, arguments: Value) -> Value {
        let (is_error, body) = self.call(name, arguments);
        assert!(!is_error, "{name} failed: {body}");
        body
    }
}

fn idx_mcp(home: &Path, env: &[(&str, &str)]) -> Command {
    let mock_provider_fixture_root = core_dir();
    let mut command = Command::new(env!("CARGO_BIN_EXE_idx-mcp"));
    command
        .current_dir(mock_provider_fixture_root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("IDX_USE_MOCK_PROVIDER", "1")
        .envs(env.iter().copied());
    command
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The above-1% XLSX (2026-08-31) and two KSEI archive months (2026-01-30,
/// 2026-02-27), as in the CLI golden tests.
fn seed_ownership_db(db: &Path) {
    let fixtures = core_dir().join("tests/fixtures");
    let staging = db
        .parent()
        .expect("the database sits in a directory")
        .join("staging");
    std::fs::create_dir_all(&staging).expect("create the staging directory");
    let idx_file_name_the_release_is_derived_from = "peng-2026-08-00017-satu-persen.xlsx";
    let xlsx = staging.join(idx_file_name_the_release_is_derived_from);
    std::fs::copy(fixtures.join("ksei_above1_20260831_excerpt.xlsx"), &xlsx)
        .expect("stage the XLSX fixture");

    let investor = Investor::new(&CoreConfig {
        ownership_db: Some(db.to_path_buf()),
        ..CoreConfig::default()
    });
    for file in [
        xlsx,
        fixtures.join("ksei_balancepos_20260130_excerpt.txt"),
        fixtures.join("ksei_balancepos_20260227_excerpt.txt"),
    ] {
        investor
            .import(&ImportSource::File(file), false)
            .expect("seed import");
    }
}

fn core_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../idx-core")
        .canonicalize()
        .expect("idx-core crate dir")
}

fn assert_fetched(value: &Value) {
    assert!(value.get("data").is_some(), "{value}");
    assert_eq!(value["stale"], false, "{value}");
    assert!(value["source"].is_string(), "{value}");
    assert!(value["fetched_at"].is_string(), "{value}");
}

fn screen_with_fixture(fixture: &str, arguments: Value) -> Value {
    let path = core_dir().join("tests/fixtures").join(fixture);
    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_PROVIDER", "msn"),
            (
                "IDX_MOCK_MSN_SCREENER_FIXTURE",
                path.to_str().expect("UTF-8 temp path"),
            ),
        ],
    );
    client.ok("screen_stocks", arguments)
}

fn screen_symbols(screen: &Value) -> Vec<String> {
    screen["data"]
        .as_array()
        .expect("screen data is an array")
        .iter()
        .map(|row| {
            row["symbol"]
                .as_str()
                .expect("every row has a symbol")
                .to_string()
        })
        .collect()
}

#[test]
fn screen_stocks_idx_rows_keep_integer_prices_and_no_currency() {
    let screen = screen_with_fixture(
        "msn_screener_id_universe.json",
        json!({"filter": "large-cap", "limit": 3}),
    );
    for row in screen["data"].as_array().unwrap() {
        assert!(row["price"].is_i64(), "{row}");
        assert!(row.get("currency").is_none(), "{row}");
    }
}

#[test]
fn screen_stocks_refuses_a_region_rather_than_answering_with_idx_stocks() {
    let mut client = Client::start_with_env(&[], false, &[("IDX_PROVIDER", "msn")]);
    let result = client.request(
        "tools/call",
        json!({"name": "screen_stocks", "arguments": {"filter": "large-cap", "region": "us"}}),
    );
    assert_eq!(result["isError"], true, "{result}");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("unknown field `region`")),
        "an agent asking for US stocks must learn screens are IDX-only: {result}"
    );
}

#[test]
fn screen_stocks_large_cap_ranks_the_whole_market() {
    let screen = screen_with_fixture(
        "msn_screener_id_universe.json",
        json!({"filter": "large-cap", "limit": 3}),
    );
    assert_eq!(screen_symbols(&screen), ["BBCA.JK", "BBRI.JK", "BREN.JK"]);
}

#[test]
fn screen_stocks_with_no_matching_stocks_returns_no_rows() {
    let screen = screen_with_fixture("msn_screener_id_lowpe.json", json!({"filter": "low-pe"}));
    assert_fetched(&screen);
    assert_eq!(screen["data"], json!([]));
    assert_eq!(
        screen["warnings"],
        json!(["MSN's low-pe list currently has no IDX entries"])
    );
}

#[test]
fn screen_stocks_52w_high_returns_only_stocks_near_the_high() {
    let screen = screen_with_fixture(
        "msn_screener_id_universe.json",
        json!({"filter": "52w-high", "limit": 50}),
    );
    let rows = screen["data"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    for row in rows {
        assert!(row["week52_position"].as_f64().unwrap() >= 0.95, "{row}");
    }
}

#[test]
fn screen_stocks_high_dividend_carries_the_yield() {
    let screen = screen_with_fixture(
        "msn_screener_id_highdividend.json",
        json!({"filter": "high-dividend", "limit": 2}),
    );
    assert_eq!(screen["data"][0]["symbol"], "PSAB.JK");
    assert_eq!(screen["data"][0]["dividend_yield_pct"], 36.6282);
    assert_eq!(screen["data"][1]["dividend_yield_pct"], 27.0833);
}

#[test]
fn lists_grouped_tools_and_hides_sync_unless_allowed() {
    let mut client = Client::start(&[], false);
    assert_eq!(client.tool_names(), TOOLS);

    let mut client = Client::start(&["--allow-sync"], false);
    let mut expected: Vec<&str> = TOOLS.to_vec();
    expected.push("ownership_sync");
    expected.sort();
    assert_eq!(client.tool_names(), expected);
}

/// What agents see (names, descriptions, input schemas) is part of the
/// contract: changes must show up as a reviewed diff. Regenerate with
/// `UPDATE_GOLDEN=1`.
#[test]
fn tool_definitions_match_golden() {
    let mut client = Client::start(&["--allow-sync"], false);
    let mut tools = client.request("tools/list", json!({}))["tools"]
        .as_array()
        .unwrap()
        .clone();
    tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let rendered = serde_json::to_string_pretty(&tools).unwrap() + "\n";

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tools.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::write(&golden, &rendered).unwrap();
    }
    let expected = std::fs::read_to_string(&golden).expect("tests/golden/tools.json");
    assert!(
        rendered == expected,
        "tool definitions changed; review and rerun with UPDATE_GOLDEN=1:\n{rendered}"
    );
}

fn defaults_outside_their_type(schema: &Value, path: &str, found: &mut Vec<String>) {
    match schema {
        Value::Object(fields) => {
            if let Some(default) = fields.get("default") {
                let allowed = match fields.get("type") {
                    Some(Value::String(kind)) => vec![kind.as_str()],
                    Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
                    _ => vec![],
                };
                let kind = match default {
                    Value::Null => "null",
                    Value::Bool(_) => "boolean",
                    Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
                    Value::Number(_) => "number",
                    Value::String(_) => "string",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                };
                let fits = allowed.is_empty()
                    || allowed.contains(&kind)
                    || (kind == "integer" && allowed.contains(&"number"));
                if !fits {
                    found.push(format!("{path}: default {default} for type {allowed:?}"));
                }
            }
            for (key, value) in fields {
                defaults_outside_their_type(value, &format!("{path}/{key}"), found);
            }
        }
        Value::Array(items) => {
            for (n, item) in items.iter().enumerate() {
                defaults_outside_their_type(item, &format!("{path}/{n}"), found);
            }
        }
        _ => {}
    }
}

#[test]
fn no_input_schema_has_a_default_its_type_rejects() {
    for args in [vec!["--allow-sync"], vec!["--public"]] {
        let mut client = Client::start(&args, false);
        let listed = client.request("tools/list", json!({}));
        let mut found = Vec::new();
        for tool in listed["tools"].as_array().expect("a tools array") {
            let name = tool["name"].as_str().unwrap_or_default();
            defaults_outside_their_type(&tool["inputSchema"], name, &mut found);
        }
        assert!(found.is_empty(), "{args:?}: {found:#?}");
    }
}

#[test]
fn bounded_integer_schemas_match_runtime_limits() {
    let mut client = Client::start(&["--allow-sync"], false);
    let listed = client.request("tools/list", json!({}));
    let tools = listed["tools"].as_array().expect("a tools array");
    for (tool_name, field, min, max) in [
        ("screen_stocks", "limit", 1, 200),
        ("get_foreign_flow", "days", 1, 60),
        ("search_investors", "limit", 1, 100),
        ("get_ownership_changes", "limit", 1, 300),
    ] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == tool_name)
            .unwrap_or_else(|| panic!("missing tool {tool_name}"));
        let prop = &tool["inputSchema"]["properties"][field];
        assert_eq!(prop["minimum"], json!(min), "{tool_name}.{field}: {prop}");
        assert_eq!(prop["maximum"], json!(max), "{tool_name}.{field}: {prop}");
    }
}

#[test]
fn arguments_that_do_not_deserialize_are_structured_input_errors() {
    let cases = [
        ("get_quotes", json!({"symbols": "BBCA"}), "invalid type"),
        ("get_price_history", json!({"period": "1mo"}), "symbol"),
        (
            "screen_stocks",
            json!({"filter": "large-cap", "sort": "pe"}),
            "sort",
        ),
        (
            "analyze_bandar",
            json!({"symbols": ["BBCA"], "top": "five"}),
            "expected a non-negative whole number",
        ),
        (
            "screen_stocks",
            json!({"limit": -1}),
            "expected a non-negative whole number",
        ),
        ("get_broker_summary", json!({"symbol": 42}), "invalid type"),
        (
            "analyze_stock",
            json!({"symbol": "BBCA", "kinds": ["bogus"]}),
            "bogus",
        ),
        (
            "get_company",
            json!({"symbol": "BBCA", "sections": ["bogus"]}),
            "bogus",
        ),
    ];
    let mut client = Client::start(&[], false);
    for (tool, arguments, names) in &cases {
        let (is_error, body) = client.call(tool, arguments.clone());
        assert!(is_error, "{tool} {arguments}: {body}");
        assert_eq!(body["error"], true, "{tool} {arguments}: {body}");
        assert_eq!(body["code"], "INVALIDINPUT", "{tool} {arguments}: {body}");
        let message = body["message"].as_str().expect("a message");
        assert!(message.contains(names), "{tool} {arguments}: {message}");
        assert!(
            !message.contains("failed to deserialize"),
            "{tool} {arguments}: {message}"
        );
        assert!(
            !message.contains("invalid input: invalid arguments:"),
            "{tool} {arguments}: {message}"
        );
        for rust_type in ["usize", "u64", "u32", "u16", "u8"] {
            assert!(
                !message.contains(&format!("expected {rust_type}")),
                "{tool} {arguments}: {message}"
            );
        }
    }
    let unknown = client.message(
        "tools/call",
        json!({"name": "get_nothing", "arguments": {"symbols": "BBCA"}}),
    );
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");

    let http = HttpServer::start(&["--public"], false);
    for (tool, arguments, _) in &cases {
        let result = http.result("tools/call", json!({"name": tool, "arguments": arguments}));
        assert_eq!(result["isError"], true, "{tool}: {result}");
        assert_eq!(
            result["structuredContent"]["code"], "INVALIDINPUT",
            "{tool}: {result}"
        );
    }
}

#[test]
fn get_company_reports_empty_earnings_for_a_stock_msn_does_not_cover() {
    let mut client = Client::start(&[], false);
    let no_earnings = json!({
        "symbol": "FUTR.JK",
        "eps_year_ago_quarter": null,
        "revenue_year_ago_quarter": null,
        "forecast": [],
        "history": [],
    });

    let only_earnings = client.ok(
        "get_company",
        json!({"symbol": "FUTR", "sections": ["earnings"]}),
    );
    assert_fetched(&only_earnings["earnings"]);
    assert_eq!(only_earnings["earnings"]["data"], no_earnings);

    let company = client.ok("get_company", json!({"symbol": "FUTR"}));
    assert!(
        company.get("errors").is_none(),
        "MSN's [] for earnings is no coverage, not a failed section: {company}"
    );
    assert_eq!(company["earnings"]["data"], no_earnings);
}

#[test]
fn live_tools_wrap_data_with_freshness() {
    let mut client = Client::start(&[], false);

    let quotes = client.ok("get_quotes", json!({"symbols": ["BBCA"]}));
    assert_fetched(&quotes["quotes"][0]);
    assert_eq!(quotes["quotes"][0]["data"]["symbol"], "BBCA.JK");
    assert_eq!(quotes["failures"], json!([]));

    let history = client.ok("get_price_history", json!({"symbol": "BBCA"}));
    assert_fetched(&history);
    assert!(!history["data"].as_array().unwrap().is_empty());

    let screen = client.ok("screen_stocks", json!({"limit": 1}));
    assert_fetched(&screen);
    assert_eq!(screen["data"].as_array().unwrap().len(), 1);

    let company = client.ok("get_company", json!({"symbol": "BBCA"}));
    assert_eq!(company["symbol"], "BBCA");
    for section in [
        "profile",
        "financials",
        "earnings",
        "sentiment",
        "insights",
        "news",
    ] {
        assert_fetched(&company[section]);
    }
    assert!(company.get("errors").is_none(), "{company}");

    let only_profile = client.ok(
        "get_company",
        json!({"symbol": "BBCA", "sections": ["profile"]}),
    );
    assert!(only_profile.get("financials").is_none());

    let analysis = client.ok("analyze_stock", json!({"symbol": "BBCA"}));
    for kind in ["technical", "growth", "valuation", "risk"] {
        assert_fetched(&analysis[kind]);
    }

    let brokers = client.ok(
        "get_broker_summary",
        json!({"symbol": "BBCA", "date": "2026-10-16"}),
    );
    assert_fetched(&brokers);
    assert_eq!(brokers["source"], "ipot");
    assert_eq!(brokers["data"]["buyers"][0]["code"], "MG");
    assert_eq!(brokers["data"]["sellers"][0]["name"], "MANDIRI SEKURITAS");
    assert_eq!(brokers["data"]["foreign_net_value"], -2_300_000_000_000_i64);

    let bandar = client.ok(
        "analyze_bandar",
        json!({"symbols": ["BBCA", "BBRI", "ZZZZ"], "date": "2026-10-16", "top": 3}),
    );
    let reports = bandar["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 2);
    assert_fetched(&reports[0]);
    assert_eq!(reports[0]["data"]["top"], 3);
    assert_eq!(reports[0]["data"]["method"], "top_concentration_v1");
    assert!(
        reports[0]["data"]["imbalance_bps"].as_i64()
            >= reports[1]["data"]["imbalance_bps"].as_i64()
    );
    assert_eq!(bandar["failures"][0]["symbol"], "ZZZZ.JK");
    assert_eq!(bandar["failures"][0]["code"], "SYMBOLNOTFOUND");

    let flow = client.ok(
        "get_foreign_flow",
        json!({"symbol": "BBCA", "from": "2026-10-12", "to": "2026-10-16"}),
    );
    assert_fetched(&flow);
    assert_eq!(flow["source"], "ipot");
    assert_eq!(flow["data"]["days"].as_array().unwrap().len(), 5);
    assert_eq!(
        flow["data"]["days"][4]["foreign_sell_value"],
        4_000_000_000_000_i64
    );
    let idx_flow = client.ok(
        "get_foreign_flow",
        json!({"symbol": "BBCA", "from": "2026-10-12", "to": "2026-10-16", "source": "idx"}),
    );
    assert_eq!(idx_flow["source"], "idx");
    assert_eq!(idx_flow["data"]["days"][4]["close"], 5175);

    let compared = client.ok("compare_stocks", json!({"symbols": ["BBCA", "BBRI"]}));
    assert_eq!(compared["reports"].as_array().unwrap().len(), 2);
    assert_eq!(compared["failures"], json!([]));
}

#[test]
fn stockbit_index_codes_name_the_index_in_every_price_tool() {
    let mut client = Client::start(&[], false);

    let quotes = client.ok("get_quotes", json!({"symbols": ["IHSG", "^JKSE"]}));
    assert_eq!(
        quotes["quotes"].as_array().unwrap().len(),
        1,
        "IHSG and ^JKSE resolve to the same index and deduplicate"
    );
    let quote = &quotes["quotes"][0]["data"];
    assert_eq!(quote["symbol"], "^JKSE");
    assert_eq!(
        quote["price"].as_f64(),
        Some(5387.24),
        "an index level keeps its cents: {quote}"
    );
    assert_eq!(quote["change_pct"].as_f64(), Some(-0.478));

    let history = client.ok(
        "get_price_history",
        json!({"symbol": "IHSG", "period": "5d"}),
    );
    assert_eq!(history["data"][4]["close"].as_f64(), Some(5390.81));

    let day = client.ok("get_intraday", json!({"symbol": "IHSG", "tail": 1}));
    assert_eq!(day["data"]["quote"]["symbol"], "^JKSE");
    assert_eq!(day["data"]["quote"]["price"].as_f64(), Some(5387.9));

    let mut authed = Client::start_with_env(&[], false, &[("IDX_STOCKBIT_ACCESS_TOKEN", "test")]);
    let book = authed.ok("get_orderbook", json!({"symbol": "IHSG"}));
    assert_eq!(book["data"]["symbol"], "^JKSE");
    assert_eq!(book["data"]["price"].as_f64(), Some(5185.1));
    assert_eq!(book["data"]["prev_close"].as_f64(), Some(5863.78));
    assert_eq!(book["data"]["change"].as_f64(), Some(-678.67));
}

#[test]
fn intraday_is_stockbit_whichever_provider_and_empty_sessions_are_data() {
    let mut client = Client::start(&[], false);

    let day = client.ok("get_intraday", json!({"symbol": "BBCA"}));
    assert_fetched(&day);
    assert_eq!(day["source"], "stockbit");
    let quote = &day["data"]["quote"];
    assert_eq!(quote["symbol"], "BBCA.JK");
    assert_eq!(quote["market_status"], "close");
    assert!(
        quote.get("bid").is_none() && quote.get("offer").is_none(),
        "the closing book is not reported as a live one: {quote}"
    );
    assert_eq!(day["data"]["points"].as_array().unwrap().len(), 335);

    let tail = client.ok("get_intraday", json!({"symbol": "BBCA", "tail": 2}));
    let points = tail["data"]["points"].as_array().unwrap();
    assert_eq!(points.len(), 2);
    assert_eq!(points[1]["time"], "2026-10-22T16:14:00+07:00");

    let index = client.ok("get_intraday", json!({"symbol": "^JKSE", "tail": 5}));
    assert_eq!(
        index["data"]["quote"]["symbol"], "^JKSE",
        "an index takes no exchange suffix"
    );

    let suspended = client.ok("get_intraday", json!({"symbol": "MABA"}));
    assert_eq!(suspended["data"]["points"], json!([]));
    assert_eq!(
        suspended["data"]["quote"]["session_note"],
        "Stockbit lists the stock as suspended"
    );

    for (arguments, code) in [
        (json!({"symbol": "ZZZZ"}), "SYMBOLNOTFOUND"),
        (json!({"symbol": "BBCA", "tail": 0}), "INVALIDINPUT"),
        (json!({"symbol": "BBCA", "tail": 401}), "INVALIDINPUT"),
    ] {
        let (is_error, body) = client.call("get_intraday", arguments.clone());
        assert!(is_error, "{arguments}: {body}");
        assert_eq!(body["code"], code, "{arguments}: {body}");
    }
}

#[test]
fn stockbit_provider_quotes_carry_market_status_and_blocks_surface_once() {
    let mut client = Client::start_with_env(&[], false, &[("IDX_PROVIDER", "stockbit")]);
    let quotes = client.ok("get_quotes", json!({"symbols": ["BBCA"]}));
    assert_eq!(quotes["quotes"][0]["source"], "stockbit");
    assert_eq!(quotes["quotes"][0]["data"]["market_status"], "close");

    let partial = client.ok(
        "get_quotes",
        json!({"symbols": ["BBCA", "ZZZZ", "MABA.JK"]}),
    );
    let quotes = partial["quotes"].as_array().unwrap();
    assert_eq!(quotes.len(), 2, "{partial}");
    assert_eq!(quotes[0]["data"]["symbol"], "BBCA.JK");
    assert_eq!(quotes[1]["data"]["symbol"], "MABA.JK");
    assert_eq!(
        partial["failures"].as_array().unwrap().len(),
        1,
        "{partial}"
    );
    assert_eq!(partial["failures"][0]["symbol"], "ZZZZ.JK");
    assert_eq!(partial["failures"][0]["code"], "SYMBOLNOTFOUND");
    assert_eq!(partial["failures"][0]["error"], true);
    let (is_error, body) = client.call("get_quotes", json!({"symbols": ["ZZZZ", "NOPE"]}));
    assert!(
        is_error,
        "a call where every ticker fails is an error: {body}"
    );
    assert_eq!(body["code"], "SYMBOLNOTFOUND");

    let mut blocked = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_PROVIDER", "stockbit"),
            ("IDX_MOCK_STOCKBIT_STATUS", "403"),
        ],
    );
    let (is_error, body) = blocked.call("get_quotes", json!({"symbols": ["BBCA", "MABA"]}));
    assert!(is_error, "a refused client fails the whole call: {body}");
    assert_eq!(body["code"], "UPSTREAMBLOCKED");

    let mut blocked = Client::start_with_env(&[], false, &[("IDX_MOCK_STOCKBIT_STATUS", "403")]);
    let (is_error, body) = blocked.call("get_intraday", json!({"symbol": "BBCA"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "UPSTREAMBLOCKED");
    assert!(
        body["message"].as_str().unwrap().contains("does not retry"),
        "{body}"
    );
}

/// What idx works around reaches the agent as `warnings`, since it never
/// sees idx-mcp's stderr: a refused session that made history fall back to
/// yahoo, and a movements query cut short. A clean answer has none.
#[test]
fn workarounds_reach_the_agent_as_warnings() {
    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            TEST_SESSION,
            ("IDX_PROVIDER", "stockbit"),
            ("IDX_MOCK_STOCKBIT_STATUS", "401"),
        ],
    );
    let history = client.ok(
        "get_price_history",
        json!({"symbol": "BBCA", "period": "1mo"}),
    );
    assert_eq!(history["source"], "yahoo");
    let warnings = history["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("Stockbit rejected the session")
            && warnings[0]
                .as_str()
                .unwrap()
                .contains("falls back to yahoo"),
        "{warnings:?}"
    );
    let analysis = client.ok("analyze_stock", json!({"symbol": "BBCA"}));
    assert!(
        analysis["warnings"][0]
            .as_str()
            .unwrap()
            .contains("falls back to yahoo")
    );
    let (is_error, body) = client.call("get_orderbook", json!({"symbol": "BBCA"}));
    assert!(is_error && body["code"] == "AUTHERROR", "{body}");
    assert!(
        body.get("warnings").is_none(),
        "the next call starts with none of the last one's warnings: {body}"
    );

    let mut client = Client::start_with_env(
        &[],
        false,
        &[TEST_SESSION, ("IDX_MOCK_MOVEMENTS_FAIL_PAGE", "2")],
    );
    let partial = client.ok(
        "get_shareholder_movements",
        json!({"symbol": "BBCA", "pages": 3}),
    );
    assert_eq!(partial["data"]["incomplete"], "provider rate limited");
    assert!(
        partial["warnings"][0]
            .as_str()
            .unwrap()
            .contains("showing the 8 rows read before it")
    );

    let mut client = Client::start_with_env(&[], false, &[TEST_SESSION]);
    let clean = client.ok("get_shareholder_movements", json!({"symbol": "BBCA"}));
    assert!(clean.get("warnings").is_none(), "{clean}");
}

#[test]
fn a_session_yahoo_served_without_prices_is_a_warning_not_a_silent_gap() {
    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_PROVIDER", "yahoo"),
            (
                "IDX_MOCK_YAHOO_HISTORY_FIXTURE",
                "tests/fixtures/chart_bbca_with_gap.json",
            ),
        ],
    );
    for attempt in 0..2 {
        let history = client.ok(
            "get_price_history",
            json!({"symbol": "BBCA", "period": "3mo"}),
        );
        assert_eq!(
            history["data"].as_array().map(Vec::len),
            Some(1),
            "attempt {attempt}: {history}"
        );
        let warnings = history["warnings"]
            .as_array()
            .expect("a dropped session is never silent, even from cache");
        assert!(
            warnings.iter().any(|w| w
                .as_str()
                .is_some_and(|w| w.contains("dropped 1 OHLC row(s)") && w.contains("2024-03-02"))),
            "attempt {attempt}: {history}"
        );
    }
}

/// The sign-in tool answers at once. With no browser to open (the mock
/// provider never starts one), auto falls back to the page and says why; the
/// page takes the cookie the way the browser would, and stockbit_status
/// reports the sign-in finishing.
#[test]
fn stockbit_login_returns_a_page_that_takes_the_cookie() {
    let mut client = Client::start(&[], false);
    let login = client.ok("stockbit_login", json!({}));
    assert_eq!(login["method"], "page", "{login}");
    assert_eq!(login["state"], "waiting", "{login}");
    assert!(login["reason"].is_string(), "auto says why: {login}");
    let url = login["url"].as_str().expect("url").to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "{login}");
    assert!(
        login["listen"].as_str().unwrap().starts_with("127.0.0.1:"),
        "{login}"
    );
    assert_eq!(login["expires_in_secs"].as_u64().unwrap().div_ceil(60), 15);
    assert!(
        login["forward"].as_str().unwrap().starts_with("ssh -L "),
        "{login}"
    );
    assert_eq!(login["already_open"], false, "{login}");
    assert!(login["next"].as_str().unwrap().contains("stockbit_status"));

    let again = client.ok("stockbit_login", json!({}));
    assert_eq!(
        again["url"], login["url"],
        "a second call hands back the page that is already up"
    );
    assert_eq!(again["already_open"], true, "{again}");

    let waiting = client.ok("stockbit_status", json!({}));
    assert_eq!(waiting["logged_in"], false, "{waiting}");
    assert_eq!(waiting["sign_in"]["state"], "waiting", "{waiting}");

    let cookie = std::fs::read_to_string(
        core_dir().join("tests/fixtures/stockbit_exodus_credential_storage_cookie_constructed.txt"),
    )
    .expect("cookie fixture");
    let (status, body) = post(&url, cookie.trim());
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"ok\":true"), "{body}");

    let mut status = client.ok("stockbit_status", json!({}));
    for _ in 0..50 {
        if status["sign_in"]["state"] != "waiting" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        status = client.ok("stockbit_status", json!({}));
    }
    assert_eq!(status["logged_in"], true, "{status}");
    assert_eq!(
        status["sign_in"]["state"], "signed_in",
        "the sign-in's thread records the outcome just after the page answers: {status}"
    );

    let done = client.ok("stockbit_login", json!({}));
    assert_eq!(done["state"], "signed_in", "{done}");
    assert_eq!(
        done["method"], "existing",
        "now there is nothing to sign in to: {done}"
    );
}

#[test]
fn stockbit_login_hands_out_the_operators_public_address() {
    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_STOCKBIT_LOGIN_URL", "https://idx.example.ts.net/"),
            ("IDX_STOCKBIT_LOGIN_LISTEN", "127.0.0.1:0"),
        ],
    );
    let login = client.ok("stockbit_login", json!({}));
    let url = login["url"].as_str().expect("url");
    let secret_path = url
        .strip_prefix("https://idx.example.ts.net")
        .unwrap_or_else(|| panic!("the public address leads: {login}"));
    assert!(secret_path.starts_with("/login/"), "{login}");
    assert!(
        login.get("forward").is_none(),
        "nothing to forward: {login}"
    );
    assert!(
        login["next"].as_str().unwrap().contains("as it is"),
        "{login}"
    );
    assert!(login.get("warnings").is_none(), "{login}");

    let behind_the_proxy = format!("http://{}{secret_path}", login["listen"].as_str().unwrap());
    let cookie = std::fs::read_to_string(
        core_dir().join("tests/fixtures/stockbit_exodus_credential_storage_cookie_constructed.txt"),
    )
    .expect("cookie fixture");
    let (status, body) = post(&behind_the_proxy, cookie.trim());
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"ok\":true"), "{body}");
}

#[test]
fn stockbit_login_warns_when_the_page_listens_beyond_this_machine() {
    let mut client =
        Client::start_with_env(&[], false, &[("IDX_STOCKBIT_LOGIN_LISTEN", "0.0.0.0:0")]);
    let login = client.ok("stockbit_login", json!({}));
    assert!(login["listen"].as_str().unwrap().starts_with("0.0.0.0:"));
    assert!(login.get("forward").is_none(), "{login}");
    let warnings = login["warnings"].to_string();
    assert!(warnings.contains("beyond this machine"), "{login}");
}

#[test]
fn a_wrong_page_setting_is_named_in_the_error() {
    let mut client = Client::start_with_env(
        &[],
        false,
        &[("IDX_STOCKBIT_LOGIN_URL", "idx.example.ts.net")],
    );
    let (is_error, body) = client.call("stockbit_login", json!({}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "CONFIGERROR", "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("IDX_STOCKBIT_LOGIN_URL"),
        "{body}"
    );
}

#[test]
fn stockbit_login_with_the_browser_forced_fails_without_one() {
    let mut client = Client::start(&[], false);
    let (is_error, body) = client.call("stockbit_login", json!({"method": "browser"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "UNSUPPORTED", "{body}");
    let status = client.ok("stockbit_status", json!({}));
    assert!(status.get("sign_in").is_none(), "nothing started: {status}");
}

/// POSTs to the sign-in page the way its own script does.
fn post(url: &str, body: &str) -> (u16, String) {
    use std::io::Read;
    use std::net::TcpStream;

    let rest = url.trim_start_matches("http://");
    let (authority, path) = rest.split_once('/').expect("path");
    let mut stream = TcpStream::connect(authority).expect("connect to the page");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .expect("set a read timeout");
    write!(
        stream,
        "POST /{path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: text/plain\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .expect("send the request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read the response");
    let status = raw
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (
        status,
        raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_string(),
    )
}

#[test]
fn the_order_book_needs_a_session_and_status_never_shows_tokens() {
    let mut client = Client::start(&[], false);
    let status = client.ok("stockbit_status", json!({}));
    assert_eq!(status["logged_in"], false);
    let (is_error, body) = client.call("get_orderbook", json!({"symbol": "BBCA"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "AUTHERROR");

    let mut client = Client::start_with_env(&[], false, &[TEST_SESSION]);
    let status = client.ok("stockbit_status", json!({}));
    assert_eq!(status["logged_in"], true);
    assert!(!status.to_string().contains(TEST_SESSION.1));

    let book = client.ok("get_orderbook", json!({"symbol": "BBCA", "depth": 2}));
    assert_fetched(&book);
    assert_eq!(book["source"], "stockbit");
    let offers = book["data"]["offers"].as_array().unwrap();
    assert_eq!(offers.len(), 2);
    assert_eq!(
        offers[0],
        json!({"price": 5175, "shares": 264_462_500, "orders": 3284})
    );
    assert_eq!(book["data"]["foreign_net"], -2_329_493_087_500_i64);
    assert_eq!(book["data"]["market_status"], "STATE_NAME_MARKET_CLOSED");
    for depth in [0, 51] {
        let (is_error, body) =
            client.call("get_orderbook", json!({"symbol": "BBCA", "depth": depth}));
        assert!(is_error, "{body}");
        assert_eq!(body["code"], "INVALIDINPUT");
    }
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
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
fn stockbit_tokens_never_reach_a_result_or_a_file() {
    let token = TEST_SESSION.1;
    let calls = [
        ("stockbit_status", json!({})),
        ("get_orderbook", json!({"symbol": "BBCA"})),
        (
            "get_corporate_actions",
            json!({"symbol": "BBCA", "kinds": ["dividend"]}),
        ),
        ("get_corporate_calendar", json!({"kinds": ["dividend"]})),
        ("get_shareholder_movements", json!({"symbol": "BBCA"})),
    ];
    for failure in [None, Some(("IDX_MOCK_STOCKBIT_STATUS", "401"))] {
        let env: Vec<(&str, &str)> = std::iter::once(TEST_SESSION).chain(failure).collect();
        let mut client = Client::start_with_env(&[], false, &env);
        for (tool, arguments) in &calls {
            let result =
                client.request("tools/call", json!({"name": tool, "arguments": arguments}));
            assert!(
                !result.to_string().contains(token),
                "{tool} with {failure:?} shows the Stockbit token: {result}"
            );
        }
        let written = files_under(client._home.path());
        assert!(
            failure.is_some() || !written.is_empty(),
            "the calls cached their answers, so the scan reads real files"
        );
        for file in written {
            let bytes = std::fs::read(&file).expect("read a file idx-mcp wrote");
            assert!(
                !String::from_utf8_lossy(&bytes).contains(token),
                "{} holds the Stockbit token, which came only from the environment",
                file.display()
            );
        }
    }
}

const TOKEN_EXPIRED_IN_2001: &str =
    "eyJhbGciOiJub25lIn0.eyJleHAiOiAxMDAwMDAwMDAwLCAibm90ZSI6ICJleHBpcmVkIHRlc3QgdG9rZW4ifQ.c2ln";

#[test]
fn an_expired_session_is_not_logged_in_and_points_to_stockbit_login() {
    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_STOCKBIT_ACCESS_TOKEN", TOKEN_EXPIRED_IN_2001),
            ("IDX_STOCKBIT_REFRESH_TOKEN", TOKEN_EXPIRED_IN_2001),
        ],
    );
    let status = client.ok("stockbit_status", json!({}));
    assert_eq!(status["logged_in"], false, "{status}");
    assert_eq!(status["expired"], true, "{status}");
    assert!(status["refresh"]["expires_in_secs"].as_i64().unwrap() < 0);
    let next = status["next"].as_str().expect("next");
    assert!(
        next.contains("expired") && next.contains("stockbit_login"),
        "{next}"
    );

    let mut client = Client::start_with_env(
        &[],
        false,
        &[
            ("IDX_STOCKBIT_ACCESS_TOKEN", TOKEN_EXPIRED_IN_2001),
            TEST_SESSION,
        ],
    );
    let status = client.ok("stockbit_status", json!({}));
    assert_eq!(
        status["logged_in"], true,
        "a live refresh token renews an expired access token: {status}"
    );
    assert!(status.get("expired").is_none(), "{status}");
    assert!(status.get("next").is_none(), "{status}");
}

#[test]
fn session_errors_name_the_stockbit_login_tool_not_the_cli() {
    let mut none = Client::start(&[], false);
    let status = none.ok("stockbit_status", json!({}));
    assert!(status.get("expired").is_none(), "{status}");
    assert!(
        status["next"].as_str().unwrap().contains("stockbit_login"),
        "{status}"
    );
    let (is_error, missing) = none.call("get_orderbook", json!({"symbol": "BBCA"}));

    let mut refused = Client::start_with_env(
        &[],
        false,
        &[
            TEST_SESSION,
            ("IDX_PROVIDER", "stockbit"),
            ("IDX_MOCK_STOCKBIT_STATUS", "401"),
        ],
    );
    let (refused_is_error, rejected) = refused.call("get_orderbook", json!({"symbol": "BBCA"}));
    let history = refused.ok(
        "get_price_history",
        json!({"symbol": "BBCA", "period": "1mo"}),
    );

    assert!(is_error && refused_is_error, "{missing} {rejected}");
    for body in [&missing, &rejected] {
        assert_eq!(body["code"], "AUTHERROR", "{body}");
        let message = body["message"].as_str().unwrap();
        assert!(
            message.contains("call stockbit_login") && !message.contains("idx stockbit login"),
            "{message}"
        );
    }
    let warning = history["warnings"][0].as_str().unwrap();
    assert!(
        warning.contains("call stockbit_login") && !warning.contains("idx stockbit login"),
        "{warning}"
    );
}

fn plant_cached_book(client: &Client, book: &Value, age: chrono::Duration) {
    let path = client
        ._home
        .path()
        .join("cache/idx/stockbit-orderbook/BBCA.JK.json");
    std::fs::create_dir_all(path.parent().expect("cache entries sit in a directory"))
        .expect("create the cache directory");
    let entry = json!({
        "fetched_at": (chrono::Utc::now() - age).to_rfc3339(),
        "ttl_secs": 5,
        "schema_version": 1,
        "idx_version": env!("CARGO_PKG_VERSION"),
        "data": book,
    });
    std::fs::write(path, entry.to_string()).expect("write the cache entry");
}

#[test]
fn an_old_order_book_is_an_error_result_not_a_stale_answer() {
    let mut live = Client::start_with_env(&[], false, &[TEST_SESSION]);
    let book = live.ok("get_orderbook", json!({"symbol": "BBCA"}))["data"].clone();
    let twenty_days = chrono::Duration::days(20);

    let mut refused = Client::start_with_env(
        &[],
        false,
        &[TEST_SESSION, ("IDX_MOCK_STOCKBIT_STATUS", "401")],
    );
    for age in [twenty_days, chrono::Duration::minutes(5)] {
        plant_cached_book(&refused, &book, age);
        let (is_error, body) = refused.call("get_orderbook", json!({"symbol": "BBCA"}));
        assert!(
            is_error,
            "issue #99: a refused session at {age} must not answer: {body}"
        );
        assert_eq!(body["code"], "AUTHERROR", "{body}");
        assert!(body.get("data").is_none(), "{body}");
    }

    let mut unreachable =
        Client::start_with_env(&[], false, &[TEST_SESSION, ("IDX_MOCK_ERROR", "1")]);
    plant_cached_book(&unreachable, &book, twenty_days);
    let (is_error, body) = unreachable.call("get_orderbook", json!({"symbol": "BBCA"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{body}");

    plant_cached_book(&unreachable, &book, chrono::Duration::minutes(5));
    let stale = unreachable.ok("get_orderbook", json!({"symbol": "BBCA"}));
    assert_eq!(stale["stale"], true, "{stale}");
    assert_eq!(stale["data"], book);
    let warnings = stale["warnings"].to_string();
    assert!(warnings.contains("serving stale cache"), "{warnings}");
}

#[test]
fn analyze_bandar_and_foreign_flow_ask_a_down_ipot_once() {
    let scratch = tempdir::Dir::new();
    let log = scratch.path().join("broker-requests.log");
    let log_path = log.to_str().expect("a UTF-8 temp path");
    let mut client = Client::start_with_env(
        &[],
        false,
        &[("IDX_MOCK_ERROR", "1"), ("IDX_MOCK_BROKER_LOG", log_path)],
    );
    let requests = || {
        let count = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count();
        let _ = std::fs::remove_file(&log);
        count
    };

    let (is_error, body) = client.call(
        "analyze_bandar",
        json!({"symbols": ["BBCA", "BBRI", "TLKM", "ASII", "BMRI", "GOTO"]}),
    );
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{body}");
    assert_eq!(requests(), 1, "issue #1: one request, not one per ticker");

    let (is_error, body) = client.call("get_foreign_flow", json!({"symbol": "BBCA", "days": 20}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{body}");
    assert_eq!(
        requests(),
        0,
        "IPOT failed one call ago, so the flow does not ask it again"
    );

    let mut fresh = Client::start_with_env(
        &[],
        false,
        &[("IDX_MOCK_ERROR", "1"), ("IDX_MOCK_BROKER_LOG", log_path)],
    );
    let (is_error, body) = fresh.call("get_foreign_flow", json!({"symbol": "BBCA", "days": 20}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{body}");
    assert_eq!(requests(), 1, "the flow stops at its first session");
}

#[test]
fn a_down_ipot_is_asked_once_across_tool_calls() {
    let scratch = tempdir::Dir::new();
    let log = scratch.path().join("broker-requests.log");
    let log_path = log.to_str().expect("a UTF-8 temp path");
    let requests = || {
        let count = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count();
        let _ = std::fs::remove_file(&log);
        count
    };
    let env = [
        ("IDX_MOCK_IPOT_ERROR", "1"),
        ("IDX_MOCK_BROKER_LOG", log_path),
        ("IDX_MOCK_TODAY", "2026-10-18"),
    ];
    let flow = json!({"symbol": "BBCA", "days": 3});

    let mut local = Client::start_with_env(&[], false, &env);
    for call in 0..2 {
        let answer = local.ok("get_foreign_flow", flow.clone());
        assert_eq!(answer["source"], "idx", "call {call}: {answer}");
        assert_eq!(answer["data"]["days"].as_array().map(Vec::len), Some(3));
    }
    assert_eq!(
        requests(),
        1,
        "two flows fall back to idx on one IPOT request"
    );
    let mut ipot = flow.clone();
    ipot["source"] = json!("ipot");
    for (tool, arguments) in [
        ("get_foreign_flow", ipot),
        ("get_broker_summary", json!({"symbol": "BBRI"})),
        ("analyze_bandar", json!({"symbols": ["TLKM"]})),
    ] {
        let (is_error, body) = local.call(tool, arguments);
        assert!(is_error, "{tool}: {body}");
        assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{tool}: {body}");
        assert!(
            body["message"]
                .as_str()
                .is_some_and(|m| m.contains("answered HTTP 502") && m.contains("60 s")),
            "{tool}: IPOT's error, with the wait: {body}"
        );
    }
    assert_eq!(requests(), 0, "the cooldown answers without asking IPOT");

    let mut public = Client::start_with_env(&["--public"], false, &env);
    for call in 0..2 {
        let (is_error, body) = public.call("get_foreign_flow", flow.clone());
        assert!(is_error, "call {call}: {body}");
        assert_eq!(
            body["code"], "PROVIDERUNAVAILABLE",
            "a public server never reaches for idx: {body}"
        );
        assert!(body.get("warnings").is_none(), "{body}");
    }
    assert_eq!(requests(), 1);

    let http = HttpServer::start_with_env(&["--public"], false, &env);
    for call in 0..2 {
        let result = http.result(
            "tools/call",
            json!({"name": "get_foreign_flow", "arguments": flow.clone()}),
        );
        assert_eq!(result["isError"], true, "call {call}: {result}");
        assert_eq!(
            result["structuredContent"]["code"], "PROVIDERUNAVAILABLE",
            "a public HTTP server never reaches for idx: {result}"
        );
    }
    assert_eq!(requests(), 1);
}

#[test]
fn foreign_flow_without_a_source_falls_back_to_idx_while_ipot_is_down() {
    let range = json!({"symbol": "BBCA", "from": "2026-10-12", "to": "2026-10-16"});
    let mut local = Client::start_with_env(&[], false, &[("IDX_MOCK_IPOT_ERROR", "1")]);
    let flow = local.ok("get_foreign_flow", range.clone());
    assert_fetched(&flow);
    assert_eq!(flow["source"], "idx", "{flow}");
    assert_eq!(flow["data"]["source"], "idx", "{flow}");
    assert_eq!(flow["data"]["days"][4]["close"], 5175);
    let warnings = flow["warnings"]
        .as_array()
        .expect("a fallback is never silent");
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .is_some_and(|w| w.contains("IPOT") && w.contains("IDX"))),
        "{flow}"
    );

    let mut explicit = range.clone();
    explicit["source"] = json!("ipot");
    let (is_error, body) = local.call("get_foreign_flow", explicit);
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "PROVIDERUNAVAILABLE", "{body}");

    let mut public = Client::start_with_env(&["--public"], false, &[("IDX_MOCK_IPOT_ERROR", "1")]);
    let (is_error, body) = public.call("get_foreign_flow", range);
    assert!(is_error, "{body}");
    assert_eq!(
        body["code"], "PROVIDERUNAVAILABLE",
        "a public server never reaches for idx: {body}"
    );
    assert!(body.get("warnings").is_none(), "{body}");
}

#[test]
fn corporate_actions_need_a_session_and_keep_kinds_apart() {
    let mut client = Client::start(&[], false);
    let (is_error, body) = client.call("get_corporate_actions", json!({"symbol": "BBCA"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "AUTHERROR");

    let mut client = Client::start_with_env(
        &[],
        false,
        &[TEST_SESSION, ("IDX_MOCK_TODAY", "2026-11-03")],
    );
    let actions = client.ok(
        "get_corporate_actions",
        json!({"symbol": "BBCA", "kinds": ["dividend", "split"]}),
    );
    assert_fetched(&actions);
    assert_eq!(actions["source"], "stockbit");
    let rows = actions["data"].as_array().unwrap();
    assert_eq!(rows.len(), 40, "37 dividends and 3 splits");
    assert_eq!(rows[0]["kind"], "dividend");
    assert_eq!(rows[0]["date"], "2026-08-28");
    assert_eq!(rows[0]["cash_per_share"], 25.0);
    assert!(rows[0].get("ratio").is_none(), "absent fields are omitted");
    let split = rows.iter().find(|r| r["kind"] == "split").unwrap();
    assert_eq!(split["ratio"], json!({"old": 1, "new": 5}));

    let calendar = client.ok(
        "get_corporate_calendar",
        json!({"to": "2026-11-12", "kinds": ["rights", "dividend"]}),
    );
    let rows = calendar["data"].as_array().unwrap();
    assert_eq!(rows[0]["symbol"], "MGLV.JK");
    assert_eq!(rows[0]["price"], 8880);
    assert!(
        rows.windows(2)
            .all(|w| w[0]["date"].as_str() <= w[1]["date"].as_str())
    );

    let (is_error, body) = client.call(
        "get_corporate_actions",
        json!({"symbol": "BBCA", "kinds": ["rups"]}),
    );
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "INVALIDINPUT");
}

#[test]
fn shareholder_movements_page_and_filter() {
    let mut client = Client::start(&[], false);
    let (is_error, body) = client.call("get_shareholder_movements", json!({}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "AUTHERROR");

    let mut client = Client::start_with_env(&[], false, &[TEST_SESSION]);
    let market = client.ok("get_shareholder_movements", json!({"pages": 2}));
    assert_fetched(&market);
    assert_eq!(market["source"], "stockbit");
    let rows = market["data"]["movements"].as_array().unwrap();
    assert_eq!(rows.len(), 14, "8 rows on page 1, 6 on the last page");
    assert_eq!(market["data"]["more"], false);
    assert!(
        rows.windows(2)
            .all(|w| w[0]["date"].as_str() >= w[1]["date"].as_str()),
        "newest first"
    );

    let sells = client.ok(
        "get_shareholder_movements",
        json!({"action": "sell", "source": "ksei", "holder_id": "1000004481", "pages": 3}),
    );
    let rows = sells["data"]["movements"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["symbol"] == "ATLA"
        && r["action"] == "sell"
        && r["shares_change"].as_i64() < Some(0)
        && r["price_estimated"] == true));

    let bbca = client.ok("get_shareholder_movements", json!({"symbol": "bbca"}));
    assert_eq!(bbca["data"]["more"], true, "BBCA has a second page");
    assert_eq!(bbca["data"]["movements"][0]["roles"], json!(["director"]));

    for bad in [
        json!({"action": "dividend"}),
        json!({"source": "bing"}),
        json!({"holder_id": "RUDI"}),
        json!({"pages": 11}),
        json!({"from": "2026-11-02", "to": "2026-11-01"}),
    ] {
        let (is_error, body) = client.call("get_shareholder_movements", bad.clone());
        assert!(is_error, "{bad} -> {body}");
        assert_eq!(body["code"], "INVALIDINPUT", "{bad} -> {body}");
    }
}

#[test]
fn errors_carry_cli_codes() {
    let mut client = Client::start(&[], false);

    let (is_error, body) = client.call(
        "get_price_history",
        json!({"symbol": "BBCA", "period": "7y"}),
    );
    assert!(is_error);
    assert_eq!(body["code"], "INVALIDINPUT");
    assert_eq!(body["error"], true);

    let (is_error, body) = client.call("screen_stocks", json!({"filter": "cheap"}));
    assert!(is_error);
    assert_eq!(body["code"], "INVALIDINPUT");

    for (tool, arguments) in [
        ("get_quotes", json!({"symbols": []})),
        ("compare_stocks", json!({"symbols": []})),
        ("get_company", json!({"symbol": "BBCA", "sections": []})),
        ("analyze_stock", json!({"symbol": "BBCA", "kinds": []})),
        (
            "get_broker_summary",
            json!({"symbol": "BBCA", "date": "2026-10-16", "from": "2026-10-12"}),
        ),
        (
            "get_broker_summary",
            json!({"symbol": "BBCA", "date": "2026-10-16", "board": "dark"}),
        ),
        ("analyze_bandar", json!({"symbols": ["BBCA"], "top": 4})),
        ("analyze_bandar", json!({"symbols": []})),
        ("get_foreign_flow", json!({"symbol": "BBCA", "days": 61})),
        (
            "get_foreign_flow",
            json!({"symbol": "BBCA", "source": "rti"}),
        ),
        (
            "get_foreign_flow",
            json!({"symbol": "BBCA", "days": 3, "from": "2026-10-12"}),
        ),
    ] {
        let (is_error, body) = client.call(tool, arguments);
        assert!(is_error, "{tool}: {body}");
        assert_eq!(body["code"], "INVALIDINPUT", "{tool}");
    }

    let many: Vec<String> = (0..21).map(|i| format!("S{i}")).collect();
    for (tool, arguments) in [
        ("get_quotes", json!({"symbols": many})),
        ("screen_stocks", json!({"limit": 201})),
        ("screen_stocks", json!({"limit": 0})),
        ("get_quotes", json!({"symbols": ["../../REPORT"]})),
    ] {
        let (is_error, body) = client.call(tool, arguments.clone());
        assert!(is_error, "{tool} {arguments}: {body}");
        assert_eq!(body["code"], "INVALIDINPUT", "{tool} {arguments}");
    }
    let repeated = vec!["BBCA"; 50];
    let quotes = client.ok("get_quotes", json!({"symbols": repeated}));
    assert_eq!(
        quotes["quotes"].as_array().unwrap().len(),
        1,
        "duplicates collapse instead of counting against the cap"
    );

    let status = client.ok("ownership_status", json!({}));
    assert_eq!(status["populated"], false);
    let (is_error, body) = client.call("get_shareholders", json!({"ticker": "BBCA"}));
    assert!(is_error);
    assert_eq!(body["code"], "NOMARKETDATA");
    assert!(
        body["message"].as_str().unwrap().contains("--allow-sync"),
        "on an empty ownership database, investor tools point at the sync path"
    );
}

#[test]
fn input_errors_name_tool_arguments_not_cli_flags() {
    let mut client = Client::start(&[], true);
    let inverted = "from date 2026-10-16 is after to date 2026-10-12";
    for (tool, arguments, expected) in [
        (
            "get_broker_summary",
            json!({"symbol": "BBCA", "from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "analyze_bandar",
            json!({"symbols": ["BBCA"], "from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "get_foreign_flow",
            json!({"symbol": "BBCA", "from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "get_corporate_calendar",
            json!({"from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "get_shareholder_movements",
            json!({"symbol": "BBCA", "from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "get_ownership_changes",
            json!({"from": "2026-10-16", "to": "2026-10-12"}),
            inverted,
        ),
        (
            "analyze_bandar",
            json!({
                "symbols": ["BBCA"],
                "date": "2026-10-16",
                "investor": "foreign",
                "board": "regular"
            }),
            "bandar for foreign investors needs board all",
        ),
    ] {
        let (is_error, body) = client.call(tool, arguments.clone());
        assert!(is_error, "{tool} {arguments}: {body}");
        assert_eq!(body["code"], "INVALIDINPUT", "{tool} {arguments}: {body}");
        let message = body["message"].as_str().expect("an error message");
        assert!(message.contains(expected), "{tool} {arguments}: {message}");
        assert!(
            !message.contains("--"),
            "{tool} {arguments}: an agent has no CLI flags to pass: {message}"
        );
    }

    let mut yahoo = Client::start_with_env(&[], false, &[("IDX_PROVIDER", "yahoo")]);
    let (is_error, body) = yahoo.call(
        "get_company",
        json!({"symbol": "BBCA", "sections": ["profile"]}),
    );
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "UNSUPPORTED", "{body}");
    let message = body["message"].as_str().expect("an error message");
    assert!(message.contains("msn provider"), "{message}");
    assert!(!message.contains("--"), "{message}");
}

#[test]
fn an_index_has_no_fundamentals_or_company_data() {
    let mut client = Client::start(&[], false);

    let analysis = client.ok("analyze_stock", json!({"symbol": "IHSG"}));
    assert_fetched(&analysis["technical"]);
    for kind in ["growth", "valuation", "risk"] {
        let error = &analysis["errors"][kind];
        assert_eq!(error["code"], "UNSUPPORTED", "{kind}: {analysis}");
        assert_eq!(
            error["message"], "unsupported: ^JKSE: indices do not have fundamentals",
            "{kind}"
        );
    }

    for (section, what) in [
        ("profile", "profiles"),
        ("financials", "financial statements"),
        ("earnings", "earnings"),
        ("sentiment", "sentiment"),
        ("insights", "insights"),
        ("news", "news"),
    ] {
        let (is_error, body) = client.call(
            "get_company",
            json!({"symbol": "^JKSE", "sections": [section]}),
        );
        assert!(is_error, "{section}: {body}");
        assert_eq!(body["code"], "UNSUPPORTED", "{section}: {body}");
        assert_eq!(
            body["message"],
            format!("unsupported: ^JKSE: indices do not have {what}")
        );
    }

    for (symbol, resolved) in [
        ("IHSG", "^JKSE"),
        ("^JKSE", "^JKSE"),
        ("LQ45", "^JKLQ45"),
        ("^JKLQ45", "^JKLQ45"),
    ] {
        for arguments in [
            json!({"symbol": symbol}),
            json!({"symbol": symbol, "sections": ["profile", "news"]}),
            json!({"symbol": symbol, "sections": ["news", "insights"]}),
        ] {
            let (is_error, body) = client.call("get_company", arguments.clone());
            assert!(is_error, "{arguments}: {body}");
            assert_eq!(body["code"], "UNSUPPORTED", "{arguments}: {body}");
            let message = body["message"].as_str().expect("an error message");
            assert!(
                message.starts_with(&format!("unsupported: {resolved}: indices do not have ")),
                "{arguments}: {message}"
            );
        }
    }

    let compared = client.ok("compare_stocks", json!({"symbols": ["BBCA", "IHSG"]}));
    assert_eq!(compared["reports"].as_array().unwrap().len(), 1);
    assert_eq!(compared["failures"][0]["symbol"], "^JKSE");
    assert_eq!(compared["failures"][0]["code"], "UNSUPPORTED");
}

#[test]
fn ownership_tools_read_the_local_database() {
    let mut client = Client::start(&[], true);

    let status = client.ok("ownership_status", json!({}));
    assert_eq!(status["populated"], true);
    assert_eq!(status["latest_as_of_date"], "2026-08-31");
    assert_eq!(status["releases"].as_array().unwrap().len(), 3);
    assert!(
        status["latest_age_days"].as_i64().unwrap() > 35,
        "the seeded release is from August 2026: {status}"
    );
    assert_eq!(status["newer_release_expected"], true, "{status}");
    assert!(
        status["next"]
            .as_str()
            .unwrap()
            .contains("idx ownership sync"),
        "without --allow-sync the user refreshes it: {status}"
    );

    let mut pinned = Client::start_with_env(&[], true, &[("IDX_MOCK_TODAY", "2026-09-01")]);
    let status = pinned.ok("ownership_status", json!({}));
    assert_eq!(
        status["latest_age_days"], 1,
        "the age is measured on the WIB date: {status}"
    );
    assert_eq!(status["newer_release_expected"], false, "{status}");
    assert!(
        client.instructions.contains("idx ownership sync")
            && !client.instructions.contains("call ownership_sync"),
        "{}",
        client.instructions
    );

    let mut syncing = Client::start(&["--allow-sync"], true);
    let status = syncing.ok("ownership_status", json!({}));
    assert!(
        status["next"]
            .as_str()
            .unwrap()
            .contains("call ownership_sync"),
        "{status}"
    );
    assert!(
        syncing
            .instructions
            .contains("ownership_sync before answering"),
        "{}",
        syncing.instructions
    );

    let holders = client.ok("get_shareholders", json!({"ticker": "bbca"}));
    assert_eq!(holders["ticker"]["code"], "BBCA");
    assert!(!holders["holders"].as_array().unwrap().is_empty());
    for suffixed in ["BBCA.JK", "bbca.jk"] {
        assert_eq!(
            client.ok("get_shareholders", json!({ "ticker": suffixed })),
            holders,
            "the market tools' `.JK` suffix names the same ticker: {suffixed}"
        );
    }

    let (is_error, body) = client.call("get_shareholders", json!({"ticker": "ZZZZ"}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "SYMBOLNOTFOUND", "{body}");

    let (is_error, body) = client.call(
        "get_investor_holdings",
        json!({"entity": "ZZZZZZNOTANINVESTOR"}),
    );
    assert!(is_error, "{body}");
    assert_eq!(
        body["code"], "SYMBOLNOTFOUND",
        "an unknown investor is not found, not a parse failure: {body}"
    );

    let holdings = client.ok("get_investor_holdings", json!({"entity": "DWIMURIA"}));
    assert!(
        !holdings["holdings"].as_array().unwrap().is_empty(),
        "{holdings}"
    );

    let found = client.ok("search_investors", json!({"query": "DWIMURIA"}));
    assert!(!found["entities"].as_array().unwrap().is_empty(), "{found}");
    assert!(
        holdings.get("warnings").is_none(),
        "the only match is not ambiguous: {holdings}"
    );

    let found = client.ok("search_investors", json!({"query": "salim anthoni"}));
    assert_eq!(
        found["entities"][0]["canonical_name"], "ANTHONI SALIM",
        "words match in any order: {found}"
    );

    let ambiguous = client.ok("get_investor_holdings", json!({"entity": "thohir"}));
    assert_eq!(
        ambiguous["entity"]["canonical_name"], "GARIBALDI THOHIR",
        "{ambiguous}"
    );
    let warnings = ambiguous["warnings"].to_string();
    assert!(
        warnings.contains("TRINUGRAHA THOHIR") && warnings.contains("search_investors"),
        "the agent learns which other investors match: {ambiguous}"
    );
    let exact = client.ok("get_investor_holdings", json!({"entity": "anthoni salim"}));
    assert_eq!(exact["entity"]["canonical_name"], "ANTHONI SALIM");
    assert!(exact.get("warnings").is_none(), "{exact}");

    let all = client.ok(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27"}),
    );
    let total = all["total"].as_u64().unwrap();
    assert!(total > 1, "{all}");
    let ticker = all["changes"][0]["ticker_code"]
        .as_str()
        .unwrap()
        .to_string();

    let limited = client.ok(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27", "limit": 1}),
    );
    assert_eq!(limited["total"], total);
    assert_eq!(limited["changes"].as_array().unwrap().len(), 1);
    assert_eq!(limited["next_offset"], 1);

    let mut paged = Vec::new();
    let mut offset = Some(0);
    while let Some(next) = offset {
        let page = client.ok(
            "get_ownership_changes",
            json!({"from": "2026-01-30", "to": "2026-02-27", "limit": 2, "offset": next}),
        );
        paged.extend(page["changes"].as_array().unwrap().iter().cloned());
        assert_eq!(
            page["summary"], all["summary"],
            "offset {next}: the summary covers all rows, so every page carries the same one"
        );
        offset = page["next_offset"].as_u64();
    }
    assert_eq!(
        paged.len() as u64,
        total,
        "pages cover every row exactly once"
    );
    assert_eq!(
        &paged,
        all["changes"].as_array().unwrap(),
        "pages cover every row exactly once"
    );
    let deltas: Vec<_> = paged
        .iter()
        .map(|row| row["delta_bps"].as_i64().unwrap().abs())
        .collect();
    assert!(
        deltas.windows(2).all(|pair| pair[0] >= pair[1]),
        "largest change first: {deltas:?}"
    );

    let by_type = all["summary"]["by_type"].as_object().unwrap();
    assert_eq!(
        by_type.values().map(|n| n.as_u64().unwrap()).sum::<u64>(),
        total
    );
    assert!(all["summary"]["tickers"].as_u64().unwrap() >= 1, "{all}");

    for past in [total, total + 5] {
        let page = client.ok(
            "get_ownership_changes",
            json!({"from": "2026-01-30", "to": "2026-02-27", "offset": past}),
        );
        assert_eq!(page["total"], total, "offset {past}");
        assert_eq!(
            page["changes"].as_array().unwrap().len(),
            0,
            "offset {past}: past the end is an empty last page, not an error"
        );
        assert!(page["next_offset"].is_null(), "offset {past}: {page}");
    }

    for (from, to) in [
        ("", "2026-02-27"),
        ("1999-01-01", "2026-02-27"),
        ("2026-02-27", "2026-01-30"),
        ("2026-01-30", "2026-01-30"),
    ] {
        let (is_error, body) =
            client.call("get_ownership_changes", json!({"from": from, "to": to}));
        assert!(
            is_error,
            "{from}..{to}: bad, unknown or reversed dates are errors, not everyone-is-new: {body}"
        );
        assert_eq!(body["code"], "INVALIDINPUT", "{from}..{to}: {body}");
    }
    let (is_error, body) = client.call("get_investor_holdings", json!({"entity": "  "}));
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "INVALIDINPUT", "{body}");

    let (is_error, body) = client.call(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27", "limit": 301}),
    );
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "INVALIDINPUT");
    assert!(body.to_string().contains("offset"), "{body}");

    let one = client.ok(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27", "ticker": ticker.to_lowercase()}),
    );
    let rows = one["changes"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row["ticker_code"] == ticker.as_str()));

    let unchanged = client.ok(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27", "ticker": "BBCA"}),
    );
    assert_eq!(unchanged["total"], 0, "{unchanged}");
    assert_eq!(unchanged["changes"], json!([]), "{unchanged}");

    let (is_error, body) = client.call(
        "get_ownership_changes",
        json!({"from": "2026-01-30", "to": "2026-02-27", "ticker": "ZZZZ"}),
    );
    assert!(
        is_error,
        "an unknown ticker is not an empty change list: {body}"
    );
    assert_eq!(body["code"], "SYMBOLNOTFOUND", "{body}");
}

const STOCKBIT_TOOLS: [&str; 7] = [
    "get_corporate_actions",
    "get_corporate_calendar",
    "get_intraday",
    "get_orderbook",
    "get_shareholder_movements",
    "stockbit_login",
    "stockbit_status",
];

#[test]
fn public_mode_withholds_stockbit_and_sync_and_keeps_flow_on_ipot() {
    let mut client = Client::start(&["--public"], true);
    let expected: Vec<&str> = TOOLS
        .into_iter()
        .filter(|tool| !STOCKBIT_TOOLS.contains(tool))
        .collect();
    assert_eq!(client.tool_names(), expected);
    for withheld in STOCKBIT_TOOLS.into_iter().chain(["ownership_sync"]) {
        let refused = client.message("tools/call", json!({"name": withheld, "arguments": {}}));
        assert_eq!(
            refused["error"]["code"], -32602,
            "{withheld} answered: {refused}"
        );
    }
    for local_only in [
        "Stockbit",
        "stockbit",
        "ownership_sync",
        "idx ownership sync",
    ] {
        assert!(
            !client.instructions.contains(local_only),
            "{local_only}: {}",
            client.instructions
        );
    }

    let (is_error, body) = client.call(
        "get_foreign_flow",
        json!({"symbol": "BBCA", "from": "2026-10-12", "to": "2026-10-16", "source": "idx"}),
    );
    assert!(is_error, "{body}");
    assert_eq!(body["code"], "UNSUPPORTED", "{body}");
    let flow = client.ok(
        "get_foreign_flow",
        json!({"symbol": "BBCA", "from": "2026-10-12", "to": "2026-10-16"}),
    );
    assert_eq!(flow["source"], "ipot");

    let status = client.ok("ownership_status", json!({}));
    assert_eq!(status["populated"], true, "{status}");
    if let Some(next) = status.get("next").and_then(Value::as_str) {
        assert!(!next.contains("idx ownership sync"), "{next}");
    }
}

#[test]
fn public_tool_list_names_nothing_the_server_withholds() {
    let mut public = Client::start(&["--public"], false);
    let tools = public.request("tools/list", json!({}))["tools"].clone();
    let listed = tools.to_string();
    for withheld in [
        "Stockbit",
        "stockbit",
        "get_orderbook",
        "ownership_sync",
        "local server",
        "does not need IPOT",
        "does not need it",
    ] {
        assert!(!listed.contains(withheld), "{withheld}: {listed}");
    }
    let flow = tools
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == "get_foreign_flow"))
        .expect("get_foreign_flow is listed");
    assert_eq!(
        flow["inputSchema"]["properties"]["source"]["enum"],
        json!(["ipot"]),
        "{flow}"
    );

    let mut local = Client::start(&[], false);
    let listed = local.request("tools/list", json!({}))["tools"].to_string();
    for named in [
        "get_orderbook, with a Stockbit session",
        "a local server answers",
    ] {
        assert!(listed.contains(named), "a local server keeps {named:?}");
    }
}

#[test]
fn ownership_status_shows_the_database_path_only_off_public_mode() {
    for args in [vec![], vec!["--allow-sync"]] {
        let mut local = Client::start(&args, true);
        let status = local.ok("ownership_status", json!({}));
        let db_path = status["db_path"].as_str().unwrap_or_default();
        assert!(db_path.ends_with("ownership.db"), "{args:?}: {status}");
    }

    for seed in [true, false] {
        let mut public = Client::start(&["--public"], seed);
        let status = public.ok("ownership_status", json!({}));
        assert_eq!(status["populated"], seed, "{status}");
        assert!(status.get("db_path").is_none(), "{status}");
        assert!(!status.to_string().contains("ownership.db"), "{status}");
    }
}

#[test]
fn public_mode_refuses_the_stockbit_provider_and_http_flags_need_http() {
    let home = tempdir::Dir::new();
    for (args, env, expected) in [
        (
            vec!["--public"],
            vec![("IDX_PROVIDER", "stockbit")],
            "--public forbids the stockbit provider",
        ),
        (
            vec!["--public"],
            vec![("IDX_HISTORY_PROVIDER", "stockbit")],
            "--public forbids the stockbit provider",
        ),
        (
            vec!["--public", "--allow-sync"],
            vec![],
            "cannot be used with",
        ),
        (
            vec!["--rate-limit-per-min", "5"],
            vec![],
            "--rate-limit-per-min needs --transport http",
        ),
    ] {
        let output = idx_mcp(home.path(), &env)
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .expect("run idx-mcp");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
}

struct HttpServer {
    child: Child,
    mcp: String,
    metrics: Option<String>,
    _home: tempdir::Dir,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

impl HttpServer {
    fn start(args: &[&str], seed: bool) -> Self {
        Self::start_with_env(args, seed, &[])
    }

    fn start_with_env(args: &[&str], seed: bool, env: &[(&str, &str)]) -> Self {
        let home = tempdir::Dir::new();
        if seed {
            seed_ownership_db(&home.path().join("data/idx/ownership.db"));
        }
        let mut child = idx_mcp(home.path(), env)
            .args(["--transport", "http", "--listen", "127.0.0.1:0"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn idx-mcp");
        let mut stderr = BufReader::new(child.stderr.take().expect("stderr is piped"));
        let wants_metrics = args.contains(&"--metrics-listen");
        let (mut mcp, mut metrics) = (None, None);
        while mcp.is_none() || (wants_metrics && metrics.is_none()) {
            let mut line = String::new();
            let read = stderr.read_line(&mut line).expect("read stderr");
            assert!(read > 0, "idx-mcp exited before it listened");
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("idx-mcp: MCP on http://") {
                mcp = rest.strip_suffix("/mcp").map(str::to_string);
            } else if let Some(rest) = line.strip_prefix("idx-mcp: metrics on http://") {
                metrics = rest.strip_suffix("/metrics").map(str::to_string);
            }
        }
        std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
        Self {
            child,
            mcp: mcp.expect("the MCP address"),
            metrics,
            _home: home,
        }
    }

    fn rpc(&self, id: u64, method: &str, params: Value, headers: &[(&str, &str)]) -> Reply {
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut all = vec![
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
            ("MCP-Protocol-Version", "2025-11-25"),
        ];
        all.extend_from_slice(headers);
        http(&self.mcp, "POST", "/mcp", &all, &body.to_string())
    }

    fn result(&self, method: &str, params: Value) -> Value {
        let reply = self.rpc(1, method, params, &[]);
        assert_eq!(reply.status, 200, "{method}: {}", reply.body);
        let message = reply.json();
        assert!(message.get("error").is_none(), "{method}: {message}");
        message["result"].clone()
    }

    fn metrics(&self) -> String {
        let address = self.metrics.as_deref().expect("--metrics-listen was given");
        let reply = http(address, "GET", "/metrics", &[], "");
        assert_eq!(reply.status, 200);
        reply.body
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(authority: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    use std::io::Read;
    use std::net::TcpStream;

    let mut stream = TcpStream::connect(authority).expect("connect to idx-mcp");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .expect("set a read timeout");
    let extra: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n{extra}\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .expect("send the request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read the response");
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    Reply {
        status,
        headers,
        body: body.to_string(),
    }
}

fn metric(text: &str, series: &str) -> u64 {
    text.lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_else(|| panic!("{series} missing:\n{text}"))
}

#[test]
fn http_transport_serves_mcp_health_and_private_metrics() {
    let server = HttpServer::start(&["--metrics-listen", "127.0.0.1:0"], true);

    let init = server.result(
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }),
    );
    assert_eq!(init["serverInfo"]["name"], "idx-mcp");
    assert!(
        init["instructions"]
            .as_str()
            .is_some_and(|text| text.contains("stockbit_login"))
    );

    let listed = server.result("tools/list", json!({}));
    let mut names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("a tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.sort();
    assert_eq!(names, TOOLS);

    let called = server.result(
        "tools/call",
        json!({"name": "get_quotes", "arguments": {"symbols": ["BBCA"]}}),
    );
    assert_ne!(called["isError"], true, "{called}");
    let quote = &called["structuredContent"]["quotes"][0];
    assert_fetched(quote);
    assert_eq!(quote["data"]["symbol"], "BBCA.JK");

    let health = http(&server.mcp, "GET", "/healthz", &[], "");
    assert_eq!(health.status, 200);
    let health = health.json();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(health["ownership_populated"], true);
    assert_eq!(health["latest_release"], "2026-08-31");

    assert_eq!(http(&server.mcp, "GET", "/metrics", &[], "").status, 404);
    let metrics = server.metrics();
    assert_eq!(
        metric(
            &metrics,
            "idx_mcp_tool_calls_total{tool=\"get_quotes\",status=\"ok\"}"
        ),
        1
    );
    assert_eq!(
        metric(
            &metrics,
            "idx_mcp_tool_duration_seconds_count{tool=\"get_quotes\"}"
        ),
        1
    );
    for series in [
        "idx_mcp_coalesced_total",
        "idx_mcp_rate_limited_total",
        "idx_mcp_active_calls",
    ] {
        assert_eq!(metric(&metrics, series), 0, "{series}");
    }
    let lookup = quote["source"].as_str().expect("a quote source");
    assert_eq!(
        metric(
            &metrics,
            &format!(
                "idx_mcp_cache_lookups_total{{source=\"{lookup}\",bucket=\"{lookup}-quote\",outcome=\"fetched\"}}"
            )
        ),
        1
    );
    for family in [
        "idx_mcp_cache_lookups_total",
        "idx_mcp_upstream_failures_total",
        "idx_mcp_upstream_rate_limited_total",
    ] {
        assert!(
            metrics.contains(&format!("# TYPE {family} counter")),
            "{family} missing:\n{metrics}"
        );
    }
}

#[test]
fn http_public_mode_lists_no_stockbit_tool() {
    let server = HttpServer::start(&["--public"], false);
    let listed = server.result("tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("a tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names.len(), TOOLS.len() - STOCKBIT_TOOLS.len());
    assert!(names.iter().all(|name| !STOCKBIT_TOOLS.contains(name)));
    let health = http(&server.mcp, "GET", "/healthz", &[], "").json();
    assert_eq!(health["ownership_populated"], false);
    assert!(health["latest_release"].is_null(), "{health}");
}

#[test]
fn http_rate_limit_answers_429_per_client() {
    let server = HttpServer::start(
        &[
            "--rate-limit-per-min",
            "2",
            "--trust-cf-ip",
            "--metrics-listen",
            "127.0.0.1:0",
        ],
        false,
    );
    let from = |ip| server.rpc(1, "tools/list", json!({}), &[("CF-Connecting-IP", ip)]);
    assert_eq!(from("198.51.100.7").status, 200);
    assert_eq!(from("198.51.100.7").status, 200);
    let refused = from("198.51.100.7");
    assert_eq!(refused.status, 429, "{}", refused.body);
    let wait: u64 = refused
        .header("Retry-After")
        .and_then(|value| value.parse().ok())
        .expect("a Retry-After header in seconds");
    assert!((1..=30).contains(&wait), "{wait}");
    assert_eq!(refused.json()["code"], "RATELIMITED");
    assert_eq!(from("198.51.100.8").status, 200);
    assert_eq!(http(&server.mcp, "GET", "/healthz", &[], "").status, 200);
    assert_eq!(metric(&server.metrics(), "idx_mcp_rate_limited_total"), 1);

    let untrusting = HttpServer::start(&["--rate-limit-per-min", "2"], false);
    let statuses: Vec<u16> = ["198.51.100.1", "198.51.100.2", "198.51.100.3"]
        .into_iter()
        .map(|ip| {
            untrusting
                .rpc(1, "tools/list", json!({}), &[("CF-Connecting-IP", ip)])
                .status
        })
        .collect();
    assert_eq!(
        statuses,
        [200, 200, 429],
        "without --trust-cf-ip the peer counts"
    );
}

#[test]
fn http_coalesces_identical_read_only_calls() {
    let server = std::sync::Arc::new(HttpServer::start(
        &["--metrics-listen", "127.0.0.1:0"],
        false,
    ));
    let callers: Vec<_> = (0..8)
        .map(|n| {
            let server = std::sync::Arc::clone(&server);
            let arguments = match n % 2 {
                0 => json!({"symbols": ["BBCA", "BBRI"]}),
                _ => serde_json::from_str(r#"{"symbols":["BBCA","BBRI"]}"#).expect("JSON"),
            };
            std::thread::spawn(move || {
                server.result(
                    "tools/call",
                    json!({"name": "get_quotes", "arguments": arguments}),
                )
            })
        })
        .collect();
    let answers: Vec<Value> = callers
        .into_iter()
        .map(|caller| caller.join().expect("caller thread"))
        .collect();
    for answer in &answers {
        assert_ne!(answer["isError"], true, "{answer}");
        assert_eq!(answer["structuredContent"], answers[0]["structuredContent"]);
    }

    let other = server.result(
        "tools/call",
        json!({"name": "get_quotes", "arguments": {"symbols": ["TLKM"]}}),
    );
    assert_eq!(
        other["structuredContent"]["quotes"][0]["data"]["symbol"],
        "TLKM.JK"
    );

    let metrics = server.metrics();
    assert_eq!(
        metric(
            &metrics,
            "idx_mcp_tool_calls_total{tool=\"get_quotes\",status=\"ok\"}"
        ),
        9
    );
    assert_eq!(
        metric(
            &metrics,
            "idx_mcp_tool_duration_seconds_count{tool=\"get_quotes\"}"
        ),
        2,
        "eight identical calls and one other ran twice:\n{metrics}"
    );
    assert_eq!(metric(&metrics, "idx_mcp_coalesced_total"), 7);
}

#[cfg(unix)]
#[test]
fn http_shutdown_lets_an_in_flight_call_finish() {
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    let upstream = TcpListener::bind("127.0.0.1:0").expect("bind the manifest server");
    let manifest = format!(
        "http://{}/manifest.json",
        upstream.local_addr().expect("manifest address")
    );
    let mut server = HttpServer::start_with_env(
        &["--allow-sync"],
        false,
        &[("IDX_OWNERSHIP_SNAPSHOT_MANIFEST", &manifest)],
    );
    let mcp = server.mcp.clone();
    let call = std::thread::spawn(move || {
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "ownership_sync", "arguments": {}}});
        http(
            &mcp,
            "POST",
            "/mcp",
            &[
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
                ("MCP-Protocol-Version", "2025-11-25"),
            ],
            &body.to_string(),
        )
    });
    let (mut fetch, _) = upstream
        .accept()
        .expect("ownership_sync asks for its manifest");
    let mut request = [0u8; 4096];
    let _ = fetch.read(&mut request);

    let terminated = std::process::Command::new("kill")
        .args(["-TERM", &server.child.id().to_string()])
        .status()
        .expect("run kill");
    assert!(terminated.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(&server.mcp).is_ok() {
        assert!(
            Instant::now() < deadline,
            "idx-mcp kept accepting after SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    fetch
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
        .expect("answer the manifest request");
    drop(fetch);
    let reply = call.join().expect("caller thread");
    assert_eq!(
        reply.status, 200,
        "the call in flight at SIGTERM finishes instead of being cut off: {}",
        reply.body
    );
    let message = reply.json();
    assert_eq!(message["id"], 7, "{message}");
    assert_eq!(message["result"]["isError"], true, "{message}");
    assert_eq!(
        message["result"]["structuredContent"]["code"], "PARSEERROR",
        "{message}"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    let exited = loop {
        if let Some(status) = server.child.try_wait().expect("poll idx-mcp") {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "idx-mcp did not exit after draining"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(exited.success(), "{exited:?}");
}

/// A temporary directory removed on drop (no extra dependency).
mod tempdir {
    use super::*;

    pub struct Dir(PathBuf);

    impl Dir {
        pub fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "idx-mcp-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temp directory");
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
