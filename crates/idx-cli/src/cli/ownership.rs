use std::path::PathBuf;

use clap::{Args, Subcommand};
use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL};
use serde::Serialize;

use crate::config::IdxConfig;
use crate::output::json;
use crate::output::style::Paint;
use crate::output::table::format_idr;
use crate::output::text::{cell, painted, terminal_safe};
use idx_core::error::IdxError;
use idx_core::investor::{
    ConcentrationRank, HolderSource, ImportSource, Investor, parse_report_family,
};
use idx_core::movements::types::{ActionFilter, MovementQuery, MovementSource};
use idx_core::ownership::graph;
use idx_core::ownership::remote::DataPagePolicy;
use idx_core::ownership::snapshot;
use idx_core::ownership::types::{ChangeType, FlowSignal, HolderRow, OwnershipSource};
use idx_core::{CachePolicy, Idx};

#[derive(Debug, Args)]
#[command(
    about = "Ownership intelligence (KSEI + Bing)",
    long_about = "Ownership intelligence (KSEI + Bing).\n\nPreferred bootstrap path:\n  1. Run `idx ownership sync` to install or refresh a maintained SQLite snapshot.\n  2. If no snapshot manifest is available, run `idx ownership discover` and then `idx ownership import --url <pdf-url>`.\n  3. Local `.xlsx`, `.pdf`, `.zip`, and `.txt` imports remain available for manual or fallback workflows.",
    after_help = "Examples:\n  idx ownership sync\n  idx ownership sync --manifest /path/to/ownership-snapshot-manifest.json\n  idx ownership discover --limit 1\n  idx ownership import --url <pdf-url>\n  idx ownership releases"
)]
pub struct OwnershipCmd {
    #[command(subcommand)]
    pub command: OwnershipCommand,
}

