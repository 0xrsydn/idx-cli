### Security

- The Stockbit sign-in page takes its per-run secret from the operating system's random source and refuses a session posted from another website, so a page another site opened in your browser cannot push its own Stockbit account into idx. (#94)

### New Features

- `stockbit.login_url` (`IDX_STOCKBIT_LOGIN_URL`) names the address you publish the Stockbit sign-in page at (Tailscale Serve, a Cloudflare Tunnel, any reverse proxy), and `idx stockbit login` and `stockbit_login` then hand out a link under it, so a sign-in on a server no longer needs an `ssh -L` forward. (#94)
- `stockbit.login_listen` (`IDX_STOCKBIT_LOGIN_LISTEN`) sets where that page listens, 127.0.0.1:7878 by default; idx warns when it listens beyond the machine. (#94)
- `ownership_status` says how old the latest KSEI release is and whether a newer one is expected, with the step to take, so an agent knows when to call `ownership_sync` or to tell you to run `idx ownership sync`. (#94)

### Improvements

- The Stockbit sign-in page waits 15 minutes, where it waited 5, which was short for a link that reaches you through a chat. (#94)
- The sign-in page works through any proxy or forwarded port: its bookmarklet and its form use the address your browser opened it at, where they were fixed to 127.0.0.1 and the page's own port. (#94)
- With a listen address or public address set, the sign-in page fails when its port is taken, where it would move to a port your proxy does not forward. (#94)
- idx-mcp's server instructions say when to refresh ownership data (naming `ownership_sync` only when the server runs with `--allow-sync`) and how to start a Stockbit sign-in, and every tool carries a title and the MCP read-only, idempotent and open-world hints. (#94)

### Output Changes

- `stockbit_login` and `stockbit_status` add `listen` (the address the page listens on) to a page sign-in, and leave `forward` out when the page has a public address or listens beyond 127.0.0.1. (#94)
- `ownership_status` (MCP) adds `latest_age_days`, `newer_release_expected` and, when there is something to do, `next`. (#94)
- Tool definitions gain `title` and `annotations`; names and input schemas are unchanged. (#94)

### Docs

- The Stockbit page shows how to publish the sign-in page with Tailscale Serve or a Cloudflare Tunnel and what protects it there. (#94)
