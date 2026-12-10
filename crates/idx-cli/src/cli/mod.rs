pub mod cache;
pub mod config;
#[cfg(feature = "ownership")]
pub mod ownership;
pub mod stockbit;
pub mod stocks;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use idx_core::config::ProviderKind;

use crate::output::OutputSetting;

#[derive(Debug, Clone, ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

#[derive(Debug, Parser)]
#[command(
    name = "idx",
    bin_name = "idx",
    version,
    disable_version_flag = true,
    about = "CLI tool for Indonesian stock market (IDX) analysis",
    long_about = "idx-cli is a Rust command-line tool for Indonesian stock market (IDX) analysis.\nIt supports quote lookup, historical data, local caching, and output formats for both humans and AI agents."
)]
pub struct Cli {
    #[arg(
        short,
        long,
        value_enum,
        global = true,
        help = "Output format [default: json; auto = table on a terminal, json when piped]"
    )]
    pub output: Option<OutputSetting>,
    #[arg(
        long,
        global = true,
        conflicts_with = "output",
        help = "Print human-readable tables (same as -o table)"
    )]
    pub table: bool,
    #[arg(long, global = true, help = "Disable colored output")]
    pub no_color: bool,
    #[arg(short, long, global = true, help = "Suppress non-essential output")]
    pub quiet: bool,
    #[arg(short, long, global = true, action = clap::ArgAction::Count, help = "Increase verbosity (-v, -vv)")]
    pub verbose: u8,
    #[arg(
        long,
        value_enum,
        global = true,
        help = "Market data provider [default: general.provider, else msn]"
    )]
    pub provider: Option<ProviderKind>,
    #[arg(long, global = true, help = "Run without network requests")]
    pub offline: bool,
    #[arg(long, global = true, help = "Bypass local cache")]
    pub no_cache: bool,
    #[arg(short = 'V', long, action = clap::ArgAction::Version, hide = true)]
    version: Option<bool>,
    #[command(subcommand)]
    pub command: Commands,
}

impl Cli {
    pub fn try_parse_args<I, T>(args: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        let cli = Self::try_parse_from(args)?;
        if cli.table && cli.output.is_some() {
            return Err(Self::command().error(
                clap::error::ErrorKind::ArgumentConflict,
                "the argument '--table' cannot be used with '--output <OUTPUT>'",
            ));
        }
        Ok(cli)
    }

    pub fn requested_output(&self) -> Option<OutputSetting> {
        if self.table {
            Some(OutputSetting::Table)
        } else {
            self.output
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    #[command(about = "Stock data and analysis")]
    Stocks(stocks::StocksCmd),
    #[command(about = "Manage configuration")]
    Config(config::ConfigCmd),
    #[command(about = "Manage local cache")]
    Cache(cache::CacheCmd),
    #[cfg(feature = "ownership")]
    #[command(about = "Ownership intelligence (bootstrap with `ownership sync`)")]
    Ownership(ownership::OwnershipCmd),
    #[command(about = "Your Stockbit session (opt-in: order book, live quotes)")]
    Stockbit(stockbit::StockbitCmd),
    #[command(about = "Generate shell completions")]
    Completions { shell: Shell },
    #[command(about = "Show idx-cli version")]
    Version,
}
