# Stockbit Session

What research found about Stockbit's sign-in and its logged-in API
(`exodus.stockbit.com`) that `api/stockbit/` and its fixtures do not show.
Sources: Stockbit's web bundle (`stockbit.com/_next/static/chunks/*.js`) and
probes with a real session, one GET at a time at least 1 s apart.

## Signing in

- Stockbit publishes no OAuth client a third party can register, and its
  sign-in is a first-party flow behind reCAPTCHA, so idx cannot ask for a
  token; every way in ends with the session's two tokens. A browser will not
  give one site another site's cookies, hence the bookmarklet page when idx
  cannot run its own browser window.
- Google refused its own sign-in in idx's browser window on 2026-10-31 ("This
  browser or app may not be secure"), most likely because of
  `--remote-debugging-port`; Google accounts go through the page.
- On macOS a shell with `XDG_CONFIG_HOME=~/.config` and an app started from
  the Dock resolve different config directories, so idx looks in both.
- Whoever holds a sign-in page link can connect their own account through
  it; treat the link as a one-time code.
- Auth mode (bundle v3.58.0, 2026-12-04): a Flipt flag
  (`web-v-social-auth-mode`) picks `header`, `cookie-host` or `cookie-only`
  per browser; one that never signed in gets `cookie-only`.
  - `header`: the tokens sit in the script-written `credentialStorage`
    cookie on `stockbit.com`; the app sends them as `Authorization: Bearer`.
  - `cookie-only`: `credentialStorage` keeps only the user. The tokens are
    HttpOnly cookies `exodus.api.stockbit.com` sets on `.api.stockbit.com`:
    `sb_social_access_token` (about 24 h) and `sb_social_refresh_token`
    (about 7 days). The app refreshes with `POST /login/refresh` on that host
    (cookies, no `Authorization`; rotates them) and logs out with
    `POST /logout`; CORS allows these only from `https://stockbit.com`. The
    names come from the bundle and a report, not yet seen live by idx.
- The app refreshes by itself when it loads with a stale access token, and a
  refresh retires the presented refresh token. So the browser a session was
  copied from loses it at idx's first refresh, and logging out there likely
  revokes idx's too: copy from a separate profile or a private window and
  close it without logging out.
- Stockbit's official sign-in ("Stockbit MCP": OAuth 2.1 + PKCE at
  `stockbit.com/oauth/authorize`, scopes `market:read`, `portfolio:read`,
  `trade:write`, for Sekuritas accounts) needs a registered client, which
  idx does not have.

## Market state

- Beyond the recorded fixtures (2026-11-03): the `fca` board entered
  `STATE_NAME_SESSION_4` at 14:00 while `regular` was in session 2, so an
  FCA-board stock can show the regular board's state around the break.
- On Fri 2026-11-13 `regular` read `STATE_NAME_PRE_CLOSING` at 15:52,
  `STATE_NAME_POST_CLOSING` at 16:12 and `STATE_NAME_NEGOTIATION` at 16:25.
  The `STATE_NAME_MARKET_OPEN` once assumed never appeared.
- Order-book fields idx does not read: `total_bid_offer` (queue per side),
  `market_data` (by board), `iepiev` (auction indicative price and volume).

## Charts

- `timeframe=1d`: the candle chart is empty during the break; the line chart
  is a rolling ~350 minutes of per-minute closes, no OHLC or volume, so it
  adds nothing over the public page.
- `timeframe=1w`: hourly candles for 5 sessions, volume in lots; the newest
  bar is stamped with its last update (`11:59:00`), not the hour. BBCA's
  three bars on 2026-11-03 summed to 101.2M shares against 105.1M in the
  order book (pre-open auction or negotiated market, unconfirmed).

## Corporate actions

- `/corpaction/{type}` does not honour `limit` (2026-11-03: `rightissue`
  gave 28 rows for 5, `warrant` 1329 for 3), so idx filters dates itself.

## Shareholder movements

- KSEI rows carry a price Stockbit estimates; IDX rows mostly the trade
  price, though crossings can be estimated too. `CROSS` rows name securities
  firms as the holder.
- A rights issue can change a stake with no change in shares. Prices are as
  disclosed: in the month seen 2026-12-04, GOTO's option exercises and the
  GOTO Peopleverse Fund's crossings read 2 (the exercise or par price) while
  Morgan Stanley's crossings read 23 to 27.
- The KSEI register is a monthly snapshot of holders above 1%; this feed is
  the individual changes, days after the trade, including insiders far below
  1%.
- Signal quality: in the literature discretionary insider buying, above all
  by several insiders together, predicts; selling much less. The feed is
  noisy: share plans (BBCA 2026-03-25: every director and commissioner
  "buying" at 6,982), `TRANSFER` rows, estimated prices, and the reporting
  lag.

## Endpoints idx does not use

In the bundle and answering 200 with a session on 2026-11-03:
`/insider/shareholding/composition/companies/{SYM}` (holders per
`report_date`, latest 2026-10-30), `/marketdetectors/{SYM}` (a bandar
detector with `accdist` labels per top N), `/analyst-ratings/{SYM}` and
`/consensus`, `/order-trade/running-trade` and `/trade-book`,
`/keystats/ratio/v1/{SYM}` and `/findata-view/company/financial`.
`/emitten-metadata/shareholders/{SYM}/chart` was not probed: it needs a
second token from `POST /emitten-metadata/shareholders/token`.
