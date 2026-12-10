---
title: Output and exit codes
description: Tables, JSON, errors and exit codes; the contract scripts and agents rely on.
---

## Formats

| `-o` | Prints |
| --- | --- |
| `json` (default) | one JSON document: indented in a terminal, compact when piped |
| `table` | a table (`--table` is short for `-o table`) |
| `auto` | a table when stdout is a terminal, compact JSON otherwise |
| `jsonl` | one JSON value per line (one per array item) |

`--table` and `-o` cannot be combined. A flag beats `IDX_OUTPUT`, which beats
`general.output`; with none of them set the output is JSON. Errors on stderr
follow the same format: one JSON object in JSON modes, `Error: ...` text with
`table`. Colour is off whenever
stdout is not a terminal, and with `--no-color`.

## The contract

- stdout carries only data; warnings, progress and errors go to stderr.
- On failure stdout is empty.
- In JSON modes an error is one JSON object on stderr:

  ```json
  {"error":true,"code":"INVALIDINPUT","message":"invalid input: invalid ticker symbol '../x'"}
  ```

## Exit codes

| Exit | Meaning | What to do |
| --- | --- | --- |
| `0` | success | |
| `2` | invalid input or config | fix the command |
| `3` | not found, no data, or no cached data offline | check the ticker or name; go online |
| `4` | upstream unavailable or blocked, or no Stockbit session | retry later; for `UPSTREAMBLOCKED`, wait or change network; for `AUTHERROR`, run `idx stockbit login` (retrying does not help) |
| `5` | unsupported | use another command or provider |
| `6` | Cloudflare challenge (`CLOUDFLARECHALLENGE`), on commands that read idx.co.id | retry later, or from another network |
| `1` | anything else | read the message |

## Error codes

Every failure carries one of these in the `code` field. They are stable, so a
script may branch on them; [Troubleshooting](/start/troubleshooting/) says what
to do about each.

| Code | Exit | Meaning |
| --- | --- | --- |
| `INVALIDINPUT` | 2 | A bad argument, ticker or date range |
| `CONFIGERROR` | 2 | The config file or an environment variable is wrong |
| `SYMBOLNOTFOUND` | 3 | The ticker or investor is unknown, or ownership data is not downloaded |
| `NOMARKETDATA` | 3 | The source has no rows for that session or period |
| `CACHEMISS` | 3 | `--offline` and the answer is not cached |
| `HTTP` | 4 | An upstream answered with an error |
| `RATELIMITED` | 4 | Too many requests; back off |
| `PROVIDERUNAVAILABLE` | 4 | The provider is down |
| `OFFLINE` | 4 | `--offline` and the network was needed |
| `AUTHERROR` | 4 | The Stockbit session ended; sign in again |
| `UPSTREAMBLOCKED` | 4 | A CDN refused the request |
| `UNSUPPORTED` | 5 | That source does not carry this data |
| `CLOUDFLARECHALLENGE` | 6 | idx.co.id answered with a Cloudflare challenge |
| `IO` | 1 | A local file could not be read or written |
| `PARSEERROR` | 1 | A response could not be parsed |
| `DATABASEERROR` | 1 | The ownership database failed |
| `PDFPARSEERROR` | 1 | A KSEI PDF could not be read |

## Pipes

```bash
# names and prices
idx stocks quote BBCA BBRI | jq -r '.[] | "\(.symbol) \(.price)"'

# the last five daily closes
idx -o jsonl stocks history BBCA --period 1y | tail -5

# symbols from stdin
idx stocks screen --filter high-dividend | jq -r '.[].symbol' | idx stocks compare -
```

`stocks quote` and `stocks compare` read symbols from stdin when given `-`,
separated by whitespace or commas.
