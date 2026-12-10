use std::fs;
use std::io::IsTerminal;

use serde::Deserialize;

pub use idx_core::config::*;

use crate::cli::Cli;
use crate::output::{OutputFormat, OutputSetting};
use idx_core::error::IdxError;

/// CLI settings: core data-access settings plus presentation.
#[derive(Debug, Clone)]
pub struct IdxConfig {
    pub core: CoreConfig,
    pub output: OutputFormat,
    pub requested_output: Option<OutputSetting>,
    pub no_color: bool,
}

#[derive(Debug, Deserialize, Default)]
struct FileConfig {
    general: Option<FileGeneral>,
}

#[derive(Debug, Deserialize, Default)]
struct FileGeneral {
    output: Option<OutputSetting>,
    color: Option<bool>,
}

pub fn requested_output(
    flag: Option<OutputSetting>,
    env: Option<OutputSetting>,
    file: Option<OutputSetting>,
) -> Option<OutputSetting> {
    flag.or(env).or(file)
}

impl IdxConfig {
    pub fn load_with_cli(cli: &Cli) -> Result<Self, IdxError> {
        let mut core = CoreConfig::load()?;
        core.verbose = cli.verbose > 0;
        if let Some(provider) = cli.provider {
            core.provider = provider;
        }
        let mut file_setting = None;
        let mut no_color = false;

        let path = config_path()?;
        if path.exists() {
            let raw = fs::read_to_string(&path).map_err(|e| IdxError::Io(e.to_string()))?;
            let parsed: FileConfig =
                toml::from_str(&raw).map_err(|e| IdxError::ConfigError(e.to_string()))?;
            if let Some(general) = parsed.general {
                file_setting = general.output;
                if let Some(color) = general.color {
                    no_color = !color;
                }
            }
        }

        let env_setting = match std::env::var("IDX_OUTPUT") {
            Ok(value) => Some(OutputSetting::parse(&value).ok_or_else(|| {
                IdxError::ConfigError(format!(
                    "invalid IDX_OUTPUT value: '{value}', expected 'auto', 'table', 'json', or 'jsonl'"
                ))
            })?),
            Err(_) => None,
        };
        if let Ok(value) = std::env::var("IDX_NO_COLOR") {
            no_color = value == "1" || value.eq_ignore_ascii_case("true");
        }

        let requested = requested_output(cli.requested_output(), env_setting, file_setting);
        no_color = no_color || cli.no_color || !stdout_is_terminal();

        Ok(Self {
            core,
            output: requested.unwrap_or_default().resolve(stdout_is_terminal()),
            requested_output: requested,
            no_color,
        })
    }
}

pub fn stdout_is_terminal() -> bool {
    std::io::stdout().is_terminal()
}

#[cfg(test)]
mod output_values_tests {
    use clap::ValueEnum;

    use crate::output::OutputSetting;

    #[test]
    fn core_output_values_match_cli_output_setting() {
        let cli: Vec<String> = OutputSetting::value_variants()
            .iter()
            .filter_map(|v| v.to_possible_value())
            .map(|v| v.get_name().to_string())
            .collect();
        assert_eq!(cli, super::OUTPUT_VALUES);
    }
}

#[cfg(test)]
mod output_precedence_tests {
    use super::requested_output;
    use crate::cli::Cli;
    use crate::output::{OutputFormat, OutputSetting};

    fn resolved(requested: Option<OutputSetting>, terminal: bool) -> OutputFormat {
        requested.unwrap_or_default().resolve(terminal)
    }

    #[test]
    fn nothing_requested_is_json_on_a_terminal_and_when_piped() {
        for terminal in [true, false] {
            assert_eq!(
                resolved(requested_output(None, None, None), terminal),
                OutputFormat::Json,
                "terminal: {terminal}"
            );
        }
    }

    #[test]
    fn auto_is_still_table_on_a_terminal_and_json_when_piped() {
        for requested in [
            requested_output(Some(OutputSetting::Auto), None, None),
            requested_output(None, Some(OutputSetting::Auto), None),
            requested_output(None, None, Some(OutputSetting::Auto)),
        ] {
            assert_eq!(resolved(requested, true), OutputFormat::Table);
            assert_eq!(resolved(requested, false), OutputFormat::Json);
        }
    }

    #[test]
    fn flag_beats_env_beats_config_file() {
        let table = Some(OutputSetting::Table);
        let json = Some(OutputSetting::Json);
        let jsonl = Some(OutputSetting::Jsonl);
        assert_eq!(requested_output(table, json, json), table);
        assert_eq!(requested_output(None, jsonl, json), jsonl);
        assert_eq!(requested_output(None, None, table), table);
    }

    #[test]
    fn table_flag_is_sugar_for_output_table_and_beats_env_and_config() {
        for args in [
            &["idx", "--table", "version"][..],
            &["idx", "version", "--table"][..],
        ] {
            let cli = Cli::try_parse_args(args).expect("--table parses");
            assert_eq!(cli.requested_output(), Some(OutputSetting::Table));
            let requested = requested_output(
                cli.requested_output(),
                Some(OutputSetting::Json),
                Some(OutputSetting::Json),
            );
            for terminal in [true, false] {
                assert_eq!(resolved(requested, terminal), OutputFormat::Table);
            }
        }
        let cli = Cli::try_parse_args(["idx", "version"]).expect("parses");
        assert_eq!(cli.requested_output(), None);
    }

    #[test]
    fn table_flag_conflicts_with_output() {
        for args in [
            &["idx", "--table", "-o", "json", "version"][..],
            &["idx", "-o", "table", "version", "--table"][..],
            &[
                "idx", "--table", "stocks", "--output", "jsonl", "quote", "BBCA",
            ][..],
            &["idx", "stocks", "--table", "quote", "BBCA", "-o", "json"][..],
        ] {
            let err = Cli::try_parse_args(args).expect_err("--table with -o is rejected");
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{args:?}"
            );
        }
    }
}
