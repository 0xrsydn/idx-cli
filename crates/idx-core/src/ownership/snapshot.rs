use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::get_config_value;
use crate::error::IdxError;
use crate::ownership::db;
use crate::ownership::types::OwnershipRelease;

pub const SNAPSHOT_MANIFEST_CONFIG_KEY: &str = "ownership.snapshot_manifest";
pub const SNAPSHOT_MANIFEST_ENV: &str = "IDX_OWNERSHIP_SNAPSHOT_MANIFEST";
pub const SNAPSHOT_MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_SNAPSHOT_MANIFEST_URL: &str = "https://github.com/0xrsydn/idx-cli/releases/download/ownership-snapshot-current/ownership-snapshot-manifest.json";

/// ureq caps response bodies at 10 MiB by default. Snapshots with several
/// months of history exceed that (history 3 is ~10.5 MB), so the download is
/// bounded by the manifest's `size_bytes` instead, never above 1 GiB. The body
/// is still verified against that size and the SHA-256 afterwards.
pub(crate) const SNAPSHOT_DOWNLOAD_LIMIT_BYTES: u64 = 1024 * 1024 * 1024;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipSnapshotManifest {
    pub schema_version: u32,
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<OwnershipSnapshotSource>,
    pub snapshot: OwnershipSnapshotArtifact,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipSnapshotSource {
    pub family: String,
    pub listing_page_url: String,
    pub query_url: String,
    pub pdf_url: String,
    pub title: String,
    pub publish_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipSnapshotArtifact {
    pub kind: String,
    pub compression: String,
    pub version: String,
    pub download_url: String,
    pub sqlite_sha256: String,
    pub size_bytes: u64,
    pub release_count: usize,
    pub latest_as_of_date: NaiveDate,
    pub latest_release_sha256: String,
    pub latest_row_count: usize,
    pub ticker_count: usize,
    /// `sqlite_sha256` of earlier builds published for the same
    /// `latest_as_of_date` that this snapshot replaces (e.g. after a parser
    /// fix). A local database still byte-identical to one of them is updated
    /// without `--force`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces_sqlite_sha256: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipSyncAction {
    Installed,
    Updated,
    Refreshed,
    NoChange,
    SkippedNewer,
    SkippedDiverged,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OwnershipSyncResult {
    pub action: OwnershipSyncAction,
    pub manifest: String,
    pub db_path: String,
    pub snapshot_version: String,
    pub latest_as_of_date: NaiveDate,
    pub release_count: usize,
    pub ticker_count: usize,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct LocalSnapshotState {
    /// SHA-256 of the database file. Queries leave a synced file
    /// byte-identical, so this identifies an unmodified published snapshot.
    /// `None` when committed changes could not be checkpointed out of the
    /// WAL, so the file alone does not show the database's contents.
    file_sha256: Option<String>,
    latest_release: Option<OwnershipRelease>,
    release_count: usize,
}

#[derive(Debug, Clone)]
struct SyncDecision {
    action: OwnershipSyncAction,
    should_download: bool,
    reason: String,
}

pub fn resolve_manifest_source(explicit: Option<&str>) -> Result<String, IdxError> {
    let env_value = std::env::var(SNAPSHOT_MANIFEST_ENV).ok();
    let config_value = get_config_value(SNAPSHOT_MANIFEST_CONFIG_KEY)?;

    resolve_manifest_source_with(explicit, env_value.as_deref(), config_value.as_deref())
}

fn resolve_manifest_source_with(
    explicit: Option<&str>,
    env_value: Option<&str>,
    config_value: Option<&str>,
) -> Result<String, IdxError> {
    for value in [explicit, env_value, config_value].into_iter().flatten() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    Ok(DEFAULT_SNAPSHOT_MANIFEST_URL.to_string())
}

pub fn fetch_manifest(source: &str) -> Result<OwnershipSnapshotManifest, IdxError> {
    let raw = read_text(source, "ownership snapshot manifest")?;
    parse_manifest(&raw)
}

pub fn parse_manifest(raw: &str) -> Result<OwnershipSnapshotManifest, IdxError> {
    let manifest: OwnershipSnapshotManifest = serde_json::from_str(raw).map_err(|e| {
        IdxError::ParseError(format!(
            "failed to parse ownership snapshot manifest JSON: {e}"
        ))
    })?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// `lock(resolved_db_path, exclusive)` takes the database's lock: shared
/// while inspecting the local database, exclusive while rechecking and
/// installing, and never held during the downloads. The path is resolved
/// once, so the lock and the replaced file are always the same database.
pub fn sync_snapshot<L>(
    manifest_source: &str,
    db_path: &Path,
    force: bool,
    lock: impl Fn(&Path, bool) -> Result<L, IdxError>,
) -> Result<OwnershipSyncResult, IdxError> {
    // Results report the configured path; files are read and replaced at the
    // resolved one, so a symlinked path updates its target instead of being
    // overwritten with a regular file.
    let configured_db_path = db_path;
    let resolved_db_path = db::resolve_db_path(db_path)?;
    let db_path = resolved_db_path.as_path();
    let manifest = fetch_manifest(manifest_source)?;
    {
        let _lock = lock(db_path, true)?;
        recover_interrupted_install(db_path)?;
    }
    let local_state = {
        let _shared = lock(db_path, false)?;
        inspect_local_db(db_path)?
    };
    let decision = build_sync_decision(local_state.as_ref(), &manifest.snapshot, force);

    if !decision.should_download {
        return Ok(OwnershipSyncResult {
            action: decision.action,
            manifest: manifest_source.to_string(),
            db_path: configured_db_path.display().to_string(),
            snapshot_version: manifest.snapshot.version.clone(),
            latest_as_of_date: manifest.snapshot.latest_as_of_date,
            release_count: manifest.snapshot.release_count,
            ticker_count: manifest.snapshot.ticker_count,
            reason: decision.reason,
        });
    }

    if manifest.snapshot.size_bytes > SNAPSHOT_DOWNLOAD_LIMIT_BYTES {
        return Err(IdxError::InvalidInput(format!(
            "ownership snapshot manifest reports {} bytes, above the {} byte limit",
            manifest.snapshot.size_bytes, SNAPSHOT_DOWNLOAD_LIMIT_BYTES
        )));
    }
    // A body larger than the manifest says is rejected while downloading
    // (ureq fails once a body reaches its limit, hence the +1); the exact size
    // and SHA-256 are verified afterwards.
    check_download_source(manifest_source, &manifest.snapshot.download_url)?;
    let bytes = read_bytes(
        &manifest.snapshot.download_url,
        "ownership snapshot SQLite",
        manifest.snapshot.size_bytes + 1,
    )?;
    validate_downloaded_bytes(&bytes, &manifest.snapshot)?;

    let temp_path = build_temp_path(db_path);
    if let Some(parent) = temp_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            IdxError::Io(format!(
                "failed to create snapshot temp directory {}: {e}",
                parent.display()
            ))
        })?;
    }
    fs::write(&temp_path, &bytes).map_err(|e| {
        IdxError::Io(format!(
            "failed to write downloaded snapshot {}: {e}",
            temp_path.display()
        ))
    })?;

    let install_result = (|| -> Result<(), IdxError> {
        validate_snapshot_db(&temp_path, &manifest.snapshot)?;
        let _lock = lock(db_path, true)?;
        // The decision was made before the download; an import or edit that
        // landed since must not be overwritten without --force.
        if !force && !same_local_state(local_state.as_ref(), inspect_local_db(db_path)?.as_ref()) {
            return Err(IdxError::DatabaseError(
                "the local ownership database changed during sync; rerun `idx ownership sync`"
                    .to_string(),
            ));
        }
        install_snapshot_file(&temp_path, db_path)
    })();

    if install_result.is_err() {
        let _ = fs::remove_file(&temp_path);
        let _ = remove_sqlite_sidecars(&temp_path);
    }
    install_result?;

    Ok(OwnershipSyncResult {
        action: decision.action,
        manifest: manifest_source.to_string(),
        db_path: configured_db_path.display().to_string(),
        snapshot_version: manifest.snapshot.version.clone(),
        latest_as_of_date: manifest.snapshot.latest_as_of_date,
        release_count: manifest.snapshot.release_count,
        ticker_count: manifest.snapshot.ticker_count,
        reason: decision.reason,
    })
}

fn validate_manifest(manifest: &OwnershipSnapshotManifest) -> Result<(), IdxError> {
    if manifest.schema_version != SNAPSHOT_MANIFEST_SCHEMA_VERSION {
        return Err(IdxError::ParseError(format!(
            "unsupported ownership snapshot manifest schema_version {}; expected {}",
            manifest.schema_version, SNAPSHOT_MANIFEST_SCHEMA_VERSION
        )));
    }

    if manifest.generated_at.trim().is_empty() {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest is missing generated_at".to_string(),
        ));
    }

    if let Some(source) = &manifest.source {
        if source.family.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.family".to_string(),
            ));
        }
        if source.listing_page_url.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.listing_page_url".to_string(),
            ));
        }
        if source.query_url.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.query_url".to_string(),
            ));
        }
        if source.pdf_url.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.pdf_url".to_string(),
            ));
        }
        if source.title.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.title".to_string(),
            ));
        }
        if source.publish_date.trim().is_empty() {
            return Err(IdxError::ParseError(
                "ownership snapshot manifest is missing source.publish_date".to_string(),
            ));
        }
    }

    let snapshot = &manifest.snapshot;
    if snapshot.kind.trim() != "sqlite" {
        return Err(IdxError::Unsupported(format!(
            "ownership snapshot kind `{}` is not supported; expected `sqlite`",
            snapshot.kind
        )));
    }
    if snapshot.compression.trim() != "none" {
        return Err(IdxError::Unsupported(format!(
            "ownership snapshot compression `{}` is not supported; expected `none`",
            snapshot.compression
        )));
    }
    if snapshot.version.trim().is_empty() {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest is missing snapshot.version".to_string(),
        ));
    }
    if snapshot.download_url.trim().is_empty() {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest is missing snapshot.download_url".to_string(),
        ));
    }
    if snapshot.size_bytes == 0 {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest reported size_bytes=0".to_string(),
        ));
    }
    if snapshot.release_count == 0 {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest reported release_count=0".to_string(),
        ));
    }
    if snapshot.latest_row_count == 0 {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest reported latest_row_count=0".to_string(),
        ));
    }
    if snapshot.ticker_count == 0 {
        return Err(IdxError::ParseError(
            "ownership snapshot manifest reported ticker_count=0".to_string(),
        ));
    }

    validate_sha256_hex(&snapshot.sqlite_sha256, "snapshot.sqlite_sha256")?;
    validate_sha256_hex(
        &snapshot.latest_release_sha256,
        "snapshot.latest_release_sha256",
    )?;
    for sha256 in &snapshot.replaces_sqlite_sha256 {
        validate_sha256_hex(sha256, "snapshot.replaces_sqlite_sha256")?;
    }

    Ok(())
}