#[derive(Debug, Subcommand)]
pub enum OwnershipCommand {
    #[command(
        about = "Discover the latest IDX-hosted ownership report URLs",
        after_help = "Examples:\n  idx ownership discover --limit 1\n  idx ownership discover --family all --limit 6\n  idx ownership discover --list-file list.json   # IDX's file list, saved from a browser\n\nUse this when no snapshot manifest is available and you need a direct XLSX or PDF URL for `idx ownership import --url`."
    )]
    Discover(DiscoverArgs),
    #[command(
        about = "Import ownership data directly from source files",
        long_about = "Import ownership data directly from source files.\n\nPrefer `idx ownership sync` for normal bootstrap/update flows. Use `import` when you need a direct PDF import from IDX discovery output, a local PDF, or a local KSEI archive fallback file.",
        after_help = "Examples:\n  idx ownership import --url <pdf-url-from-discover>\n  idx ownership import --file /path/to/peng-2026-08-00017-satu-persen.xlsx\n  idx ownership import --file peng-2026-10-00029-satu-persen.xlsx --source-url <its-xlsx-url>\n  idx ownership import --file /path/to/ksei.pdf\n  idx ownership import --file /path/to/BalanceposEfek20260227.zip"
    )]
    Import(ImportArgs),
    #[command(
        about = "Install or refresh a maintained ownership SQLite snapshot",
        long_about = "Install or refresh a maintained ownership SQLite snapshot.\n\nThis is the normal bootstrap/update path for ownership data.\n\nManifest lookup order:\n  1. `--manifest`\n  2. `IDX_OWNERSHIP_SNAPSHOT_MANIFEST`\n  3. `ownership.snapshot_manifest` in config",
        after_help = "Examples:\n  idx ownership sync\n  idx ownership sync --manifest /path/to/ownership-snapshot-manifest.json\n  IDX_OWNERSHIP_SNAPSHOT_MANIFEST=https://example.com/latest.json idx ownership sync\n\nIf none of the above are set, `ownership sync` falls back to the built-in published manifest URL."
    )]
    Sync(SyncArgs),
    /// Show all holders for a ticker (KSEI + Bing combined).
    Ticker(TickerArgs),
    /// Show all holdings for an entity across tickers.
    #[command(
        after_help = "Examples:\n  idx ownership entity \"ASTRA INTERNATIONAL\"\n  idx ownership search astra   # list candidates first"
    )]
    Entity(EntityArgs),
    /// Search entities by name or KSEI alias.
    #[command(
        long_about = "Search entities by name or KSEI alias.\n\nMatches canonical names and the raw names KSEI prints (e.g. `PT ASTRA INTERNATIONAL TBK`) that contain every word of the query in any order, case-insensitively. Ranked: exact name, exact alias, prefix, the whole query in order, then the words in any order.",
        after_help = "Examples:\n  idx ownership search astra\n  idx ownership search \"PT ASTRA INTERNATIONAL TBK\" --limit 5"
    )]
    Search(SearchArgs),
    /// Rank entities by cross-ownership breadth.
    CrossHolders(CrossHolderArgs),
    /// Rank tickers by ownership concentration.
    Concentration(ConcentrationArgs),
    /// Show Bing institutional flow for a ticker.
    Flow(FlowArgs),
    /// Diff two KSEI releases.
    #[command(
        long_about = "Diff two KSEI releases: new, exited, increased, and decreased holders.\n\nBoth dates must be imported releases (`idx ownership releases` lists them), with --from before --to. A holder's accounts in a ticker are summed, so an investor with several accounts compares by its total stake.",
        after_help = "Examples:\n  idx ownership releases\n  idx ownership changes --from 2026-08-31 --to 2026-09-30\n  idx ownership changes --from 2026-08-31 --to 2026-09-30 --ticker BBCA"
    )]
    Changes(ChangesArgs),
    #[command(
        about = "Insider and major holder buys and sells, as reported (Stockbit login)",
        long_about = "Reported changes in holders' stakes from your own Stockbit session (`idx \
stockbit login`), newest first: IDX insider disclosures (directors, commissioners and other \
insiders, any size, with the trade price) and KSEI's changes of holders at 5% and above (Stockbit \
estimates their price). One stock's, or the whole market's without SYMBOL. Each page is 50 rows \
and one request; answers are cached for an hour.\n\nThese are filings, not signals: a share \
plan shows as many insiders buying at one price, and a row appears days after the change.",
        after_help = "Examples:\n  idx ownership movements BBCA\n  idx ownership movements --action sell --source ksei\n  idx ownership movements --from 2026-10-01 --to 2026-10-31 --pages 5\n  idx ownership movements --holder 1000004481   # one holder's history (HOLDER ID column)"
    )]
    Movements(MovementsArgs),
    /// Ownership network graph.
    Graph(GraphArgs),
    /// Manual entity resolution workflow.
    Resolve(ResolveArgs),
    /// List imported KSEI releases.
    Releases,
}

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    /// Report family to discover: above1 (default), all, above5, or investor-type.
    #[arg(long, default_value = "above1")]
    pub family: String,
    /// Maximum number of discovered report URLs to print.
    #[arg(long, default_value_t = 6)]
    pub limit: usize,
    /// Fail if the IDX data page cannot be read, instead of warning and listing older announcements. The newest above-1% reports are only on that page.
    #[arg(long)]
    pub require_data_page: bool,
    /// Read the IDX data page's file list from this saved JSON instead of fetching anything; repeatable. For when IDX challenges curl: open https://www.idx.co.id/primary/list/id/perusahaan-tercatat/data-kepemilikan-saham?lang=id&start=0&length=9999 in a browser and save it.
    #[arg(long, value_name = "FILE")]
    pub list_file: Vec<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Direct URL to a remote above-1% XLSX or PDF, typically from `ownership discover`.
    #[arg(long)]
    pub url: Option<String>,
    /// Path to a local ownership file: above-1% XLSX or PDF (primary), ZIP/TXT archive (fallback).
    #[arg(long)]
    pub file: Option<PathBuf>,
    /// With --file: the XLSX or PDF URL the file was downloaded from, recorded as the release's source_url as --url would.
    #[arg(long)]
    pub source_url: Option<String>,
    /// Fetch Bing institutional data for these symbols.
    #[arg(long, value_delimiter = ',')]
    pub fetch_bing: Option<Vec<String>>,
    /// Re-import even if the release SHA-256 has already been seen.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Snapshot manifest location (URL or local path). If omitted, idx falls back through env/config and then the published default URL.
    #[arg(long)]
    pub manifest: Option<String>,
    /// Replace the local DB even when it is already current or newer than the snapshot.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct TickerArgs {
    pub symbol: String,
    #[arg(long, default_value = "all")]
    pub source: String,
}

