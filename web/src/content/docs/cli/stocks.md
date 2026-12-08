---
title: Stocks
description: Quotes, history, company data, broker summaries, analysis and screening.
---

All `stocks` commands take IDX tickers (`BBCA`, or `BBCA.JK`). Every flag is
listed in the [command reference](/cli/reference/).

## Quotes and history

```bash
idx stocks quote BBCA BBRI,BMRI
idx stocks history BBCA --period 1y --interval 1wk
```

`quote` takes several tickers, separated by spaces or commas, or `-` to read
them from stdin. When a quote's last trade is from before the current or latest
IDX session (from 09:00 WIB on weekdays), the table says so under it, and JSON
sets `behind_session`: the provider may still show the previous close. A
Stockbit quote of a suspended or delisted listing sets `halt` and
`behind_session` too, and the table notes it. `history` takes `--period` (`1d`
to `5y`) and `--interval` (`1d`, `1wk`, `1mo`). A bar is dated by the start of
its day, week (Monday) or month. The bar whose session, week or month has not
closed yet still holds the latest trades; the table marks its date `(partial)`
and JSON sets `"partial": true` on it.

## Today by the minute

```bash
idx stocks intraday BBCA
idx stocks intraday ^JKSE
idx -o json stocks intraday BBCA | jq '.points[-1]'
```

`intraday` shows today's session from Stockbit's public page, without a
login: the quote, the best bid and offer while the market is open, a
sparkline and the last five minutes. JSON gives every minute in `points`. It
is delayed at least 10 minutes. A chart from before the current or latest
session is noted under the header and sets `quote.behind_session`, as with
quotes. A suspended or delisted listing, or an empty chart with no last-trade
time, sets it too, and is noted the same way. See [Stockbit](/cli/stockbit/)
for what it covers and the terms it comes with.

## Order book (Stockbit login)

```bash
idx stocks orderbook BBCA
idx stocks orderbook BBRI --depth 5
```

With your own Stockbit session (`idx stockbit login`), `orderbook` shows
every bid and offer level with lots and queued orders, the session's OHLC,
value and trades, and foreign buy, sell and net once Stockbit marks them
current (not during trading, when they lag a day). Without one it answers
`AUTHERROR`. See [Stockbit](/cli/stockbit/#with-your-stockbit-login).

## Corporate actions (Stockbit login)

```bash
idx stocks actions BBCA                       # newest first
idx stocks actions TLKM --kind dividend
idx stocks calendar                           # today and the next 30 days
idx stocks calendar --kind dividend,rights --to 2026-12-31
```

`actions` lists one stock's cash and stock dividends, bonus shares, rights
issues, warrants, splits and reverse splits, shareholders' meetings, public
exposes and tender offers (`--kind ipo` adds its IPO). `calendar` lists them
across the market between `--from` and `--to` (at most 366 days), including
what is announced ahead, plus rights trading, tender offers and IPO offers
still open in that range, so an offer that began earlier still shows while
you can act on it. An action's date is its cum date for dividends,
bonuses, rights and splits: buy by then to be entitled. For the others it is
the event's first day. When Stockbit gives no cum date, the action sits on
its ex date, marked `(ex)` in the table, and JSON leaves `cum_date` out.
Dividends per share keep their decimals (`Rp 3.8`); one not paid in Rupiah
carries `currency` (e.g. `USD`). JSON's `kind` is the name `--kind` takes.

Both need your Stockbit session and answer `AUTHERROR` without one. Stockbit
serves one kind per request, 1 s apart, so a first call with every kind takes
about ten seconds; answers are then cached for 6 hours. `--kind` asks for
less.

## Company data

| Command | What it shows |
| --- | --- |
| `profile` | sector, industry, description, contacts and officers |
| `financials` | income, balance sheet and cash flow statements (`--statement income,balance`) |
| `earnings` | reported and estimated earnings |
| `sentiment` | crowd sentiment |
| `insights` | AI insights from the provider |
| `news` | recent news, this company's first (`ABOUT` = `company`), then general market news (`market`) |

MSN sometimes stops updating a stock's news. When the newest item is over 14
days old, `news` still prints the list and warns on stderr that it may be stale.

## Broker summary

```bash
idx stocks broker BBCA
idx stocks broker BBCA --date 2026-10-16
idx stocks broker BBCA --from 2026-10-12 --to 2026-10-16 --board regular
```

Which brokers bought and sold a stock: the top 10 buyers and the top 10
sellers by lots, each with lots, value and average price, plus totals and the
net foreign value. Without dates it shows the latest session with trades.
`--investor foreign|domestic` counts only one side's clients (each broker row
is then that broker's foreign or domestic clients' trades, and the footer
gives what that side bought and sold), and `--board regular` leaves out
negotiated block trades.

The data comes from Indo Premier (IPOT) and is end of day: IDX hides broker
codes during trading. Buyers and sellers are ranked separately on gross
lots, so a broker can appear on both sides. The source rounds figures of a
million and more to one decimal, and the output says so.

## Foreign flow

```bash
idx stocks flow BBCA
idx stocks flow BBCA --days 20
idx stocks flow BBCA --from 2026-10-01 --to 2026-10-16
idx stocks flow BBCA --source idx
```