fn validate_sha256_hex(value: &str, field_name: &str) -> Result<(), IdxError> {
    let trimmed = value.trim();
    if trimmed.len() != 64 || !trimmed.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(IdxError::ParseError(format!(
            "ownership snapshot manifest field `{field_name}` must be a 64-character hex sha256"
        )));
    }
    Ok(())
}

fn inspect_local_db(db_path: &Path) -> Result<Option<LocalSnapshotState>, IdxError> {
    if !db_path.exists() {
        return Ok(None);
    }

    // Schema setup first: it may write to an empty database, and hashing
    // afterwards keeps two inspections of an unchanged database equal.
    let releases = {
        let conn = Connection::open(db_path).map_err(|e| {
            IdxError::DatabaseError(format!("failed to open {}: {e}", db_path.display()))
        })?;
        db::ensure_schema(&conn)?;
        db::query_releases(&conn)?
    };

    let file_sha256 = if checkpoint_wal(db_path) {
        let bytes = fs::read(db_path)
            .map_err(|e| IdxError::Io(format!("failed to read {}: {e}", db_path.display())))?;
        Some(sha256_hex(&bytes))
    } else {
        None
    };

    Ok(Some(LocalSnapshotState {
        file_sha256,
        latest_release: releases.first().cloned(),
        release_count: releases.len(),
    }))
}

fn same_local_state(
    before: Option<&LocalSnapshotState>,
    after: Option<&LocalSnapshotState>,
) -> bool {
    match (before, after) {
        (None, None) => true,
        (Some(before), Some(after)) => {
            before.file_sha256.is_some()
                && before.file_sha256 == after.file_sha256
                && before.release_count == after.release_count
        }
        _ => false,
    }
}