#[derive(Debug, Args)]
pub struct EntityArgs {
    /// Entity name or part of one, case-insensitive; the best match is shown, and a warning names other matches.
    pub name: String,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    /// Name, KSEI alias, or part of one.
    pub query: String,
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
}

#[derive(Debug, Args)]
pub struct CrossHolderArgs {
    #[arg(long, default_value_t = 20)]
    pub top: usize,
    #[arg(long, default_value_t = 2)]
    pub min_tickers: usize,
}

#[derive(Debug, Args)]
pub struct ConcentrationArgs {
    #[arg(long, default_value = "hhi")]
    pub by: String,
    #[arg(long, default_value_t = 20)]
    pub top: usize,
}

#[derive(Debug, Args)]
pub struct FlowArgs {
    pub symbol: String,
}

#[derive(Debug, Args)]
pub struct ChangesArgs {
    /// Earlier release date, YYYY-MM-DD.
    #[arg(long)]
    pub from: String,
    /// Later release date, YYYY-MM-DD.
    #[arg(long)]
    pub to: String,
    /// Only this ticker's changes (e.g. BBCA or bbca.jk).
    #[arg(long, value_name = "SYMBOL")]
    pub ticker: Option<String>,
}

#[derive(Debug, Args)]
pub struct MovementsArgs {
    /// Single ticker symbol (e.g. BBCA); omit for the whole market.
    pub symbol: Option<String>,
    /// First day, YYYY-MM-DD.
    #[arg(long)]
    pub from: Option<String>,
    /// Last day, YYYY-MM-DD; with --from, at most 365 days after it.
    #[arg(long)]
    pub to: Option<String>,
    /// One holder's movements, by the id in the HOLDER ID column.
    #[arg(long = "holder", value_name = "ID")]
    pub holder_id: Option<String>,
    /// Only this kind of movement.
    #[arg(long, value_enum)]
    pub action: Option<ActionFilter>,
    /// Only IDX insider disclosures or KSEI 5% holder changes.
    #[arg(long, value_enum)]
    pub source: Option<MovementSource>,
    /// Pages of 50 rows to read (1-10).
    #[arg(long, default_value_t = 1)]
    pub pages: u32,
}

#[derive(Debug, Args)]
pub struct GraphArgs {
    /// Ticker code or entity name to start from.
    pub root: String,
    /// Traversal depth (default 2).
    #[arg(long, default_value_t = 2)]
    pub depth: usize,
    /// Output format: table or dot (Graphviz).
    #[arg(long, default_value = "table")]
    pub format: String,
}

#[derive(Debug, Args)]
pub struct ResolveArgs {
    #[command(subcommand)]
    pub command: ResolveCommand,
}

