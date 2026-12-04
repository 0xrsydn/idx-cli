---
name: idx-release
description: Cut or check a versioned idx-cli app release (vX.Y.Z) with scripts/release.sh. Use when Codex needs to pick the next version, prepare the release commit, or verify a published GitHub release. Not for the ownership-snapshot-current snapshot release.
---

# IDX Release

`scripts/release.sh` does the mechanics; run it from a clean checkout in `nix develop`.

1. `scripts/release.sh status`: current version, last tag, unreleased entries, a
   suggested bump, and whether every version field agrees.
2. Choose the version. Before 1.0, any `**Breaking:**` entry or new feature means
   a minor bump (0.5.2 -> 0.6.0); fixes only mean a patch (0.5.2 -> 0.5.3). The
   suggestion only counts headings and markers: read the entries, since one
   filed under New Features may really be a fix.
3. `scripts/release.sh prepare X.Y.Z`: folds `changes/unreleased/` into
   `CHANGELOG.md` and bumps every version field. Review the new section, then
   show the user the commands it prints.
4. After the release workflow finishes, `scripts/release.sh verify X.Y.Z`.

Ask the user before each step that leaves the machine, and run it only on their
explicit approval: the commit, `git tag`, `git push`, `cargo publish`,
`npm publish`, `gh release edit`, `gh workflow run`. Tags are never moved and
published versions can never be republished.