/// Moves committed WAL frames into the database file, so its hash covers local
/// edits too. Returns false when changes remain in the WAL.
fn checkpoint_wal(db_path: &Path) -> bool {
    let wal_path = sidecar_path(db_path, "-wal");
    let wal_is_empty = || fs::metadata(&wal_path).map_or(true, |meta| meta.len() == 0);
    if wal_is_empty() {
        return true;
    }
    if let Ok(conn) = Connection::open(db_path) {
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
    wal_is_empty()
}

fn build_sync_decision(
    local: Option<&LocalSnapshotState>,
    snapshot: &OwnershipSnapshotArtifact,
    force: bool,
) -> SyncDecision {
    if force {
        return SyncDecision {
            action: if local.is_some() {
                OwnershipSyncAction::Refreshed
            } else {
                OwnershipSyncAction::Installed
            },
            should_download: true,
            reason: "force refresh requested".to_string(),
        };
    }

    let Some(local) = local else {
        return SyncDecision {
            action: OwnershipSyncAction::Installed,
            should_download: true,
            reason: "local ownership database does not exist yet".to_string(),
        };
    };

    let Some(latest) = &local.latest_release else {
        return SyncDecision {
            action: OwnershipSyncAction::Updated,
            should_download: true,
            reason: "local ownership database exists but has no imported releases".to_string(),
        };
    };

    if latest.as_of_date > snapshot.latest_as_of_date {
        return SyncDecision {
            action: OwnershipSyncAction::SkippedNewer,
            should_download: false,
            reason: format!(
                "local ownership database is newer than the published snapshot (local {} > snapshot {})",
                latest.as_of_date.format("%Y-%m-%d"),
                snapshot.latest_as_of_date.format("%Y-%m-%d")
            ),
        };
    }

    if latest.as_of_date < snapshot.latest_as_of_date {
        return SyncDecision {
            action: OwnershipSyncAction::Updated,
            should_download: true,
            reason: format!(
                "published snapshot advances local ownership data from {} to {}",
                latest.as_of_date.format("%Y-%m-%d"),
                snapshot.latest_as_of_date.format("%Y-%m-%d")
            ),
        };
    }

    let file_sha256 = local.file_sha256.as_deref();
    if file_sha256 == Some(snapshot.sqlite_sha256.as_str()) {
        return SyncDecision {
            action: OwnershipSyncAction::NoChange,
            should_download: false,
            reason: format!(
                "ownership snapshot already current at {} with {} release(s)",
                snapshot.latest_as_of_date.format("%Y-%m-%d"),
                snapshot.release_count
            ),
        };
    }

    // A rebuild never silently drops history the local database has.
    if snapshot.release_count >= local.release_count
        && snapshot
            .replaces_sqlite_sha256
            .iter()
            .any(|sha256| file_sha256.is_some_and(|local| sha256.eq_ignore_ascii_case(local)))
    {
        return SyncDecision {
            action: OwnershipSyncAction::Updated,
            should_download: true,
            reason: format!(
                "published snapshot for {} was rebuilt; replacing the earlier build",
                snapshot.latest_as_of_date.format("%Y-%m-%d")
            ),
        };
    }

    // A same-date rebuild replaces the local file only through
    // `replaces_sqlite_sha256` above; differing row counts alone would let a
    // replayed older build undo a corrected one.
    if latest.sha256 == snapshot.latest_release_sha256
        && latest.row_count == snapshot.latest_row_count
    {
        if local.release_count < snapshot.release_count {
            return SyncDecision {
                action: OwnershipSyncAction::Updated,
                should_download: true,
                reason: format!(
                    "local ownership database is missing historical releases (local {} < snapshot {})",
                    local.release_count, snapshot.release_count
                ),
            };
        }

        if local.release_count == snapshot.release_count {
            return SyncDecision {
                action: OwnershipSyncAction::NoChange,
                should_download: false,
                reason: format!(
                    "ownership snapshot already current at {} with {} release(s)",
                    snapshot.latest_as_of_date.format("%Y-%m-%d"),
                    snapshot.release_count
                ),
            };
        }
    }

    SyncDecision {
        action: OwnershipSyncAction::SkippedDiverged,
        should_download: false,
        reason: format!(
            "local ownership database differs from the published snapshot for {}; sync with force to replace it",
            snapshot.latest_as_of_date.format("%Y-%m-%d")
        ),
    }
}

/// A manifest fetched over HTTP(S) must not name a local file: it could make
/// sync read a device such as /dev/zero, or any local file. A local manifest
/// (the user's own) may.
fn check_download_source(manifest_source: &str, download_url: &str) -> Result<(), IdxError> {
    if is_http_source(manifest_source) && !is_http_source(download_url) {
        return Err(IdxError::InvalidInput(format!(
            "ownership snapshot manifest from {manifest_source} names a non-HTTP(S) download_url: {download_url}"
        )));
    }
    Ok(())
}

fn validate_downloaded_bytes(
    bytes: &[u8],
    snapshot: &OwnershipSnapshotArtifact,
) -> Result<(), IdxError> {
    let size_bytes = u64::try_from(bytes.len()).map_err(|e| {
        IdxError::ParseError(format!("snapshot download too large to validate: {e}"))
    })?;
    if size_bytes != snapshot.size_bytes {
        return Err(IdxError::ParseError(format!(
            "ownership snapshot size mismatch: manifest expected {} bytes, downloaded {} bytes",
            snapshot.size_bytes, size_bytes
        )));
    }

    let actual_sha256 = sha256_hex(bytes);
    if actual_sha256 != snapshot.sqlite_sha256 {
        return Err(IdxError::ParseError(format!(
            "ownership snapshot checksum mismatch: manifest expected {}, downloaded {}",
            snapshot.sqlite_sha256, actual_sha256
        )));
    }

    Ok(())
}

fn validate_snapshot_db(path: &Path, snapshot: &OwnershipSnapshotArtifact) -> Result<(), IdxError> {
    let conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| {
            IdxError::DatabaseError(format!(
                "failed to open downloaded snapshot {}: {e}",
                path.display()
            ))
        })?;

    let quick_check: String = conn
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|e| IdxError::DatabaseError(format!("snapshot quick_check failed: {e}")))?;
    if quick_check.trim() != "ok" {
        return Err(IdxError::DatabaseError(format!(
            "snapshot quick_check failed: {quick_check}"
        )));
    }

    let releases = db::query_releases(&conn)?;
    if releases.len() != snapshot.release_count {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot release_count mismatch: manifest expected {}, sqlite has {}",
            snapshot.release_count,
            releases.len()
        )));
    }

    let latest = releases.first().ok_or_else(|| {
        IdxError::ParseError("downloaded snapshot sqlite had no ownership releases".to_string())
    })?;

    if latest.as_of_date != snapshot.latest_as_of_date {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot latest_as_of_date mismatch: manifest expected {}, sqlite has {}",
            snapshot.latest_as_of_date.format("%Y-%m-%d"),
            latest.as_of_date.format("%Y-%m-%d")
        )));
    }
    if latest.sha256 != snapshot.latest_release_sha256 {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot latest_release_sha256 mismatch: manifest expected {}, sqlite has {}",
            snapshot.latest_release_sha256, latest.sha256
        )));
    }
    if latest.row_count != snapshot.latest_row_count {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot latest_row_count mismatch: manifest expected {}, sqlite has {}",
            snapshot.latest_row_count, latest.row_count
        )));
    }
    let stored_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ksei_holdings WHERE release_sha256 = ?1",
            rusqlite::params![latest.sha256],
            |row| row.get(0),
        )
        .map_err(|e| IdxError::DatabaseError(format!("failed counting snapshot holdings: {e}")))?;
    if usize::try_from(stored_rows).ok() != Some(snapshot.latest_row_count) {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot holds {stored_rows} rows for its latest release; manifest expected {}",
            snapshot.latest_row_count
        )));
    }

    let ticker_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickers", [], |row| row.get(0))
        .map_err(|e| IdxError::DatabaseError(format!("failed counting snapshot tickers: {e}")))?;
    let ticker_count = usize::try_from(ticker_count)
        .map_err(|e| IdxError::DatabaseError(format!("invalid snapshot ticker_count: {e}")))?;
    if ticker_count != snapshot.ticker_count {
        return Err(IdxError::ParseError(format!(
            "downloaded snapshot ticker_count mismatch: manifest expected {}, sqlite has {}",
            snapshot.ticker_count, ticker_count
        )));
    }

    Ok(())
}