#[derive(Debug, Subcommand)]
pub enum ResolveCommand {
    /// List unresolved or low-confidence entity aliases.
    Unresolved {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Manually map a raw investor name to a canonical entity name.
    Map {
        /// The raw name as it appears in the data.
        alias: String,
        /// The canonical entity name to map to.
        entity: String,
    },
    /// Merge two entities (keep first, merge second into it).
    Merge {
        /// Entity ID to keep.
        keep: i64,
        /// Entity ID to merge and delete.
        merge: i64,
    },
}

pub fn handle(
    cmd: &OwnershipCommand,
    config: &IdxConfig,
    offline: bool,
    no_cache: bool,
) -> Result<(), IdxError> {
    let investor = Investor::new(&config.core);
    let inv = &investor;
    match cmd {
        OwnershipCommand::Discover(args) => handle_discover(inv, args, config),
        OwnershipCommand::Import(args) => handle_import(inv, args, config),
        OwnershipCommand::Sync(args) => handle_sync(inv, args, config),
        OwnershipCommand::Ticker(args) => handle_ticker(inv, args, config),
        OwnershipCommand::Entity(args) => handle_entity(inv, args, config),
        OwnershipCommand::Search(args) => handle_search(inv, args, config),
        OwnershipCommand::CrossHolders(args) => handle_cross_holders(inv, args, config),
        OwnershipCommand::Concentration(args) => handle_concentration(inv, args, config),
        OwnershipCommand::Flow(args) => handle_flow(inv, args, config),
        OwnershipCommand::Changes(args) => handle_changes(inv, args, config),
        OwnershipCommand::Movements(args) => {
            handle_movements(args, config, CachePolicy::from_flags(offline, no_cache)?)
        }
        OwnershipCommand::Graph(args) => handle_graph(inv, args, config),
        OwnershipCommand::Resolve(args) => handle_resolve(inv, args, config),
        OwnershipCommand::Releases => handle_releases(inv, config),
    }
}

fn handle_sync(investor: &Investor, args: &SyncArgs, config: &IdxConfig) -> Result<(), IdxError> {
    let result = investor.sync(args.manifest.as_deref(), args.force)?;

    if config.output.is_json() {
        return json::print_json(&result);
    }

    match result.action {
        snapshot::OwnershipSyncAction::Installed => {
            println!(
                "Installed ownership snapshot {} ({} release(s), {} tickers) into {}.",
                result.latest_as_of_date.format("%Y-%m-%d"),
                result.release_count,
                result.ticker_count,
                terminal_safe(&result.db_path)
            );
        }
        snapshot::OwnershipSyncAction::Updated => {
            println!(
                "Updated ownership snapshot to {} ({} release(s), {} tickers) in {}.",
                result.latest_as_of_date.format("%Y-%m-%d"),
                result.release_count,
                result.ticker_count,
                terminal_safe(&result.db_path)
            );
        }
        snapshot::OwnershipSyncAction::Refreshed => {
            println!(
                "Refreshed ownership snapshot {} in {}.",
                result.latest_as_of_date.format("%Y-%m-%d"),
                terminal_safe(&result.db_path)
            );
        }
        snapshot::OwnershipSyncAction::NoChange
        | snapshot::OwnershipSyncAction::SkippedNewer
        | snapshot::OwnershipSyncAction::SkippedDiverged => {
            println!("{}", terminal_safe(&result.reason));
        }
    }

    Ok(())
}

fn handle_discover(
    investor: &Investor,
    args: &DiscoverArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    if args.limit == 0 {
        return Err(IdxError::InvalidInput(
            "--limit must be greater than 0".to_string(),
        ));
    }

    let family = parse_report_family(&args.family)?;
    let data_page = if args.require_data_page {
        DataPagePolicy::Required
    } else {
        DataPagePolicy::BestEffort
    };
    let reports = if args.list_file.is_empty() {
        investor.discover(family, args.limit, data_page)?
    } else {
        investor.discover_from_list_files(&args.list_file, family, args.limit)?
    };

    if config.output.is_json() {
        return json::print_json(&reports);
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "DATE", "FAMILY", "STATUS", "KIND", "FILE", "TITLE", "URL",
        ]);

    for report in reports {
        table.add_row(vec![
            cell(report.publish_date.split('T').next().unwrap_or("-")),
            cell(report.family.label()),
            cell(report.status.label()),
            cell(if report.is_attachment {
                "attachment"
            } else {
                "main"
            }),
            cell(report.original_filename.unwrap_or_else(|| "-".to_string())),
            cell(report.title),
            cell(report.pdf_url),
        ]);
    }

