### Bug Fixes

- `idx stockbit login` and the MCP `stockbit_login` tool sign in again with Stockbit accounts that keep their session in HttpOnly cookies (Stockbit's "cookie-only" mode, now the default for every sign-in), where `credentialStorage` holds no tokens and every way in failed: idx's browser window reads the `sb_social_access_token` and `sb_social_refresh_token` cookies from its own profile, still takes the tokens from `credentialStorage` for accounts that keep them there, and deletes exactly the cookies it took once the session is stored.
- A Stockbit refresh that the CDN blocks with an HTML 403 is `UPSTREAMBLOCKED` and keeps the stored session, where it was `AUTHERROR` ("rejected the refresh token") and a pasted session was discarded as refused.

### Improvements

- A pasted Stockbit session can be a request to `exodus.api.stockbit.com` copied from DevTools as cURL (bash or cmd) or PowerShell, its `Cookie` header, a `name=value; ...` cookie list, or the `sb_social_refresh_token` value, as well as `credentialStorage` or a refresh token; idx keeps only the two tokens and drops every other cookie. This works on the sign-in page, in the terminal (a multi-line paste is read as one) and on stdin.
- For a cookie-only account the sign-in page's bookmarklet returns to the page, which shows how to copy the session from DevTools; the page, `idx stockbit login --help` and the docs say to sign in from a separate browser profile or private window and to close it without logging out, since idx's first refresh retires the session that browser holds.
- A paste that is not a session says what was expected without repeating it: a cookie-only `credentialStorage`, or cookies without Stockbit's session cookies, each get their own message.

### Output Changes

- `stockbit_login`'s `next` for a sign-in page says to paste what the page asks for into the page, never into the chat, and never to ask for the cookie or a copied request; its tool description says the page takes the session from a bookmarklet or a copied request or cookie.
- `INVALIDINPUT` messages for a refused paste (`stockbit login` on stdin or in the terminal, the sign-in page) are new; the code is unchanged.
- A refresh blocked by Stockbit's CDN is `UPSTREAMBLOCKED` (exit `4`) where it was `AUTHERROR`; for idx-mcp that also means a blocked refresh no longer reads as a refused session.

### Docs

- The Stockbit page covers cookie-only accounts: copying the session from DevTools, the separate-window advice, and Stockbit's coming official OAuth sign-in.