fn build_temp_path(db_path: &Path) -> PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ownership.db");
    let temp_name = format!(".{file_name}.sync-{}.tmp", fastrand::u64(..));
    match db_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(temp_name),
        _ => PathBuf::from(temp_name),
    }
}

fn install_snapshot_file(temp_path: &Path, db_path: &Path) -> Result<(), IdxError> {
    // Validation opened the temp database; its sidecars are named after it.
    remove_sqlite_sidecars(temp_path)?;
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            IdxError::Io(format!(
                "failed to create ownership database directory {}: {e}",
                parent.display()
            ))
        })?;
    }

    // One rename replaces the old database atomically: a crash leaves either
    // the old file or the new one, never neither. Queries do not write to a
    // synced file, so its sidecars hold no data and go first.
    remove_sqlite_sidecars(db_path)?;
    fs::rename(temp_path, db_path).map_err(|e| {
        IdxError::Io(format!(
            "failed to install ownership snapshot into {}: {e}",
            db_path.display()
        ))
    })?;

    remove_sqlite_sidecars(db_path)?;
    Ok(())
}

/// Versions before 0.3.3 moved the database to a backup before installing;
/// a crash between the two renames left only the backup. Restore it, or drop
/// it when the database is there. Runs before the local database is
/// inspected, so the restored one gets the usual newer/modified safeguards
/// and stays in place if the download then fails.
fn recover_interrupted_install(db_path: &Path) -> Result<(), IdxError> {
    let backup_path = build_backup_path(db_path);
    if !backup_path.exists() {
        return Ok(());
    }
    let result = if db_path.exists() {
        fs::remove_file(&backup_path)
    } else {
        fs::rename(&backup_path, db_path)
    };
    result.map_err(|e| {
        IdxError::Io(format!(
            "failed to resolve leftover backup {}: {e}",
            backup_path.display()
        ))
    })
}

fn build_backup_path(db_path: &Path) -> PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ownership.db");
    let backup_name = format!(".{file_name}.sync-backup");
    match db_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(backup_name),
        _ => PathBuf::from(backup_name),
    }
}

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let file_name = format!(
        "{}{suffix}",
        db_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("ownership.db")
    );
    match db_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(&file_name),
        _ => PathBuf::from(&file_name),
    }
}

fn remove_sqlite_sidecars(db_path: &Path) -> Result<(), IdxError> {
    for suffix in ["-wal", "-shm"] {
        let sidecar = sidecar_path(db_path, suffix);

        if sidecar.exists() {
            fs::remove_file(&sidecar).map_err(|e| {
                IdxError::Io(format!(
                    "failed to remove SQLite sidecar {}: {e}",
                    sidecar.display()
                ))
            })?;
        }
    }

    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read_text(source: &str, context: &str) -> Result<String, IdxError> {
    if is_http_source(source) {
        let response = crate::http::agent(crate::http::Timeouts::DOWNLOAD)
            .get(source)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json,text/plain;q=0.9,*/*;q=0.8")
            .call()
            .map_err(|e| IdxError::Http(format!("failed to fetch {context}: {e}")))?;
        return response
            .into_body()
            .with_config()
            .limit(MANIFEST_LIMIT_BYTES)
            .read_to_string()
            .map_err(|e| IdxError::Http(format!("failed reading {context} body: {e}")));
    }

    let path = local_source_path(source);
    // One byte over the limit tells an oversized manifest from one that fits.
    let bytes = read_local_bounded(&path, context, MANIFEST_LIMIT_BYTES + 1)?;
    if bytes.len() as u64 > MANIFEST_LIMIT_BYTES {
        return Err(IdxError::InvalidInput(format!(
            "{context} {} is larger than {MANIFEST_LIMIT_BYTES} bytes",
            path.display()
        )));
    }
    String::from_utf8(bytes).map_err(|e| {
        IdxError::ParseError(format!("{context} {} is not UTF-8: {e}", path.display()))
    })
}

/// A manifest is a few KB; anything near this is not one.
const MANIFEST_LIMIT_BYTES: u64 = 1 << 20;

fn read_bytes(source: &str, context: &str, limit_bytes: u64) -> Result<Vec<u8>, IdxError> {
    if is_http_source(source) {
        let response = crate::http::agent(crate::http::Timeouts::DOWNLOAD)
            .get(source)
            .header("User-Agent", USER_AGENT)
            .header(
                "Accept",
                "application/octet-stream,application/x-sqlite3,*/*;q=0.8",
            )
            .call()
            .map_err(|e| IdxError::Http(format!("failed to fetch {context}: {e}")))?;
        return response
            .into_body()
            .with_config()
            .limit(limit_bytes)
            .read_to_vec()
            .map_err(|e| {
                IdxError::Http(format!(
                    "failed reading {context} body (larger than the manifest's size_bytes?): {e}"
                ))
            });
    }

    read_local_bounded(&local_source_path(source), context, limit_bytes)
}