    println!("{table}");
    Ok(())
}

fn handle_ticker(
    investor: &Investor,
    args: &TickerArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let source: HolderSource = args.source.parse()?;
    let data = investor.ticker(&args.symbol, source)?;

    if config.output.is_json() {
        return json::print_json(&data);
    }

    println!(
        "{} {}  KSEI={}  Bing={}",
        "Ownership:".bold(),
        terminal_safe(&data.ticker.code).bold(),
        data.ksei_as_of
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "-".to_string()),
        terminal_safe(&data.bing_as_of.unwrap_or_else(|| "-".to_string()))
    );

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "RANK", "SOURCE", "INVESTOR", "TYPE", "L/F", "SHARES", "%", "SIGNAL",
        ]);

    for h in &data.holders {
        table.add_row(vec![
            cell(h.rank),
            cell(match h.source {
                OwnershipSource::Ksei => "KSEI",
                OwnershipSource::Bing => "BING",
            }),
            cell(&h.name),
            cell(h.investor_type.clone().unwrap_or_else(|| "-".to_string())),
            cell(match h.locality {
                Some(idx_core::ownership::types::Locality::Local) => "L",
                Some(idx_core::ownership::types::Locality::Foreign) => "F",
                None => "-",
            }),
            cell(format_idr(h.shares)),
            cell(format_bps(h.percentage_bps)),
            painted(format_signal(h.signal)),
        ]);
    }
    println!("{table}");

    println!(
        "{} top1={}  top3={}  hhi={}  free_float={}  holders={}",
        "Concentration:".bold(),
        format_bps(data.concentration.top1_bps),
        format_bps(data.concentration.top3_bps),
        data.concentration.hhi,
        format_bps(data.concentration.free_float_bps),
        data.concentration.holder_count
    );

    Ok(())
}

fn handle_entity(
    investor: &Investor,
    args: &EntityArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let data = investor.entity(&args.name)?;

    if config.output.is_json() {
        return json::print_json(&data);
    }

    println!(
        "{} {}",
        "Entity:".bold(),
        terminal_safe(&data.entity.canonical_name).bold()
    );
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["TICKER", "SOURCE", "SHARES", "%", "REPORT_DATE"]);

    for row in &data.holdings {
        table.add_row(vec![
            cell(&row.ticker.code),
            cell(match row.source {
                OwnershipSource::Ksei => "KSEI",
                OwnershipSource::Bing => "BING",
            }),
            cell(format_idr(row.shares)),
            cell(format_bps(row.percentage_bps)),
            cell(row.report_date.format("%Y-%m-%d").to_string()),
        ]);
    }
    println!("{table}");
    println!("{} {}", "Total tickers:".bold(), data.ticker_count);

    Ok(())
}

fn handle_search(
    investor: &Investor,
    args: &SearchArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let entities = investor.search(&args.query, args.limit)?;

    if config.output.is_json() {
        return json::print_json(&entities);
    }

    if entities.is_empty() {
        println!(
            "No entities found for query: {}",
            terminal_safe(&args.query)
        );
        return Ok(());
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["ENTITY", "TYPE", "COUNTRY"]);

    for entity in &entities {
        table.add_row(vec![
            cell(&entity.canonical_name),
            cell(
                entity
                    .entity_type
                    .clone()
                    .unwrap_or_else(|| "-".to_string()),
            ),
            cell(entity.country.clone().unwrap_or_else(|| "-".to_string())),
        ]);
    }
    println!("{table}");
    Ok(())
}

fn handle_cross_holders(
    investor: &Investor,
    args: &CrossHolderArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let rows = investor.cross_holders(args.min_tickers, args.top)?;

    if config.output.is_json() {
        return json::print_json(&rows);
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["RANK", "ENTITY", "TICKERS", "TOTAL_BPS"]);

    for (i, row) in rows.iter().enumerate() {
        table.add_row(vec![
            cell(i + 1),
            cell(&row.entity.canonical_name),
            cell(row.ticker_count),
            cell(format_bps(row.total_bps)),
        ]);
    }

    println!("{table}");
    Ok(())
}

