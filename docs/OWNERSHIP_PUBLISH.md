# Ownership Snapshot Publishing

Maintainer workflow for the snapshot that `idx ownership sync` consumes. The
consumer contract is in `docs/OWNERSHIP_SYNC.md`.

## Running the Publisher

Packaged (for hosts; no checkout or cargo build):

```bash
nix build github:0xrsydn/idx-cli#ownership-publisher
./result/bin/idx-ownership-publish --output-dir /var/lib/idx/ownership-snapshot/current --history 2
./result/bin/idx-ownership-freshness --max-age-days 40
```

From a checkout:

```bash
nix develop --command scripts/publish-ownership-snapshot.sh \
  --build \
  --idx-bin ./target/debug/idx \
  --output-dir dist/ownership-snapshot \
  --repo 0xrsydn/idx-cli \
  --release-tag ownership-snapshot-current
```

Publishing needs `GH_TOKEN` with permission to upload release assets. The
manifest is the commit point: it is uploaded last.

## Alerting

The source lands 2-3 days after month end, so a 40-day freshness limit trips
only when publishing has stopped. `blocked` (a Cloudflare challenge) means
retry on the next run; one run getting through per month is enough, so stale
data is what should alert:

| Result | Snapshot | Action |
| --- | --- | --- |
| `published` or `up-to-date` | fresh | none |
| `blocked` | fresh | none; the next daily run retries |
| `blocked` | stale | alert: retry, or import the file by hand |
| `FAILED` | either | alert at once |

IDX has returned `403` to GitHub-hosted runners, so unattended publishing runs
on a self-hosted machine IDX accepts (`contrib/systemd/`). XLSX uploads were
observed on the 2nd-3rd of each month around 02:00-04:00 UTC; a daily
idempotent run makes the exact day irrelevant.

## Snapshot Size Limit

idx clients up to v0.2.3 cap the snapshot at **10 MiB** (10,485,760 bytes) of
uncompressed SQLite. A larger snapshot breaks `idx ownership sync` for every
such install (2026-09-25, with `--history 5`). Each month of history adds
about 2.4 MB:

| `--history` | months | size (2026-08-31) |
| --- | --- | --- |
| 2 | 3 | 8,171,520 |
| 3 | 4 | 10,510,336 (too large) |
| 5 | 6 | 15,290,368 (too large) |

Raise `--max-snapshot-bytes` only once pre-v0.2.4 clients are rare.
