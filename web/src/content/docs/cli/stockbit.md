---
title: Stockbit
description: Today's session by the minute and quotes with best bid/offer from Stockbit's public page, plus the order book, corporate actions, insider trades, live quotes and daily history with your own Stockbit login. Both opt-in.
---

[Stockbit](https://stockbit.com)'s public symbol page carries a quote, the
best bid and offer, and today's price for every minute of the session. idx
reads that page directly. It needs no Stockbit account, no login and no
helper tools. With your own Stockbit account, idx can also read the order
book, corporate actions, insider and major holder trades, live quotes and
daily history; see [With your Stockbit login](#with-your-stockbit-login).

```bash
idx stocks intraday BBCA                     # today's session, by the minute
idx stocks intraday ^JKSE                    # an index (or IHSG, LQ45)
idx --provider stockbit stocks quote BBCA    # quote with bid/offer
idx -o json stocks intraday BBCA | jq '.points | length'
```

## What you get

| | `stocks intraday` | `--provider stockbit stocks quote` |
| --- | --- | --- |
| Price, change, previous close, volume | yes | yes |
| Best bid and offer | while the market is open | while the market is open |
| Market status (`market_status`) | yes | yes |
| Price per minute (`points`) | yes | no |
| Market cap, 52-week range | no | no |
| Last trade time (`as_of`) | yes | without a login only: the order book a login reads has no trade time, so only `halt` sets `behind_session` |

- **Delayed.** Stockbit's terms describe its market data as "a real-time
  snapshot, delayed at least 10 minutes". It is not a live feed.
- **Bid and offer only while trading.** Outside the session, Stockbit still
  shows the book as it closed. idx leaves `bid` and `offer` out then, so the
  closing book never passes for a live one.
- **Top of the book only.** One bid and one offer price, no depth. The full
  order book needs your [Stockbit login](#with-your-stockbit-login).
- **Prices only.** The page has no per-minute volume or OHLC.
- **Empty sessions are data.** A suspended or delisted stock answers with
  `points: []`, `halt` (`suspended` or `delisted`) and a `session_note` saying
  so (`Stockbit lists the stock as suspended`). An active stock with no
  volume says `no trades this session`, even when its chart is a flat line at
  the previous close. Neither is an error.

`--provider stockbit` (or `IDX_PROVIDER=stockbit`, or
`idx config set general.provider stockbit`) changes only where quotes come
from. Without a login, history still comes from Yahoo. Company data,
fundamentals and screening answer `UNSUPPORTED` under it, so use MSN for
those.

## How idx talks to Stockbit

- One request per symbol to `https://stockbit.com/symbol/<CODE>`, at least one
  second apart across all your idx processes (a shell loop of `idx` calls
  included), cached for 5 seconds.
- An honest user agent, `idx-cli/<version> (+https://github.com/0xrsydn/idx-cli)`,
  not a browser disguise. Stockbit's CDN refuses some generic agents
  (`curl/…`) outright but lets this one through. No curl-impersonate
  needed.
- No retries. If Stockbit's CDN refuses your machine, the command fails at
  once with `UPSTREAMBLOCKED` (exit `4`):

  ```json
  {"error":true,"code":"UPSTREAMBLOCKED","message":"upstream blocked: stockbit.com refused this client (HTTP 403 from its CDN); ..."}
  ```

  Wait, or try from another network. `--provider msn` serves quotes without
  Stockbit.

## With your Stockbit login

Opt-in, and only with your own account. idx then talks to Stockbit's own API
(`exodus.stockbit.com`) with your session's tokens.

```bash
idx stockbit login                    # sign in on Stockbit's page in a browser window
idx stockbit status                   # logged in? when do the tokens expire?
idx stocks orderbook BBCA             # depth, queued orders, foreign flow
idx stocks orderbook BBRI --depth 5
idx stocks orderbook INET-W           # a warrant; rights end in -R
idx stocks actions BBCA               # dividends, splits, meetings, ...
idx stocks calendar --kind dividend   # cum dates in the next 30 days
idx ownership movements BBCA          # insider and major holder buys and sells
idx --provider stockbit stocks quote BBCA                    # live, not delayed
idx --provider stockbit stocks history BBCA --period 1y      # Stockbit's daily candles
idx stockbit logout
```

**Logging in.** `idx stockbit login` opens Chrome (or Chromium, Edge, Brave,
Helium) on Stockbit's own sign-in page, in a browser profile only idx uses. Sign in
there as usual, including any one-time code: idx reads the
session cookies over the DevTools protocol, checks them with one request, and
closes the window. That works whichever way your account keeps its session,
including the HttpOnly cookies most accounts now use, which no web page can
read. Your password never reaches idx. The profile sits beside
`config.toml`; idx takes the session cookies out of it once the session is
stored, so the profile keeps only Stockbit's device cookies. The profile
stays with the browser that made it: idx opens the same one next time, unless
`IDX_STOCKBIT_BROWSER` names another. Choose your browser that way on the
first sign-in if you have several.

Use your Stockbit password in that window. Google can refuse to sign in there
with "This browser or app may not be secure", most likely because idx starts
the browser with remote debugging on. If you only sign in with Google, use the
local page below: sign in from a private window, copy the session as the page
shows, then close that window without logging out.

Run `login` again while the session is still good and there is nothing to
do: idx checks it with one request and exits without opening a browser. The
window it does open waits 15 minutes, and closes at once if you close it
yourself.

**How long a session lasts.** Stockbit's refresh token is good for about a
week, and idx spends it on every refresh, which extends the session. Use idx
at least once a week and you stay signed in. A longer gap, a `logout`, or
another tool spending the same token means one more sign-in.

Over SSH, on a machine with no display, without such a browser, or with
`--no-browser`, idx serves a small page on your own machine (127.0.0.1, port
7878 when it is free) instead; it waits 15 minutes. With
stockbit.com open and logged in, click the page's **Send my Stockbit
session** bookmarklet. On an account that keeps its session in
`credentialStorage`, the bookmarklet hands it to the page, which checks it
with one request and says "Connected". Most accounts now keep it in HttpOnly
cookies the bookmarklet cannot read; it then brings you back to the page,
which asks you to copy the session by hand:

1. On stockbit.com, signed in, open DevTools (<kbd>F12</kbd>) and go to
   **Network**. Reload if the list is empty.
2. Type `exodus.api` in the filter and right-click any request to
   `exodus.api.stockbit.com`.
3. **Copy**, then **Copy as cURL** (bash or cmd) or **Copy as PowerShell**,
   and paste it into the page's box (or **Paste from clipboard**). Or open
   that request's **Cookies** tab and copy the value of
   `sb_social_refresh_token`.

Older accounts: **Application**, **Cookies**, `https://stockbit.com`, the
value of `credentialStorage`. Whatever you paste, idx keeps only the two
session tokens and discards every other cookie; nothing else is logged or
stored.

**Use a separate window, and do not log out.** Stockbit replaces the refresh
token each time it is used, so the browser you copied from loses the session
the first time idx refreshes it, and logging out there would most likely end
idx's session too. Sign in from a separate browser profile or a private
window, and once idx says "Connected", close that window without logging out.

While the page waits, the terminal takes the same value: paste it there and
press Enter (a multi-line cURL is fine). `--port` picks another port. Piping
the value in still works (`pbpaste | idx stockbit login`), as does the refresh
token on its own. On a server, set `IDX_STOCKBIT_REFRESH_TOKEN`. Set
`IDX_STOCKBIT_BROWSER` to use a browser idx does not find on its own.

The session lands in `~/.config/idx/stockbit-session.json`, readable only by
you. On macOS without `XDG_CONFIG_HOME` that is
`~/Library/Application Support/idx/` instead; idx finds a session in either
one, so the CLI and an MCP client started from the Dock share it. Tokens never appear in output, logs or errors. The page takes only the
session value, keeps it in memory, and closes when it is done (or after 15
minutes). A session Stockbit refuses leaves a previously stored one in place.
If Stockbit's CDN blocks the check (`UPSTREAMBLOCKED`), nothing is spent: try
again later or from another network.

Stockbit is rolling out an official sign-in for tools like idx ("Stockbit
MCP", OAuth with your Sekuritas account). It needs a client Stockbit
registers, so idx cannot use it yet; once it can, signing in will no longer
involve cookies at all.

## Remote and headless

By default the page listens on this machine's loopback interface only, and
the browser handoff needs a browser on this machine too. On a server, in a
container, or in a WSL distro, `127.0.0.1` is a different machine and neither
will load. Four ways around that.

### Give the page your own address

For a server you sign in to more than once, and for an agent that hands you
the link in a chat, publish the page at an address your own devices reach and
tell idx what it is. The page keeps listening on 127.0.0.1; your proxy carries
it out.

```bash
tailscale serve --bg 7878                              # tailnet-only HTTPS
export IDX_STOCKBIT_LOGIN_URL=https://<host>.<tailnet>.ts.net
idx stockbit login --no-browser
```

idx then prints (and `stockbit_login` answers) a link under that address,
with no `ssh -L` step. Any front works the same way, since idx only needs to
know the address: a Cloudflare Tunnel (`cloudflared tunnel --url
http://127.0.0.1:7878`, ideally behind Cloudflare Access), Caddy or nginx. An
address with a path (`https://example.com/idx`) is fine, whether or not the
proxy strips the path.

| Setting | Env | Default | What it does |
| --- | --- | --- | --- |
| `stockbit.login_url` | `IDX_STOCKBIT_LOGIN_URL` | none | The address the link starts with. |
| `stockbit.login_listen` | `IDX_STOCKBIT_LOGIN_LISTEN` | `127.0.0.1:7878` | Where the page listens: `HOST:PORT` or an IP. |

With either set, the port is fixed: if it is taken idx says so, where it
would otherwise move to a free one that your proxy does not forward to.
Without a proxy, `IDX_STOCKBIT_LOGIN_LISTEN` can put the page straight on an
interface, such as your Tailscale IP (`100.x.y.z:7878`) or `0.0.0.0:7878`;
idx warns when it listens beyond this machine. Prefer an HTTPS front: the
cookie then travels encrypted, and the page's clipboard button only works on
HTTPS or 127.0.0.1.

What guards the page wherever it listens: its path holds a 128-bit random
secret made for that one sign-in, so the address alone opens nothing; it
takes one session and stops, or stops after 15 minutes; it never shows a
token; and it refuses a session sent from another website. Whoever has the
full link while it waits can connect a Stockbit account to idx, their own
included, so treat the link like a one-time code and keep the address inside
your tailnet or behind an access check. You still need a browser signed in
to stockbit.com with DevTools, to run the bookmarklet or copy the session,
which in practice means a laptop or desktop.

### Without publishing anything

**Paste it in the terminal.** Run `idx stockbit login` on the server. It prints
the page's URL and then waits; on the machine with the browser, copy a request
to `exodus.api.stockbit.com` as cURL (see the steps above), paste it in that
terminal and press Enter. No tunnel, and it works in any remote terminal, SSH
or not. The value shows in the terminal as you paste it; a very long single
line can be cut by the terminal, in which case pipe it or paste only the
`sb_social_refresh_token` value.

**Pipe the session over SSH.** No tunnel, one command. Copy the request as
cURL (or the `sb_social_refresh_token` value) on the machine with the
browser, then:

```bash
pbpaste | ssh <host> "idx stockbit login"
```

idx reads stdin, verifies the session, and stores it on the server. The value
never reaches a shell history or a file.

**Forward the page.** Run the page on the server and forward its port from the
machine with the browser:

```bash
idx stockbit login                    # on the server: over SSH, it serves the page
ssh -L 7878:127.0.0.1:7878 <host>     # where the browser is, keep it open
```

Then open the printed URL there and click the bookmarklet (or paste the
copied session into it). Over SSH or on a
machine with no display, idx skips the browser and prints the forward itself.

**Seed a token.** For anything unattended, keep the refresh token in a secret
store and pass it at run time:

```bash
op run --env-file=stockbit.env -- idx stocks orderbook BBCA
```

where the file holds `IDX_STOCKBIT_REFRESH_TOKEN=op://Private/stockbit/refresh`.
Only the refresh token is needed; idx mints its own access token.

**Agents.** Over MCP, an agent calls `stockbit_login`, which answers at once
and does the same as `idx stockbit login`. Where idx-mcp runs on your desktop,
a browser window opens on Stockbit's sign-in page (`"method": "browser"`) and
you sign in there. Over SSH or without a display, the answer carries the page
URL (`"method": "page"`) for the agent to hand you: a link under
`stockbit.login_url` when you set one, else the 127.0.0.1 link with its
`ssh -L` forward.
The agent then polls `stockbit_status` until `sign_in.state` is `signed_in`
or `failed`. While it waits, `sign_in.warning` carries the latest problem, such
as Stockbit refusing the session you signed in with, so the agent can tell you
to sign in again. A session that already works answers `signed_in` without opening
anything, a second call while one is waiting returns it again, and
`{"method": "page"}` or `{"method": "browser"}` picks the way. If the server
stops while the window waits, the window closes with it.

One rule for all of them: only one machine may own a session. Stockbit retires
the refresh token on every refresh, so a token copied to two machines signs the
other one out. Two machines need two sign-ins.

**One refresher per session.** Stockbit replaces the refresh token every time
it is used. Once idx refreshes your session, a browser holding the same
session has to log in again, and two tools sharing one session log each
other out. `idx stockbit login` keeps its own browser profile, so this only
affects a browser you use yourself. idx processes on one machine take turns
through a lock, so they never spend the token twice.

What the login adds:

| | Without a login | With your login |
| --- | --- | --- |
| `--provider stockbit` quotes | public page, delayed | Stockbit's API, live |
| Bid and offer in quotes | best price, while open | best price, while open |
| `market_status` in quotes | `open`, `break` or `close` | `open`, `break` or `close` |
| `stocks orderbook` | `AUTHERROR` | every level with lots and queued orders, OHLC, value, trades; foreign buy/sell/net once Stockbit marks them current |
| `stocks history` under `--provider stockbit` | Yahoo | Stockbit's daily candles for `5d` to `1y`; Yahoo for other windows |
| `stocks intraday` | public page | public page |
| `stocks actions`, `stocks calendar` | `AUTHERROR` | corporate actions: one stock's history, or the market's calendar |
| `ownership movements` | `AUTHERROR` | insider and major holder buys and sells, as reported to IDX and KSEI |

The order book is what Stockbit's own app shows. Outside trading it is the
book as the market left it, and a warning on stderr says which state the
market is in: closed, the midday break, an auction, or the negotiated market
after the close. In JSON the book looks the same as a live one, so read the
warning or `market_status`; the command still exits 0. Foreign buy, sell and net
appear only when Stockbit marks them current: during trading its figures are
the previous session's, so idx leaves them out (`stocks flow` has foreign
flow session by session). Sizes are lots in the
table and shares in JSON. `--history-provider stockbit` asks for Stockbit's
candles explicitly; windows it charts only weekly or hourly (`2y`, `5y`,
`1wk`) answer `UNSUPPORTED`. If Stockbit refuses a stored session, `auto`
history falls back to Yahoo with a warning; an explicit
`--history-provider stockbit` fails with `AUTHERROR`.

`market_status` in quotes is `open` while the regular market trades, `break`
over the midday break, and `close` otherwise, including auctions, with or
without a login. `stocks orderbook` keeps Stockbit's state verbatim
(`STATE_NAME_SESSION_2`, `STATE_NAME_BREAK`, ...).

## Terms

Stockbit's [terms](https://stockbit.com/terms) allow its content for personal,
non-commercial use. They prohibit data mining, robots and redistribution
without Stockbit's written consent, which includes serving the data to other
people through `idx-mcp`. idx is not affiliated with or endorsed by
Stockbit. Use this for looking at a stock now and then, not for crawling the
market or republishing prices. With your login, automated use is tied to your
account: keep it human-paced.

Over MCP, the same data comes from `get_intraday`, `get_orderbook`,
`get_corporate_actions`, `get_corporate_calendar`, `get_shareholder_movements` and `stockbit_status`, and from `get_quotes` and `get_price_history` when the
server runs with `IDX_PROVIDER=stockbit`. The server never logs in; run
`idx stockbit login` in a terminal.
