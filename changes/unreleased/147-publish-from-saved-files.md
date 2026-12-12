### Improvements

- The ownership snapshot publisher can publish from files saved in a browser: `scripts/publish-ownership-snapshot.sh --list-file <list.json> --report-dir <dir>` reads IDX's file list and the XLSX reports from disk and fetches nothing from IDX, for when idx.co.id challenges every non-browser client. It lists every report missing from the directory before importing anything. (#147)
- curl-impersonate fallback also tries the Chrome 145, Firefox 147 and Safari 26 profiles. (#147)

### Output Changes

- When Cloudflare challenges every curl-impersonate profile, the `CLOUDFLARECHALLENGE` message now says "Cloudflare challenged all N curl-impersonate profiles" instead of naming only the last profile tried. (#147)