fn handle_concentration(
    investor: &Investor,
    args: &ConcentrationArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let by: ConcentrationRank = args.by.parse()?;
    let rows = investor.concentration(by, args.top)?;

    if config.output.is_json() {
        return json::print_json(&rows);
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec![
            "RANK",
            "TICKER",
            "TOP1%",
            "TOP3%",
            "HHI",
            "FREE_FLOAT%",
            "HOLDERS",
        ]);

    for (idx, (ticker, m)) in rows.iter().enumerate() {
        table.add_row(vec![
            cell(idx + 1),
            cell(ticker),
            cell(format_bps(m.top1_bps)),
            cell(format_bps(m.top3_bps)),
            cell(m.hhi),
            cell(format_bps(m.free_float_bps)),
            cell(m.holder_count),
        ]);
    }

    println!("{table}");
    Ok(())
}

fn handle_flow(investor: &Investor, args: &FlowArgs, config: &IdxConfig) -> Result<(), IdxError> {
    let symbol = args.symbol.trim().to_uppercase();
    let flow = investor.flow(&symbol)?;
    let Some(flow) = flow else {
        if config.output.is_json() {
            return json::print_json(&serde_json::json!({
                "period": null,
                "top_buyers": [],
                "top_sellers": [],
                "new_positions": [],
                "exited": [],
            }));
        }
        println!(
            "No institutional flow data available for {}.",
            terminal_safe(&symbol)
        );
        return Ok(());
    };

    if config.output.is_json() {
        return json::print_json(&flow);
    }

    println!(
        "{} {} ({})",
        "Flow:".bold(),
        terminal_safe(&symbol).bold(),
        terminal_safe(&flow.period)
    );
    print_flow_section("TOP BUYERS", &flow.top_buyers);
    print_flow_section("TOP SELLERS", &flow.top_sellers);
    print_flow_section("NEW POSITIONS", &flow.new_positions);
    print_flow_section("EXITED", &flow.exited);
    Ok(())
}

fn print_flow_section(title: &str, rows: &[HolderRow]) {
    println!("\n{}", title.bold());
    if rows.is_empty() {
        println!("-");
        return;
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["RANK", "INVESTOR", "SHARES", "%", "SIGNAL"]);

    for (i, row) in rows.iter().enumerate() {
        table.add_row(vec![
            cell(i + 1),
            cell(&row.name),
            cell(format_idr(row.shares)),
            cell(format_bps(row.percentage_bps)),
            painted(format_signal(row.signal)),
        ]);
    }
    println!("{table}");
}

fn handle_graph(investor: &Investor, args: &GraphArgs, config: &IdxConfig) -> Result<(), IdxError> {
    let (nodes, edges) = investor.graph(&args.root, args.depth)?;

    if config.output.is_json() {
        #[derive(Serialize)]
        struct GraphOutput<'a> {
            nodes: &'a [idx_core::ownership::types::GraphNode],
            edges: &'a [idx_core::ownership::types::GraphEdge],
        }
        return json::print_json(&GraphOutput {
            nodes: &nodes,
            edges: &edges,
        });
    }

    match args.format.trim().to_lowercase().as_str() {
        "table" => {
            print!(
                "{}",
                terminal_safe(&graph::format_graph_text(&nodes, &edges))
            );
            Ok(())
        }
        "dot" => {
            print!(
                "{}",
                terminal_safe(&graph::format_graph_dot(&nodes, &edges))
            );
            Ok(())
        }
        other => Err(IdxError::InvalidInput(format!(
            "invalid --format '{other}', expected table|dot"
        ))),
    }
}

