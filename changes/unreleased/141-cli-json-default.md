### Improvements

- New global `--table` flag prints human-readable tables (the same as `-o table`); it beats `IDX_OUTPUT` and `general.output`, and passing it with `-o`/`--output` is an argument error. (#141)
- `idx config init` no longer writes `output = "auto"` into a new config, so a fresh config follows the built-in JSON default. (#141)

### Output Changes

- The CLI prints JSON by default in a terminal as well as when piped (it used to print tables in a terminal). Errors on stderr follow: a default terminal run now prints one JSON error object instead of `Error: ...` text. Use `--table`, `-o table`, `IDX_OUTPUT=table`, or `general.output = "table"` for tables. (#141)
- `auto` is still accepted by `-o`, `IDX_OUTPUT` and `general.output` and still means tables in a terminal and JSON when piped, so configs that pin `output = "auto"` (including those written by `idx config init` before this change) keep their behavior. (#141)
- The `-o, --output` help now reads `Output format [default: json; auto = table on a terminal, json when piped]`, and every command's help and the bash/zsh/fish completions list `--table`. (#141)