What foreign investors bought and sold, session by session, with the totals
over the range. Without dates it shows the latest 10 sessions (`--days`, at
most 60).

By default the figures come from Indo Premier (IPOT), like `broker`: foreign
buy, sell and net value across all boards and foreign investors' share of
trading. It needs nothing installed, takes two requests per session, and
rounds figures of a million and more to one decimal.

`--source idx` reads IDX's own daily trading summary instead: exact foreign
share counts, the close and day change, and the share of value traded
outside the regular board. Those figures are the regular board, and values
are estimated at each session's average price. Each session is one request
to idx.co.id, cached for every stock, and needs
[curl-impersonate](/start/install/) and a network IDX's Cloudflare lets
through; even then it can answer 403.

When IPOT is down and you gave no `--source`, `flow` warns and answers from
IDX's trading summary instead, and the output says `source: idx`. With
`--offline` and no cached IPOT sessions, it likewise warns and answers from
cached IDX sessions. `--source ipot` never falls back. `broker` and `bandar`
have no other source, so they fail with `PROVIDERUNAVAILABLE` until IPOT is
back.

Once IPOT fails as a whole (down, timed out after 10 seconds, or rate
limited), `broker`, `bandar` and `flow` stop asking it for 60 seconds and
answer `PROVIDERUNAVAILABLE` at once, or fall back to IDX for `flow`. The
pause is kept in the cache, so it holds across commands; `--no-cache` asks
IPOT anyway, and a successful answer ends the pause.

## Bandarmology

```bash
idx stocks bandar BBCA
idx stocks bandar BBCA --from 2026-10-12 --to 2026-10-16 --top 3
idx stocks screen --filter high-volume | jq -r '.[].symbol' | idx stocks bandar -
```

`bandar` reads the broker summary: for the top 1, 3, 5 and 10 brokers on each
side, the buyers' value minus the sellers' value as a share of the value
traded. The headline tier (`--top`, default 5) gives the signal:

| Top-N buy minus sell, % of value | Signal |
| --- | --- |
| +15% or more | big accumulation |
| +5% to +15% | accumulation |
| within ±5% | neutral |
| -15% to -5% | distribution |
| -15% or less | big distribution |

Several symbols give a screen ranked by that figure (at most 100, one request
each), and it takes the same date and filter flags as `broker`. With
`--investor foreign` (or `domestic`) it reads that side alone: the top buyers'
share of foreign buying against the top sellers' share of foreign selling.
That needs `--board all`, since IPOT gives one side's selling only across all
boards. It is a
heuristic: a broker trades for many clients, and a broker on both sides of
the summary is listed, since its gross figures overstate which way it traded.
The JSON names the rules in `method` (`top_concentration_v1`). IPOT rounds
each broker and the totals separately, so the top brokers can sum past a
side's rounded total; their share is then capped at 100% (10000 bps).

## Analysis

| Command | What it computes |
| --- | --- |
| `technical` | trend, RSI, MACD, moving averages and signals |
| `growth` | revenue and earnings growth rating |
| `valuation` | P/E, P/B, ROE, net margin and EV/EBITDA, with a rating |
| `risk` | debt to equity, current ratio and ROA, with a rating |
| `fundamental` | growth, valuation and risk in one report |
| `compare` | `fundamental` for several tickers side by side |

```bash
idx stocks fundamental BBRI
idx stocks compare BBCA BBRI BMRI
```

`technical` reads closed daily sessions only: until today's IDX session closes
at 16:15 WIB, today's unfinished bar is left out, so `as_of` is the last closed
session and RSI, MACD and the volume ratio are not skewed by a half-traded day.

## Screening

```bash
idx stocks screen --filter high-dividend --limit 20
```

| Filter | What it returns |
| --- | --- |
| `top-performers` (default), `worst-performers` | MSN's performer lists, ranked by day change |
| `large-cap`, `high-volume` | every listed stock, ranked by market cap or volume |
| `52w-high`, `52w-low` | every listed stock in the top or bottom 5% of its 52-week range |
| `high-dividend` | MSN's high-dividend list, ranked by trailing 12-month dividend yield (`dividend_yield_pct`) |
| `low-pe` | MSN's low P/E list in MSN's order, without P/E figures; MSN currently lists no IDX stock, so it is empty, with a warning |

A screen nothing matches prints `No stocks matched this screen.` (`[]` in
JSON). Rows MSN has not updated since an earlier session rank after current
ones, and rows last traded over a week ago, usually suspended stocks, rank
last. Screens cover IDX-listed stocks only.

Screen results pipe straight into `compare`:

```bash
idx stocks screen --filter high-dividend | jq -r '.[].symbol' | idx stocks compare -
```

## Providers

MSN is the default for quotes, company data and screening; Yahoo serves
price history. Indo Premier (IPOT) serves broker summaries and foreign flow
(IDX's own site with `flow --source idx`), and Stockbit serves `intraday`
and, with your login, `orderbook`, whichever provider is selected. Switch
with `--provider msn|yahoo|stockbit` (or `IDX_PROVIDER`) and
`IDX_HISTORY_PROVIDER=auto|yahoo|msn|stockbit`, or the matching
[config keys](/start/config/). `--provider stockbit` serves quotes only, with
the best bid/offer, live when you are logged in; see
[Stockbit](/cli/stockbit/).