/// Reads at most `limit_bytes` of a regular file (not a device or FIFO); a
/// larger file comes back truncated and fails the caller's size check.
fn read_local_bounded(path: &Path, context: &str, limit_bytes: u64) -> Result<Vec<u8>, IdxError> {
    let read_error = |e: std::io::Error| {
        IdxError::Io(format!("failed to read {context} {}: {e}", path.display()))
    };
    let file = fs::File::open(path).map_err(read_error)?;
    if !file.metadata().map_err(read_error)?.is_file() {
        return Err(IdxError::InvalidInput(format!(
            "{context} {} is not a regular file",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, limit_bytes), &mut bytes)
        .map_err(read_error)?;
    Ok(bytes)
}

fn is_http_source(source: &str) -> bool {
    let normalized = source.trim().to_ascii_lowercase();
    normalized.starts_with("http://") || normalized.starts_with("https://")
}

fn local_source_path(source: &str) -> PathBuf {
    if let Some(path) = source.trim().strip_prefix("file://") {
        return PathBuf::from(path);
    }
    PathBuf::from(source.trim())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rusqlite::Connection;

    use super::{
        DEFAULT_SNAPSHOT_MANIFEST_URL, OwnershipSnapshotArtifact, OwnershipSnapshotManifest,
        OwnershipSnapshotSource, OwnershipSyncAction, SNAPSHOT_MANIFEST_SCHEMA_VERSION,
        build_sync_decision, check_download_source, parse_manifest, read_local_bounded,
        resolve_manifest_source_with, validate_snapshot_db,
    };
    use crate::ownership::db::{ensure_schema, insert_release};
    use crate::ownership::types::OwnershipRelease;

    #[test]
    fn parse_manifest_rejects_unknown_schema_version() {
        let raw = r#"{
          "schema_version": 99,
          "generated_at": "2026-03-31T12:00:00Z",
          "snapshot": {
            "kind": "sqlite",
            "compression": "none",
            "version": "2026-02-27",
            "download_url": "/tmp/ownership.sqlite",
            "sqlite_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "size_bytes": 123,
            "release_count": 2,
            "latest_as_of_date": "2026-02-27",
            "latest_release_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "latest_row_count": 100,
            "ticker_count": 5
          }
        }"#;

        let err = parse_manifest(raw).expect_err("schema_version should fail");
        assert!(
            err.to_string()
                .contains("unsupported ownership snapshot manifest schema_version")
        );
    }

    #[test]
    fn build_sync_decision_updates_same_latest_release_when_history_is_incomplete() {
        let snapshot = OwnershipSnapshotArtifact {
            kind: "sqlite".to_string(),
            compression: "none".to_string(),
            version: "2026-02-27".to_string(),
            download_url: "/tmp/ownership.sqlite".to_string(),
            sqlite_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            size_bytes: 123,
            release_count: 2,
            latest_as_of_date: NaiveDate::from_ymd_opt(2026, 2, 27).unwrap(),
            latest_release_sha256:
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            latest_row_count: 7261,
            ticker_count: 955,
            replaces_sqlite_sha256: Vec::new(),
        };
        let local = super::LocalSnapshotState {
            file_sha256: Some("d".repeat(64)),
            latest_release: Some(OwnershipRelease {
                id: 1,
                source_url: None,
                sha256: snapshot.latest_release_sha256.clone(),
                as_of_date: snapshot.latest_as_of_date,
                row_count: snapshot.latest_row_count,
                imported_at: 0,
            }),
            release_count: 1,
        };

        let decision = build_sync_decision(Some(&local), &snapshot, false);
        assert_eq!(decision.action, OwnershipSyncAction::Updated);
        assert!(decision.should_download);
        assert!(decision.reason.contains("missing historical releases"));
    }

    fn same_date_snapshot(replaces: Vec<String>) -> OwnershipSnapshotArtifact {
        OwnershipSnapshotArtifact {
            kind: "sqlite".to_string(),
            compression: "none".to_string(),
            version: "2026-09-30".to_string(),
            download_url: "/tmp/ownership.sqlite".to_string(),
            sqlite_sha256: "a".repeat(64),
            size_bytes: 123,
            release_count: 3,
            latest_as_of_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
            latest_release_sha256: "b".repeat(64),
            latest_row_count: 7154,
            ticker_count: 961,
            replaces_sqlite_sha256: replaces,
        }
    }

    /// A local database at the snapshot's date, release, and history.
    fn same_release_local(
        snapshot: &OwnershipSnapshotArtifact,
        file_sha256: &str,
    ) -> super::LocalSnapshotState {
        super::LocalSnapshotState {
            file_sha256: Some(file_sha256.to_string()),
            latest_release: Some(OwnershipRelease {
                id: 3,
                source_url: None,
                sha256: snapshot.latest_release_sha256.clone(),
                as_of_date: snapshot.latest_as_of_date,
                row_count: snapshot.latest_row_count,
                imported_at: 0,
            }),
            release_count: snapshot.release_count,
        }
    }

    #[test]
    fn build_sync_decision_replaces_an_unmodified_earlier_build() {
        let earlier = "e".repeat(64);
        let snapshot = same_date_snapshot(vec![earlier.clone()]);

        let decision = build_sync_decision(
            Some(&same_release_local(&snapshot, &earlier)),
            &snapshot,
            false,
        );
        assert_eq!(decision.action, OwnershipSyncAction::Updated);
        assert!(decision.should_download);
        assert!(
            decision.reason.contains("was rebuilt"),
            "{}",
            decision.reason
        );

        let current = same_release_local(&snapshot, &snapshot.sqlite_sha256);
        let decision = build_sync_decision(Some(&current), &snapshot, false);
        assert_eq!(decision.action, OwnershipSyncAction::NoChange);
        assert!(!decision.should_download);
    }

    #[test]
    fn a_synced_v1_snapshot_migrated_on_open_still_syncs_without_force() {
        let dir = std::env::temp_dir().join(format!(
            "idx-snapshot-v1-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("ownership.db");
        let mut snapshot = same_date_snapshot(Vec::new());
        snapshot.release_count = 1;
        snapshot.latest_row_count = 2;
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(crate::ownership::db::SCHEMA_V1).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            insert_release(
                &conn,
                &OwnershipRelease {
                    id: 0,
                    source_url: None,
                    sha256: snapshot.latest_release_sha256.clone(),
                    as_of_date: snapshot.latest_as_of_date,
                    row_count: snapshot.latest_row_count,
                    imported_at: 1,
                },
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO entities (canonical_name, created_at, updated_at)
                 VALUES ('DRS LO KHENG HONG', 0, 0), ('DRS. LO KHENG HONG', 0, 0);",
            )
            .unwrap();
        }
        let published = super::sha256_hex(&std::fs::read(&db_path).unwrap());

        ensure_schema(&Connection::open(&db_path).unwrap()).unwrap();
        let local = super::inspect_local_db(&db_path).unwrap().unwrap();
        assert_ne!(local.file_sha256.as_deref(), Some(published.as_str()));
        let again = super::inspect_local_db(&db_path).unwrap();
        assert!(super::same_local_state(Some(&local), again.as_ref()));

        snapshot.replaces_sqlite_sha256 = vec![published];
        let decision = build_sync_decision(Some(&local), &snapshot, false);
        assert_eq!(
            decision.action,
            OwnershipSyncAction::NoChange,
            "{}",
            decision.reason
        );

        let mut more_history = snapshot.clone();
        more_history.release_count = 2;
        let decision = build_sync_decision(Some(&local), &more_history, false);
        assert_eq!(decision.action, OwnershipSyncAction::Updated);

        let mut next_month = snapshot.clone();
        next_month.latest_as_of_date = NaiveDate::from_ymd_opt(2026, 10, 31).unwrap();
        next_month.latest_release_sha256 = "f".repeat(64);
        let decision = build_sync_decision(Some(&local), &next_month, false);
        assert_eq!(decision.action, OwnershipSyncAction::Updated);
        assert!(decision.should_download);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_sync_decision_never_drops_history_through_a_rebuild() {
        let earlier = "e".repeat(64);
        let mut snapshot = same_date_snapshot(vec![earlier.clone()]);
        snapshot.release_count = 1;
        let mut local = same_release_local(&snapshot, &earlier);
        local.release_count = 3;

        let decision = build_sync_decision(Some(&local), &snapshot, false);
        assert!(
            !decision.should_download,
            "a forced same-date rebuild with fewer releases lists the old build; a client \
             holding it keeps its history: {}",
            decision.reason
        );
    }

    #[test]
    fn build_sync_decision_ignores_a_replayed_older_build_for_the_same_date() {
        let snapshot = same_date_snapshot(Vec::new());
        let mut local = same_release_local(&snapshot, &"c".repeat(64));
        if let Some(release) = local.latest_release.as_mut() {
            release.row_count = 7200;
        }

        let decision = build_sync_decision(Some(&local), &snapshot, false);
        assert!(
            !decision.should_download,
            "local corrected build B (7200 rows) is not undone by an older build A (7154 rows) \
             that does not list B: {}",
            decision.reason
        );
    }

    #[test]
    fn validation_rejects_a_snapshot_whose_holdings_are_missing() {
        let snapshot = same_date_snapshot(Vec::new());
        let path = std::env::temp_dir().join(format!("idx-empty-{}.sqlite", fastrand::u64(..)));
        let conn = Connection::open(&path).unwrap();
        ensure_schema(&conn).unwrap();
        for (index, sha256) in ["1", "2"].into_iter().map(|c| c.repeat(64)).enumerate() {
            let as_of_date = NaiveDate::from_ymd_opt(2026, 7 + index as u32, 28).unwrap();
            insert_release(
                &conn,
                &OwnershipRelease {
                    id: 0,
                    source_url: None,
                    sha256,
                    as_of_date,
                    row_count: 1,
                    imported_at: 0,
                },
            )
            .unwrap();
        }
        insert_release(
            &conn,
            &OwnershipRelease {
                id: 0,
                source_url: None,
                sha256: snapshot.latest_release_sha256.clone(),
                as_of_date: snapshot.latest_as_of_date,
                row_count: snapshot.latest_row_count,
                imported_at: 0,
            },
        )
        .unwrap();
        for code in 0..snapshot.ticker_count {
            conn.execute(
                "INSERT INTO tickers (code) VALUES (?1)",
                [format!("T{code}")],
            )
            .unwrap();
        }
        drop(conn);

        let err = validate_snapshot_db(&path, &snapshot).expect_err("no holdings stored");
        assert!(
            err.to_string().contains("holds 0 rows"),
            "release metadata and manifest agree, but with no holdings stored installing it \
             would replace good data with nothing: {err}"
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn remote_manifests_may_not_name_local_artifacts() {
        let remote = "https://example.com/ownership-snapshot-manifest.json";
        assert!(check_download_source(remote, "/dev/zero").is_err());
        assert!(check_download_source(remote, "file:///etc/passwd").is_err());
        assert!(check_download_source(remote, "https://example.com/a.sqlite").is_ok());
        assert!(
            check_download_source("/tmp/manifest.json", "/tmp/a.sqlite").is_ok(),
            "the user's own local manifest may point at a local file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn local_reads_refuse_devices() {
        let err = read_local_bounded(std::path::Path::new("/dev/zero"), "snapshot", 16)
            .expect_err("a device is not a snapshot file");
        assert!(err.to_string().contains("not a regular file"), "{err}");
    }

    #[test]
    fn local_manifests_over_the_limit_are_rejected_not_truncated() {
        let path = std::env::temp_dir().join(format!("idx-manifest-{}.json", fastrand::u64(..)));
        std::fs::write(
            &path,
            vec![b' '; (super::MANIFEST_LIMIT_BYTES + 1) as usize],
        )
        .unwrap();

        let err = super::read_text(path.to_str().unwrap(), "manifest").unwrap_err();

        assert!(err.to_string().contains("larger than"), "{err}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn build_sync_decision_keeps_a_locally_modified_database() {
        let snapshot = same_date_snapshot(vec!["e".repeat(64)]);
        let local = same_release_local(&snapshot, &"f".repeat(64));

        let decision = build_sync_decision(Some(&local), &snapshot, false);
        assert_eq!(
            decision.action,
            OwnershipSyncAction::NoChange,
            "a file matching no published build (local imports or entity edits) is never replaced silently"
        );
        assert!(!decision.should_download);
    }

    #[test]
    fn manifest_rejects_malformed_replaced_sha256() {
        let mut manifest = OwnershipSnapshotManifest {
            schema_version: SNAPSHOT_MANIFEST_SCHEMA_VERSION,
            generated_at: "2026-10-14T00:00:00Z".to_string(),
            source: None,
            snapshot: same_date_snapshot(vec!["not-a-sha".to_string()]),
        };
        let err = parse_manifest(&serde_json::to_string(&manifest).unwrap())
            .expect_err("malformed replaced sha256");
        assert!(err.to_string().contains("replaces_sqlite_sha256"), "{err}");

        manifest.snapshot.replaces_sqlite_sha256.clear();
        let raw = serde_json::to_string(&manifest).unwrap();
        assert!(
            !raw.contains("replaces_sqlite_sha256"),
            "omitted when empty: {raw}"
        );
        parse_manifest(&raw).expect("manifest without replaced builds");
    }

    #[test]
    fn manifest_round_trip_parses_valid_payload() {
        let manifest = OwnershipSnapshotManifest {
            schema_version: SNAPSHOT_MANIFEST_SCHEMA_VERSION,
            generated_at: "2026-03-31T12:00:00Z".to_string(),
            source: Some(OwnershipSnapshotSource {
                family: "above1".to_string(),
                listing_page_url: "https://www.idx.co.id/id/berita/pengumuman/".to_string(),
                query_url: "https://www.idx.co.id/primary/NewsAnnouncement/GetAllAnnouncement?keywords=pemegang%20saham%20di%20atas%201&pageNumber=1&pageSize=10&lang=id".to_string(),
                pdf_url: "https://www.idx.co.id/StaticData/sample.pdf".to_string(),
                title: "Pemegang Saham di atas 1% (KSEI)".to_string(),
                publish_date: "2026-03-10T00:00:00".to_string(),
                original_filename: Some("sample.pdf".to_string()),
            }),
            snapshot: OwnershipSnapshotArtifact {
                kind: "sqlite".to_string(),
                compression: "none".to_string(),
                version: "2026-02-27".to_string(),
                download_url: "/tmp/ownership.sqlite".to_string(),
                sqlite_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    .to_string(),
                size_bytes: 123,
                release_count: 1,
                latest_as_of_date: NaiveDate::from_ymd_opt(2026, 2, 27).unwrap(),
                latest_release_sha256:
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                latest_row_count: 7261,
                ticker_count: 955,
                replaces_sqlite_sha256: vec![
                    "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_string(),
                ],
            },
        };

        let raw = serde_json::to_string(&manifest).unwrap();
        let parsed = parse_manifest(&raw).expect("valid manifest");
        assert_eq!(parsed, manifest);
    }

    #[test]
    fn manifest_without_source_metadata_still_parses() {
        let raw = r#"{
          "schema_version": 1,
          "generated_at": "2026-03-31T12:00:00Z",
          "snapshot": {
            "kind": "sqlite",
            "compression": "none",
            "version": "2026-02-27",
            "download_url": "/tmp/ownership.sqlite",
            "sqlite_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "size_bytes": 123,
            "release_count": 1,
            "latest_as_of_date": "2026-02-27",
            "latest_release_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "latest_row_count": 7261,
            "ticker_count": 955
          }
        }"#;

        let parsed = parse_manifest(raw).expect("old manifest shape should still parse");
        assert!(parsed.source.is_none());
    }

    #[test]
    fn resolve_manifest_source_uses_built_in_default_when_unset() {
        let resolved = resolve_manifest_source_with(None, None, None).expect("default manifest");
        assert_eq!(resolved, DEFAULT_SNAPSHOT_MANIFEST_URL);
    }

    #[test]
    fn resolve_manifest_source_prefers_explicit_then_env_then_config() {
        let explicit = resolve_manifest_source_with(
            Some("https://example.com/explicit.json"),
            Some("https://example.com/env.json"),
            Some("https://example.com/config.json"),
        )
        .expect("explicit manifest");
        assert_eq!(explicit, "https://example.com/explicit.json");

        let env = resolve_manifest_source_with(
            Some("   "),
            Some("https://example.com/env.json"),
            Some("https://example.com/config.json"),
        )
        .expect("env manifest");
        assert_eq!(env, "https://example.com/env.json");

        let config =
            resolve_manifest_source_with(None, Some(" "), Some("https://example.com/config.json"))
                .expect("config manifest");
        assert_eq!(config, "https://example.com/config.json");
    }

    #[test]
    fn ensure_schema_can_store_release_metadata_needed_for_snapshots() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        insert_release(
            &conn,
            &OwnershipRelease {
                id: 0,
                source_url: Some("https://example.com/ownership.sqlite".to_string()),
                sha256: "abc".to_string(),
                as_of_date: NaiveDate::from_ymd_opt(2026, 2, 27).unwrap(),
                row_count: 1,
                imported_at: 1,
            },
        )
        .unwrap();

        let release_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM ownership_releases", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(release_count, 1);
    }

    #[test]
    fn inspecting_an_empty_database_twice_sees_the_same_state() {
        let dir = std::env::temp_dir().join(format!(
            "idx-snapshot-empty-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("ownership.db");
        std::fs::write(&db_path, b"").unwrap();

        let first = super::inspect_local_db(&db_path).unwrap();
        let second = super::inspect_local_db(&db_path).unwrap();
        assert!(super::same_local_state(first.as_ref(), second.as_ref()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_hash_covers_committed_changes_still_in_the_wal() {
        let dir = std::env::temp_dir().join(format!(
            "idx-snapshot-wal-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("ownership.db");
        let release = |sha256: &str| OwnershipRelease {
            id: 0,
            source_url: None,
            sha256: sha256.to_string(),
            as_of_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
            row_count: 1,
            imported_at: 1,
        };
        {
            let conn = Connection::open(&db_path).unwrap();
            ensure_schema(&conn).unwrap();
            insert_release(&conn, &release("published")).unwrap();
        }
        let published = super::sha256_hex(&std::fs::read(&db_path).unwrap());

        let editor = Connection::open(&db_path).unwrap();
        ensure_schema(&editor).unwrap();
        editor
            .query_row("PRAGMA wal_autocheckpoint = 0", [], |_| Ok(()))
            .unwrap();
        insert_release(&editor, &release("local edit")).unwrap();
        assert_eq!(
            super::sha256_hex(&std::fs::read(&db_path).unwrap()),
            published,
            "a committed edit still in the WAL leaves the main file hashing as the published build"
        );

        let local = super::inspect_local_db(&db_path).unwrap().unwrap();
        assert_ne!(local.file_sha256.as_deref(), Some(published.as_str()));
        assert_eq!(local.release_count, 2);

        drop(editor);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_state_a_crashed_sync_leaves_ends_with_a_database_and_no_backup() {
        use std::fs;

        use super::{
            build_backup_path, build_temp_path, install_snapshot_file, recover_interrupted_install,
            sidecar_path,
        };

        let (old, backed_up, new) = (
            b"old database".as_slice(),
            b"backed-up database".as_slice(),
            b"new database".as_slice(),
        );
        for database_present in [false, true] {
            for backup_present in [false, true] {
                for sidecars_present in [false, true] {
                    let state = format!(
                        "database {database_present}, backup {backup_present}, sidecars {sidecars_present}"
                    );
                    let dir = std::env::temp_dir().join(format!("idx-crash-{}", fastrand::u64(..)));
                    fs::create_dir_all(&dir).unwrap();
                    let db = dir.join("ownership.db");
                    let backup = build_backup_path(&db);
                    if database_present {
                        fs::write(&db, old).unwrap();
                    }
                    if backup_present {
                        fs::write(&backup, backed_up).unwrap();
                    }
                    if sidecars_present {
                        for suffix in ["-wal", "-shm"] {
                            fs::write(sidecar_path(&db, suffix), b"stale").unwrap();
                        }
                    }

                    recover_interrupted_install(&db).unwrap();
                    assert!(!backup.exists(), "{state}: the backup is resolved");
                    let expected = match (database_present, backup_present) {
                        (true, _) => Some(old),
                        (false, true) => Some(backed_up),
                        (false, false) => None,
                    };
                    assert_eq!(
                        fs::read(&db).ok().as_deref(),
                        expected,
                        "{state}: recovery keeps the old database or restores it, never neither"
                    );

                    let temp = build_temp_path(&db);
                    fs::write(&temp, new).unwrap();
                    install_snapshot_file(&temp, &db).unwrap();
                    assert_eq!(
                        fs::read(&db).unwrap(),
                        new,
                        "{state}: the new database is installed"
                    );
                    assert!(!temp.exists(), "{state}: the download is moved, not copied");
                    for suffix in ["-wal", "-shm"] {
                        assert!(
                            !sidecar_path(&db, suffix).exists(),
                            "{state}: no {suffix} outlives its database"
                        );
                    }

                    let missing = dir.join(".never-downloaded.tmp");
                    assert!(install_snapshot_file(&missing, &db).is_err());
                    assert_eq!(
                        fs::read(&db).unwrap(),
                        new,
                        "{state}: a failed install keeps what was there"
                    );
                    fs::remove_dir_all(&dir).unwrap();
                }
            }
        }
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{LocalSnapshotState, build_sync_decision};
        use super::*;

        fn sha() -> impl Strategy<Value = String> {
            prop::sample::select(vec!["a", "b", "c", "e"]).prop_map(|digit| digit.repeat(64))
        }

        fn month_end() -> impl Strategy<Value = NaiveDate> {
            prop::sample::select(vec![(8, 31), (9, 30), (10, 30)])
                .prop_map(|(month, day)| NaiveDate::from_ymd_opt(2026, month, day).unwrap())
        }

        fn row_count() -> impl Strategy<Value = usize> {
            prop::sample::select(vec![7154usize, 7200])
        }

        fn release() -> impl Strategy<Value = OwnershipRelease> {
            (sha(), month_end(), row_count()).prop_map(|(sha256, as_of_date, row_count)| {
                OwnershipRelease {
                    id: 1,
                    source_url: None,
                    sha256,
                    as_of_date,
                    row_count,
                    imported_at: 0,
                }
            })
        }

        fn local() -> impl Strategy<Value = Option<LocalSnapshotState>> {
            proptest::option::weighted(
                0.9,
                (
                    proptest::option::weighted(0.9, sha()),
                    proptest::option::weighted(0.9, release()),
                    1..5usize,
                )
                    .prop_map(|(file_sha256, latest_release, release_count)| {
                        LocalSnapshotState {
                            file_sha256,
                            latest_release,
                            release_count,
                        }
                    }),
            )
        }

        fn published() -> impl Strategy<Value = OwnershipSnapshotArtifact> {
            (
                sha(),
                1..5usize,
                month_end(),
                sha(),
                row_count(),
                proptest::collection::vec(sha(), 0..3),
            )
                .prop_map(|(sqlite, releases, date, latest, rows, replaces)| {
                    OwnershipSnapshotArtifact {
                        sqlite_sha256: sqlite,
                        release_count: releases,
                        latest_as_of_date: date,
                        latest_release_sha256: latest,
                        latest_row_count: rows,
                        ..same_date_snapshot(replaces)
                    }
                })
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(2000))]

            #[test]
            fn a_sync_only_replaces_what_the_replacement_rules_allow(
                local in local(),
                snapshot in published(),
                force in any::<bool>(),
            ) {
                let decision = build_sync_decision(local.as_ref(), &snapshot, force);
                let replaces = matches!(
                    decision.action,
                    OwnershipSyncAction::Installed
                        | OwnershipSyncAction::Updated
                        | OwnershipSyncAction::Refreshed
                );
                prop_assert_eq!(decision.should_download, replaces, "{:?}", decision.action);
                prop_assert!(!decision.reason.is_empty());
                if force {
                    prop_assert!(decision.should_download, "--force always replaces");
                    return Ok(());
                }
                let Some(local) = local else {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::Installed);
                    return Ok(());
                };
                let Some(latest) = &local.latest_release else {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::Updated);
                    return Ok(());
                };
                if latest.as_of_date > snapshot.latest_as_of_date {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::SkippedNewer);
                    return Ok(());
                }
                if latest.as_of_date < snapshot.latest_as_of_date {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::Updated);
                    return Ok(());
                }

                let file = local.file_sha256.as_deref();
                let is_the_published_file = file == Some(snapshot.sqlite_sha256.as_str());
                let is_a_replaced_build = snapshot
                    .replaces_sqlite_sha256
                    .iter()
                    .any(|earlier| file == Some(earlier.as_str()));
                let same_latest_release = latest.sha256 == snapshot.latest_release_sha256
                    && latest.row_count == snapshot.latest_row_count;
                if is_the_published_file {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::NoChange);
                }
                if decision.should_download {
                    prop_assert!(
                        snapshot.release_count >= local.release_count,
                        "a same-date sync dropped history: local {} releases, snapshot {}",
                        local.release_count,
                        snapshot.release_count
                    );
                    prop_assert!(
                        is_a_replaced_build || same_latest_release,
                        "a database the publisher never built was overwritten without --force"
                    );
                }
                if !is_the_published_file && !is_a_replaced_build && !same_latest_release {
                    prop_assert_eq!(decision.action, OwnershipSyncAction::SkippedDiverged);
                }
            }
        }
    }
}
