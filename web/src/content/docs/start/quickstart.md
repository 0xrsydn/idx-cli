---
title: Quickstart
description: First stock and ownership commands.
---

## Stocks

Tickers are IDX codes; the `.JK` suffix is optional.

```bash
idx stocks quote BBCA                 # one quote
idx stocks quote BBCA BBRI BMRI       # several (spaces or commas)
idx stocks history BBCA --period 1y   # daily OHLCV
idx stocks intraday BBCA              # today by the minute (Stockbit)
idx stocks technical BBCA             # trend, RSI, MACD, moving averages
idx stocks fundamental BBCA           # growth, valuation and risk together
idx stocks compare BBCA BBRI BMRI     # fundamentals side by side
idx stocks screen --filter high-dividend
idx stocks broker BBCA                # top buying and selling brokers
idx stocks bandar BBCA BBRI BMRI      # accumulation or distribution
idx stocks flow BBCA                  # foreign buy, sell and net by session
```

## Ownership

Ownership data comes from the monthly KSEI register of holders above 1%.
Download the maintained snapshot once; after that every query runs offline.

```bash
idx ownership sync                    # a few MB, safe to rerun
idx ownership ticker BBCA             # who holds BBCA
idx ownership entity "ANTHONI SALIM"  # everything one investor holds
idx ownership search salim            # find investor names
idx ownership releases                # which months you have
read -r to from < <(idx -o json ownership releases | jq -r '[.[0:2][].as_of_date] | join(" ")')
idx ownership changes --ticker TMPO --from "$from" --to "$to"   # the latest two months
```

## JSON

idx prints JSON by default, in a terminal and when piped, so scripts and
agents need no flag. Add `--table` for a human-readable table:

```bash
idx stocks quote BBCA BBRI | jq -r '.[] | "\(.symbol) \(.price)"'
idx --table stocks quote BBCA        # a table instead of JSON
```

Set `general.output = "table"` (or `"auto"`: tables in a terminal, JSON when
piped) to change the default.

See [Output and exit codes](/cli/output/) for the full contract.

## Next

- [Stocks guide](/cli/stocks/) and [ownership guide](/cli/ownership/)
- [Configuration](/start/config/)
- [Use idx from an AI agent](/mcp/setup/)