fn handle_changes(
    investor: &Investor,
    args: &ChangesArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    let changes = investor.changes(&args.from, &args.to, args.ticker.as_deref())?;

    if config.output.is_json() {
        return json::print_json(&changes);
    }

    if changes.is_empty() {
        let scope = args
            .ticker
            .as_deref()
            .map(|ticker| format!(" for {}", terminal_safe(&ticker.trim().to_uppercase())))
            .unwrap_or_default();
        println!(
            "No changes found{scope} between {} and {}.",
            args.from.trim(),
            args.to.trim()
        );
        return Ok(());
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["TICKER", "ENTITY", "CHANGE", "OLD%", "NEW%", "DELTA%"]);

    for row in changes {
        table.add_row(vec![
            cell(row.ticker_code),
            cell(row.entity_name),
            painted(format_change_type(row.change_type)),
            cell(
                row.old_bps
                    .map(format_bps)
                    .unwrap_or_else(|| "-".to_string()),
            ),
            cell(
                row.new_bps
                    .map(format_bps)
                    .unwrap_or_else(|| "-".to_string()),
            ),
            cell(format_signed_bps(row.delta_bps)),
        ]);
    }

    println!("{table}");
    Ok(())
}

fn handle_movements(
    args: &MovementsArgs,
    config: &IdxConfig,
    policy: CachePolicy,
) -> Result<(), IdxError> {
    let mut query = MovementQuery::from_args(
        args.symbol.as_deref(),
        args.from.as_deref(),
        args.to.as_deref(),
        args.holder_id.as_deref(),
        args.pages,
    )?;
    query.action = args.action;
    query.source = args.source;
    let idx = Idx::new(config.core.clone())?;
    let list = idx.movements().list(&query, policy)?;
    let symbol = match &query.symbol {
        Some(symbol) => Some(idx_core::api::resolve_symbol(
            symbol,
            &config.core.exchange,
        )?),
        None => None,
    };
    crate::output::render_shareholder_movements(
        symbol.as_deref(),
        &list.data,
        query.pages,
        &config.output,
        config.no_color,
    )
}

fn handle_resolve(
    investor: &Investor,
    args: &ResolveArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    match &args.command {
        ResolveCommand::Unresolved { limit } => {
            let rows = investor.unresolved(*limit)?;

            if config.output.is_json() {
                return json::print_json(&rows);
            }

            if rows.is_empty() {
                println!("No unresolved or low-confidence aliases found.");
                return Ok(());
            }

            let mut table = Table::new();
            table
                .load_preset(UTF8_FULL)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec![
                    "RAW_NAME",
                    "SOURCE",
                    "TICKER",
                    "CURRENT_ENTITY",
                    "CONFIDENCE",
                ]);

            for row in rows {
                table.add_row(vec![
                    cell(row.raw_name),
                    cell(row.source),
                    cell(row.ticker_code),
                    cell(row.current_entity.unwrap_or_else(|| "-".to_string())),
                    cell(
                        row.confidence
                            .map(|v| format!("{v:.2}"))
                            .unwrap_or_else(|| "-".to_string()),
                    ),
                ]);
            }
            println!("{table}");
            Ok(())
        }
        ResolveCommand::Map { alias, entity } => {
            investor.map_alias(alias, entity)?;
            if config.output.is_json() {
                return json::print_json(&serde_json::json!({
                    "action": "mapped",
                    "alias": alias,
                    "entity": entity,
                }));
            }
            println!(
                "Mapped alias '{}' -> '{}'.",
                terminal_safe(alias),
                terminal_safe(entity)
            );
            Ok(())
        }
        ResolveCommand::Merge { keep, merge } => {
            let merged = investor.merge_entities(*keep, *merge)?;
            let alias_updates = merged.alias_updates;
            let ksei_updates = merged.ksei_holdings_updates;
            let bing_updates = merged.bing_holdings_updates;

            if config.output.is_json() {
                return json::print_json(&serde_json::json!({
                    "action": "merged",
                    "keep": keep,
                    "merge": merge,
                    "alias_updates": alias_updates,
                    "ksei_holdings_updates": ksei_updates,
                    "bing_holdings_updates": bing_updates,
                }));
            }

            println!(
                "Merged entity {merge} into {keep} (aliases: {alias_updates}, ksei_holdings: {ksei_updates}, bing_holdings: {bing_updates})."
            );
            Ok(())
        }
    }
}

