# Changelog entries

A pull request that changes what users or agents see adds
`changes/unreleased/<branch-name>.md` (`fix/mcp-warnings` adds
`mcp-warnings.md`), so stacked PRs never conflict. Refactors, CI-only and
test-only changes need none.

Write each bullet as one sentence for the user, saying what changed for them,
ending with the PR number:

```markdown
### Bug Fixes

- `ownership import` reads IDX's register from October 2026 on, which adds a `CONTROLLER_OR_AFFILIATE` column. (#79)
```

- `Security`: vulnerabilities, with what an attacker could do
- `New Features`: new commands, tools, flags and providers
- `Bug Fixes`: wrong output, crashes, failures
- `Improvements`: speed, robustness, help text, distribution
- `Output Changes`: any change to JSON fields, MCP results, error codes or
  exit codes that scripts and agents read; start a breaking one with
  **Breaking:**
- `Docs`: user-facing documentation
- `Testing`: what was verified, when a release needs to say so
- `Notes`: dependencies, requirements, known limits

`changes/unreleased/summary.md` (optional, no headings) opens a release's
notes, for example "**Upgrade from 0.3.2**: ...".
