---
title: Upgrade
description: Upgrade idx and idx-mcp, restart your MCP client, and read what breaks before you upgrade.
sidebar:
  label: Upgrading
---

`idx version` prints what you run. Upgrade the way you installed it, then
restart every MCP client that runs `idx-mcp`.

## The channels

| Installed with | Upgrade | Notes |
| --- | --- | --- |
| npm | `npm install -g idx-cli@latest` | `idx-mcp` upgrades with it; `npx` users always get the latest |
| install script | run the script again | `curl -fsSL https://raw.githubusercontent.com/0xrsydn/idx-cli/main/install.sh \| sh` |
| Cargo | `cargo install idx-cli --force`, then `cargo install idx-mcp --force` | Rebuilds from source |
| Nix | `nix profile upgrade idx-cli` or install the new flake input | Bundles the helper tools for `ownership import` |

After upgrading:

1. `idx version` again, so you know which binary answers.
2. `idx ownership sync` for new KSEI months. It does nothing when you are
   already current.
3. Restart the clients that run `idx-mcp` (Claude Code, Codex, Cursor,
   opencode, pi, Hermes). A client keeps the old process until you do.

Caches and the ownership database carry versions of their own: a new release
starts fresh cache buckets where a parser changed, and `ownership sync` applies
database migrations as it imports. Nothing needs clearing by hand.

## Read what breaks first

Each release's page carries an **Upgrading** block with every `**Breaking:**`
change, for example:

- [0.6.0](/changelog/0.6.0/) removed `stocks screen --region`, renamed the
  earnings year-ago fields, and made `risk.debt_to_equity` a ratio.
- [0.5.0](/changelog/0.5.0/) added exit `6` for a Cloudflare challenge, so a
  script that retried on exit `4` for idx.co.id needed a second case.
- [0.3.0](/changelog/0.3.0/) changed the default output when piped to JSON and
  gave errors their exit codes.

Browse the [changelog](/changelog/) for the rest. To follow releases, subscribe
to [/changelog.xml](/changelog.xml).

## Scripts and agents

Check `idx version` in CI before parsing output; a version bump can change
fields (each release page lists them under **Output Changes**). Agents can read
the same pages as Markdown, for example `/changelog/0.6.0.md`.

## Removing idx

The [install page](/start/install/#uninstall) has the uninstall steps,
including `claude mcp remove idx` and the files idx keeps.