fn handle_import(
    investor: &Investor,
    args: &ImportArgs,
    config: &IdxConfig,
) -> Result<(), IdxError> {
    if args.file.is_none() && args.url.is_none() && args.fetch_bing.is_none() {
        return Err(IdxError::InvalidInput(
            "provide one of: --file, --url, or --fetch-bing".to_string(),
        ));
    }

    if args.file.is_some() && args.url.is_some() {
        return Err(IdxError::InvalidInput(
            "--file and --url are mutually exclusive".to_string(),
        ));
    }

    if args.source_url.is_some() && args.file.is_none() {
        return Err(IdxError::InvalidInput(
            "--source-url needs --file".to_string(),
        ));
    }

    if args.fetch_bing.as_ref().is_some_and(|symbols| {
        symbols
            .iter()
            .flat_map(|value| value.split(','))
            .any(|value| !value.trim().is_empty())
    }) {
        return Err(IdxError::Unsupported(
            "--fetch-bing import is not implemented yet".to_string(),
        ));
    }

    let source = match (&args.file, &args.url) {
        (Some(path), _) => ImportSource::File(path.clone()),
        (None, Some(url)) => ImportSource::Url(url.clone()),
        (None, None) => return Ok(()),
    };
    let result = match (&source, &args.source_url) {
        (ImportSource::File(path), Some(source_url)) => {
            investor.import_file_from(path, source_url, args.force)?
        }
        _ => investor.import(&source, args.force)?,
    };

    if config.output.is_json() {
        return json::print_json(&result);
    }

    match result.as_of_date.as_deref() {
        None => println!(
            "Release already imported (sha256: {}). Use --force to re-import.",
            result.sha256
        ),
        Some(as_of_date) => println!(
            "Imported {} rows for {} tickers (as of {}).",
            result.inserted_rows, result.ticker_count, as_of_date
        ),
    }

    Ok(())
}

fn handle_releases(investor: &Investor, config: &IdxConfig) -> Result<(), IdxError> {
    let releases = investor.releases()?;

    if config.output.is_json() {
        return json::print_json(&releases);
    }

    if releases.is_empty() {
        println!("No ownership releases imported yet.");
        return Ok(());
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["AS_OF", "ROWS", "SHA256", "SOURCE", "IMPORTED_AT"]);

    for r in releases {
        table.add_row(vec![
            cell(r.as_of_date.format("%Y-%m-%d").to_string()),
            cell(r.row_count),
            cell(r.sha256),
            cell(r.source_url.unwrap_or_else(|| "-".to_string())),
            cell(r.imported_at),
        ]);
    }

    println!("{table}");
    Ok(())
}

fn format_bps(bps: i64) -> String {
    format!("{:.2}%", bps as f64 / 100.0)
}

fn format_signal(signal: Option<FlowSignal>) -> String {
    match signal {
        Some(FlowSignal::Buyer) => "BUYER".green().to_string(),
        Some(FlowSignal::Seller) => "SELLER".red().to_string(),
        Some(FlowSignal::NewPosition) => "NEW".blue().to_string(),
        Some(FlowSignal::Exited) => "EXITED".yellow().to_string(),
        Some(FlowSignal::Holder) => "HOLDER".to_string(),
        None => "-".to_string(),
    }
}

fn format_change_type(change_type: ChangeType) -> String {
    match change_type {
        ChangeType::New => "NEW".green().to_string(),
        ChangeType::Exited => "EXITED".red().to_string(),
        ChangeType::Increased => "INCREASED".green().to_string(),
        ChangeType::Decreased => "DECREASED".red().to_string(),
    }
}

fn format_signed_bps(bps: i64) -> String {
    let pct = bps as f64 / 100.0;
    if bps > 0 {
        format!("+{pct:.2}%")
    } else {
        format!("{pct:.2}%")
    }
}
