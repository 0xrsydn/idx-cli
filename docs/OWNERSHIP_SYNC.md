# Ownership Snapshot Sync

`idx ownership sync` installs a maintained SQLite snapshot into the local
ownership DB. It is manifest-driven, so a snapshot can be published on GitHub
releases, object storage or a local path without changing the CLI.
Publishing is a maintainer task; see `docs/OWNERSHIP_PUBLISH.md`.

## Manifest (schema version 1)

```json
{
  "schema_version": 1,
  "generated_at": "2026-03-31T12:00:00Z",
  "source": {
    "family": "above1",
    "listing_page_url": "https://www.idx.co.id/id/berita/pengumuman/",
    "query_url": "https://www.idx.co.id/primary/NewsAnnouncement/GetAllAnnouncement?...",
    "pdf_url": "https://www.idx.co.id/StaticData/NewsAndAnnouncement/...pdf",
    "title": "Pemegang Saham di atas 1% (KSEI)",
    "publish_date": "2026-03-10T00:00:00",
    "original_filename": "b9b638e5a8_8928aca255.pdf"
  },
  "snapshot": {
    "kind": "sqlite",
    "compression": "none",
    "version": "2026-02-27",
    "download_url": "https://example.com/ownership-snapshot-2026-02-27-<sha256>.sqlite",
    "sqlite_sha256": "<64-char hex sha256>",
    "size_bytes": 123456,
    "release_count": 2,
    "latest_as_of_date": "2026-02-27",
    "latest_release_sha256": "<latest ownership_releases.sha256>",
    "latest_row_count": 7261,
    "ticker_count": 955,
    "replaces_sqlite_sha256": ["<sqlite_sha256 of an earlier build for this date>"]
  }
}
```

- `source` is optional provenance. `source.pdf_url` is a legacy name: since
  June 2026 it holds the XLSX URL.
- Consumers follow `download_url` and verify it by `sqlite_sha256` and
  `size_bytes`; the asset's file name is not part of the contract.
- `replaces_sqlite_sha256` lists earlier builds for the same
  `latest_as_of_date` (for example after a parser fix) that this snapshot
  supersedes. Clients up to v0.2.x ignore it.
