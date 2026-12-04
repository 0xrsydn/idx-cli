//! The user's own Stockbit session: two bearer JWTs, where they are kept, and
//! how they are refreshed. Opt-in; nothing here runs without a session.
//!
//! - The **access** token (about a day) authorises every
//!   `exodus.stockbit.com` request.
//! - The **refresh** token (about a week) is spent on `POST /login/refresh`,
//!   which answers a new access token *and a new refresh token*, retiring the
//!   one presented. So exactly one party may refresh a session: two idx
//!   processes refresh under a file lock and re-read what the other wrote, and
//!   a browser sharing the session gets logged out once idx refreshes.
//!
//! The session lives in `<config dir>/stockbit-session.json` (mode 0600).
//! `IDX_STOCKBIT_REFRESH_TOKEN` / `IDX_STOCKBIT_ACCESS_TOKEN` seed fields the
//! file lacks, for servers. Tokens never reach logs, errors or cache keys.
//! The token shapes follow fzn0x/idx (MIT).

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::IdxError;

pub const ENV_REFRESH: &str = "IDX_STOCKBIT_REFRESH_TOKEN";
pub const ENV_ACCESS: &str = "IDX_STOCKBIT_ACCESS_TOKEN";
const SESSION_FILE: &str = "stockbit-session.json";
const LOCK_FILE: &str = "stockbit-session.lock";
/// Refresh this long before the access token expires, so no request races
/// the expiry.
const REFRESH_BUFFER_SECS: i64 = 60 * 60;

pub const LOGIN_STEP: &str = "run `idx stockbit login`";

pub(crate) fn no_session() -> IdxError {
    IdxError::AuthError(format!(
        "no Stockbit session; {LOGIN_STEP} (or set {ENV_REFRESH})"
    ))
}

pub(crate) fn session_rejected() -> IdxError {
    IdxError::AuthError(format!("Stockbit rejected the session; {LOGIN_STEP} again"))
}

pub(crate) fn refresh_rejected() -> IdxError {
    IdxError::AuthError(format!(
        "Stockbit rejected the refresh token (expired or revoked); {LOGIN_STEP} again"
    ))
}

fn no_refresh_token() -> IdxError {
    IdxError::AuthError(format!(
        "the Stockbit session has no refresh token; {LOGIN_STEP}"
    ))
}

/// The persisted token pair. Expiries are read from the tokens themselves.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Session {
    #[serde(default)]
    pub access: String,
    #[serde(default)]
    pub refresh: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("access", &(!self.access.is_empty()).then_some("<redacted>"))
            .field(
                "refresh",
                &(!self.refresh.is_empty()).then_some("<redacted>"),
            )
            .finish()
    }
}

impl Session {
    pub fn is_empty(&self) -> bool {
        self.access.is_empty() && self.refresh.is_empty()
    }
}

/// A token's presence and expiry, never its value.
#[derive(Debug, Clone, Serialize)]
pub struct TokenInfo {
    pub present: bool,
    /// When the token expires; `null` when absent or not a JWT.
    pub expires_at: Option<DateTime<Utc>>,
    /// Seconds until expiry, negative once expired.
    pub expires_in_secs: Option<i64>,
}

impl TokenInfo {
    fn of(token: &str, now: i64) -> Self {
        let present = !token.is_empty();
        let exp = present.then(|| token_expiry(token)).flatten();
        Self {
            present,
            expires_at: exp.and_then(|e| DateTime::from_timestamp(e, 0)),
            expires_in_secs: exp.map(|e| e - now),
        }
    }

    fn usable(&self) -> bool {
        self.present && self.expires_in_secs.is_none_or(|secs| secs > 0)
    }
}

/// What `idx stockbit status` and the MCP `stockbit_status` tool report.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatus {
    /// idx can still use the session: a refresh or access token that has not expired.
    pub logged_in: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    pub access: TokenInfo,
    pub refresh: TokenInfo,
    pub session_file: String,
}

/// Where the session and idx's browser profile live: beside `config.toml`,
/// or in the other default location when that is where they are.
///
/// On macOS the config directory depends on the environment: a shell that
/// sets `XDG_CONFIG_HOME=~/.config` and an app started from the Dock, which
/// does not, resolve to different places, and the CLI and an MCP client must
/// still find one session. A custom `XDG_CONFIG_HOME` has no other location,
/// so a run isolated with one never reaches the user's session.
pub fn session_dir() -> Result<PathBuf, IdxError> {
    let config = crate::config::config_path()?;
    let primary = config
        .parent()
        .ok_or_else(|| IdxError::ConfigError("config path has no directory".to_string()))?
        .to_path_buf();
    let other = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").and_then(|home| other_default(&primary, Path::new(&home)))
    } else {
        None
    };
    Ok(choose_dir(primary, other))
}

/// The second default config location, when `primary` is one of the two.
fn other_default(primary: &Path, home: &Path) -> Option<PathBuf> {
    let dot_config = home.join(".config/idx");
    let library = home.join("Library/Application Support/idx");
    if primary == dot_config {
        Some(library)
    } else if primary == library {
        Some(dot_config)
    } else {
        None
    }
}

/// The directory holding a session, else a browser profile, else `primary`.
fn choose_dir(primary: PathBuf, other: Option<PathBuf>) -> PathBuf {
    let Some(other) = other else {
        return primary;
    };
    for entry in [SESSION_FILE, super::browser::PROFILE_DIR] {
        if primary.join(entry).exists() {
            return primary;
        }
        if other.join(entry).exists() {
            return other;
        }
    }
    primary
}

/// Reads, writes and refreshes the session.
#[derive(Debug, Clone)]
pub struct SessionStore {
    dir: PathBuf,
    seed: Session,
}

impl SessionStore {
    /// The session in `session_dir`, seeded from the environment.
    pub fn open() -> Result<Self, IdxError> {
        let env = |name| {
            std::env::var(name)
                .map(|v| normalize_token(&v))
                .unwrap_or_default()
        };
        Ok(Self::at(
            session_dir()?,
            Session {
                access: env(ENV_ACCESS),
                refresh: env(ENV_REFRESH),
            },
        ))
    }

    pub fn at(dir: PathBuf, seed: Session) -> Self {
        Self { dir, seed }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(SESSION_FILE)
    }

    /// The file's tokens, each missing one taken from the seed.
    pub fn load(&self) -> Session {
        let raw = std::fs::read_to_string(self.path()).ok();
        if raw.is_some() {
            self.keep_private();
        }
        let mut session = raw
            .and_then(|raw| self.parse_file(&raw))
            .unwrap_or_default();
        session.access = normalize_token(&session.access);
        session.refresh = normalize_token(&session.refresh);
        if session.access.is_empty() {
            session.access.clone_from(&self.seed.access);
        }
        if session.refresh.is_empty() {
            session.refresh.clone_from(&self.seed.refresh);
        }
        session
    }

    /// The file's session; a file that holds something else is ignored with
    /// one warning, since "not logged in" alone would not say why.
    fn parse_file(&self, raw: &str) -> Option<Session> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        if raw.trim().is_empty() {
            return None;
        }
        let session = serde_json::from_str::<Session>(raw).ok();
        if session.is_none() && !WARNED.swap(true, Ordering::Relaxed) {
            crate::runtime::warn(format!(
                "the Stockbit session file {} is damaged and was ignored; run `idx stockbit \
                 login` to replace it",
                self.path().display()
            ));
        }
        session
    }

    /// Takes the session file back to owner-only when something widened it
    /// (idx writes it 0600), saying so once.
    fn keep_private(&self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            static WARNED: AtomicBool = AtomicBool::new(false);
            let path = self.path();
            let Ok(meta) = std::fs::metadata(&path) else {
                return;
            };
            if meta.permissions().mode() & 0o077 == 0 {
                return;
            }
            let fixed =
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_ok();
            if !WARNED.swap(true, Ordering::Relaxed) {
                crate::runtime::warn(if fixed {
                    format!(
                        "the Stockbit session file {} was readable by other users; idx made it \
                         owner-only again",
                        path.display()
                    )
                } else {
                    format!(
                        "the Stockbit session file {} is readable by other users; run `chmod \
                         600` on it",
                        path.display()
                    )
                });
            }
        }
    }

    pub fn has_session(&self) -> bool {
        !self.load().is_empty()
    }

    /// Writes the session atomically, readable by the owner only.
    pub fn save(&self, session: &Session) -> Result<(), IdxError> {
        let io = |e: std::io::Error| IdxError::Io(format!("stockbit session: {e}"));
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let tmp = self.dir.join(format!("{SESSION_FILE}.tmp"));
        let body = serde_json::to_vec_pretty(session)
            .map_err(|e| IdxError::Io(format!("stockbit session: {e}")))?;
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp).map_err(io)?;
        std::io::Write::write_all(&mut file, &body).map_err(io)?;
        file.sync_all().map_err(io)?;
        drop(file);
        std::fs::rename(&tmp, self.path()).map_err(io)
    }

    /// Deletes the stored session; false when there was none. Seeds from the
    /// environment are not affected.
    pub fn clear(&self) -> Result<bool, IdxError> {
        match std::fs::remove_file(self.path()) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(IdxError::Io(format!("stockbit session: {e}"))),
        }
    }

    pub fn status(&self, now: i64) -> SessionStatus {
        let session = self.load();
        let access = TokenInfo::of(&session.access, now);
        let refresh = TokenInfo::of(&session.refresh, now);
        let logged_in = access.usable() || refresh.usable();
        SessionStatus {
            logged_in,
            expired: !session.is_empty() && !logged_in,
            access,
            refresh,
            session_file: self.path().display().to_string(),
        }
    }

    /// An access token good for at least `REFRESH_BUFFER_SECS`, refreshing
    /// with `refresher` (refresh token in, response body out) when it is not.
    pub fn access(
        &self,
        refresher: &dyn Fn(&str) -> Result<String, IdxError>,
        now: i64,
    ) -> Result<String, IdxError> {
        let current = self.load();
        if current.is_empty() {
            return Err(no_session());
        }
        if fresh(&current.access, now) {
            return Ok(current.access);
        }
        self.locked(|| {
            // Another process may have refreshed while this one waited.
            let session = self.load();
            if fresh(&session.access, now) {
                return Ok(session.access);
            }
            match self.rotate(&session, refresher) {
                Ok(access) => Ok(access),
                // A failed refresh must not block a token that still works.
                Err(_) if token_expiry(&session.access).is_some_and(|exp| now < exp) => {
                    Ok(session.access)
                }
                Err(e) => Err(e),
            }
        })
    }

    /// A new access token after the server rejected `rejected`, unless
    /// another process already replaced it.
    pub fn after_rejection(
        &self,
        rejected: &str,
        refresher: &dyn Fn(&str) -> Result<String, IdxError>,
    ) -> Result<String, IdxError> {
        self.locked(|| {
            let session = self.load();
            if !session.access.is_empty() && session.access != rejected {
                return Ok(session.access);
            }
            self.rotate(&session, refresher)
        })
    }

    /// Spends the refresh token and stores the new pair.
    fn rotate(
        &self,
        session: &Session,
        refresher: &dyn Fn(&str) -> Result<String, IdxError>,
    ) -> Result<String, IdxError> {
        if session.refresh.is_empty() {
            return Err(no_refresh_token());
        }
        let body = refresher(&session.refresh)?;
        let next = parse_refresh(&body, session)?;
        self.save(&next)?;
        Ok(next.access)
    }

    /// Runs `f` holding the session lock, so only one process spends the
    /// rotating refresh token at a time.
    fn locked<T>(&self, f: impl FnOnce() -> Result<T, IdxError>) -> Result<T, IdxError> {
        let io = |e: std::io::Error| IdxError::Io(format!("stockbit session lock: {e}"));
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let lock = lock_file(&self.dir.join(LOCK_FILE)).map_err(io)?;
        lock.lock().map_err(io)?;
        let result = f();
        drop(lock);
        result
    }
}

fn lock_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn fresh(access: &str, now: i64) -> bool {
    token_expiry(access).is_some_and(|exp| now < exp - REFRESH_BUFFER_SECS)
}

/// Strips whitespace and a leading `Bearer `.
pub fn normalize_token(raw: &str) -> String {
    let t = raw.trim();
    t.strip_prefix("Bearer ")
        .or_else(|| t.strip_prefix("bearer "))
        .unwrap_or(t)
        .trim()
        .to_string()
}

/// A JWT's `exp` (Unix seconds), read without verifying the signature: idx
/// only carries these tokens.
pub fn token_expiry(token: &str) -> Option<i64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()?
        .get("exp")?
        .as_i64()
}

/// Three dot-separated base64url parts with a JSON header (`eyJ`).
fn looks_like_jwt(value: &str) -> bool {
    let mut parts = value.split('.');
    matches!(parts.next(), Some(h) if h.starts_with("eyJ"))
        && parts.next().is_some_and(|p| !p.is_empty())
        && parts.next().is_some_and(|p| !p.is_empty())
        && parts.next().is_none()
}

/// The JWT under key `slot` anywhere in `value`: a bare string or an object
/// with `token`. Stockbit's envelopes have moved between versions.
fn find_token(value: &Value, slot: &str) -> Option<String> {
    match value {
        Value::Object(map) => {
            let direct = map.get(slot).and_then(|hit| {
                hit.as_str()
                    .or_else(|| hit.get("token").and_then(Value::as_str))
                    .filter(|t| looks_like_jwt(t))
                    .map(str::to_string)
            });
            direct.or_else(|| map.values().find_map(|child| find_token(child, slot)))
        }
        Value::Array(items) => items.iter().find_map(|child| find_token(child, slot)),
        _ => None,
    }
}

/// The new pair from a `/login/refresh` response; a response that rotates
/// only the access token keeps the presented refresh token.
pub fn parse_refresh(body: &str, previous: &Session) -> Result<Session, IdxError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|e| IdxError::ParseError(format!("stockbit refresh response: {e}")))?;
    let access = find_token(&value, "access").ok_or_else(|| {
        IdxError::ParseError("stockbit refresh response carried no access token".to_string())
    })?;
    Ok(Session {
        access,
        refresh: find_token(&value, "refresh").unwrap_or_else(|| previous.refresh.clone()),
    })
}

/// A session from what a user pastes: the `credentialStorage` cookie of
/// stockbit.com (percent-encoded JSON), that JSON decoded, or a bare refresh
/// token.
pub fn session_from_paste(raw: &str) -> Option<Session> {
    let raw = raw.trim();
    let decoded = percent_decode(raw);
    for candidate in [decoded.as_str(), raw] {
        if let Ok(value) = serde_json::from_str::<Value>(candidate) {
            let session = Session {
                access: find_token(&value, "access").unwrap_or_default(),
                refresh: find_token(&value, "refresh").unwrap_or_default(),
            };
            if !session.is_empty() {
                return Some(session);
            }
        }
    }
    let token = normalize_token(raw);
    looks_like_jwt(&token).then(|| Session {
        access: String::new(),
        refresh: token,
    })
}

/// `%XX` escapes decoded; anything else kept as is.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// The two default locations pair up; anything else stands alone, so
    /// a run with its own `XDG_CONFIG_HOME` cannot reach the user's session.
    #[test]
    fn only_the_two_default_locations_pair_up() {
        let home = Path::new("/Users/me");
        let dot_config = home.join(".config/idx");
        let library = home.join("Library/Application Support/idx");
        assert_eq!(other_default(&dot_config, home), Some(library.clone()));
        assert_eq!(other_default(&library, home), Some(dot_config));
        assert_eq!(other_default(Path::new("/tmp/run/idx"), home), None);
    }

    /// A session anywhere beats a profile, a profile beats nothing, and with
    /// neither the primary location is used.
    #[test]
    fn the_session_is_found_in_either_location() {
        let root = std::env::temp_dir().join(format!(
            "idx-session-dir-{}-{}",
            std::process::id(),
            fastrand::u32(..)
        ));
        let (primary, other) = (root.join("primary"), root.join("other"));
        std::fs::create_dir_all(&primary).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let choose = || choose_dir(primary.clone(), Some(other.clone()));

        assert_eq!(choose(), primary);
        assert_eq!(choose_dir(primary.clone(), None), primary);

        std::fs::create_dir(other.join(super::super::browser::PROFILE_DIR)).unwrap();
        assert_eq!(choose(), other, "a profile says where the user signs in");

        std::fs::write(primary.join(SESSION_FILE), "{}").unwrap();
        assert_eq!(choose(), primary, "a session beats a profile");

        std::fs::remove_file(primary.join(SESSION_FILE)).unwrap();
        std::fs::write(other.join(SESSION_FILE), "{}").unwrap();
        assert_eq!(choose(), other);

        std::fs::write(primary.join(SESSION_FILE), "{}").unwrap();
        assert_eq!(choose(), primary, "with two, the primary one wins");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    /// An unsigned JWT expiring at `exp`.
    fn jwt(exp: i64, tag: &str) -> String {
        let enc = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        format!(
            "{}.{}.{}",
            enc(r#"{"alg":"none"}"#),
            enc(&format!(r#"{{"exp":{exp},"tag":"{tag}"}}"#)),
            enc("sig")
        )
    }

    fn refresh_body(access: &str, refresh: &str) -> String {
        format!(
            r#"{{"data":{{"access":{{"token":"{access}"}},"refresh":{{"token":"{refresh}"}}}}}}"#
        )
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("idx-stockbit-auth-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn reads_the_pair_from_a_refresh_response_and_the_cookie() {
        let pair = parse_refresh(
            &fixture("stockbit_exodus_login_refresh_constructed.json"),
            &Session::default(),
        )
        .unwrap();
        assert_eq!(token_expiry(&pair.access), Some(1_792_385_008));
        assert!(looks_like_jwt(&pair.refresh));

        let pasted = session_from_paste(&fixture(
            "stockbit_exodus_credential_storage_cookie_constructed.txt",
        ))
        .unwrap();
        assert!(looks_like_jwt(&pasted.access) && looks_like_jwt(&pasted.refresh));

        let bare = jwt(NOW, "r");
        assert_eq!(
            session_from_paste(&format!("  Bearer {bare}\n")),
            Some(Session {
                access: String::new(),
                refresh: bare
            })
        );
        assert_eq!(session_from_paste("not a token"), None);
    }

    #[test]
    fn a_refresh_without_a_new_refresh_token_keeps_the_old_one() {
        let previous = Session {
            access: String::new(),
            refresh: jwt(NOW, "old"),
        };
        let access = jwt(NOW + 86_400, "a");
        let next =
            parse_refresh(&format!(r#"{{"data":{{"access":"{access}"}}}}"#), &previous).unwrap();
        assert_eq!(
            next,
            Session {
                access,
                refresh: previous.refresh
            }
        );
    }

    #[test]
    fn a_fresh_access_token_is_used_without_refreshing() {
        let dir = TempDir::new("fresh");
        let store = SessionStore::at(dir.0.clone(), Session::default());
        let access = jwt(NOW + 2 * REFRESH_BUFFER_SECS, "a");
        store
            .save(&Session {
                access: access.clone(),
                refresh: jwt(NOW + 7 * 86_400, "r"),
            })
            .unwrap();
        let refresher = |_: &str| -> Result<String, IdxError> { panic!("must not refresh") };
        assert_eq!(store.access(&refresher, NOW).unwrap(), access);
    }

    #[test]
    fn a_stale_access_token_rotates_both_tokens_and_persists_them() {
        let dir = TempDir::new("rotate");
        let store = SessionStore::at(dir.0.clone(), Session::default());
        let old_refresh = jwt(NOW + 7 * 86_400, "r1");
        store
            .save(&Session {
                access: jwt(NOW + 60, "a1"),
                refresh: old_refresh.clone(),
            })
            .unwrap();
        let (new_access, new_refresh) = (jwt(NOW + 86_400, "a2"), jwt(NOW + 8 * 86_400, "r2"));
        let calls = Cell::new(0);
        let refresher = |presented: &str| {
            calls.set(calls.get() + 1);
            assert_eq!(presented, old_refresh);
            Ok(refresh_body(&new_access, &new_refresh))
        };
        assert_eq!(store.access(&refresher, NOW).unwrap(), new_access);
        assert_eq!(calls.get(), 1);
        assert_eq!(
            store.load(),
            Session {
                access: new_access,
                refresh: new_refresh
            },
            "the rotated pair is what the next process reads"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(store.path())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_rejected_token_already_replaced_by_another_process_is_not_refreshed_again() {
        let dir = TempDir::new("rejected");
        let store = SessionStore::at(dir.0.clone(), Session::default());
        let replaced = jwt(NOW + 86_400, "theirs");
        store
            .save(&Session {
                access: replaced.clone(),
                refresh: jwt(NOW + 86_400, "r"),
            })
            .unwrap();
        let refresher = |_: &str| -> Result<String, IdxError> { panic!("must not refresh") };
        assert_eq!(
            store
                .after_rejection(&jwt(NOW, "mine"), &refresher)
                .unwrap(),
            replaced
        );
    }

    #[test]
    fn no_session_is_an_auth_error_and_the_file_beats_the_seed() {
        let dir = TempDir::new("seed");
        let empty = SessionStore::at(dir.0.clone(), Session::default());
        let refresher = |_: &str| -> Result<String, IdxError> { unreachable!() };
        assert!(matches!(
            empty.access(&refresher, NOW),
            Err(IdxError::AuthError(_))
        ));

        let seeded = SessionStore::at(
            dir.0.clone(),
            Session {
                access: String::new(),
                refresh: jwt(NOW, "env"),
            },
        );
        assert!(seeded.has_session());
        let stored = jwt(NOW, "file");
        seeded
            .save(&Session {
                access: String::new(),
                refresh: stored.clone(),
            })
            .unwrap();
        assert_eq!(seeded.load().refresh, stored);
    }

    /// A file something widened goes back to owner-only when it is read, and
    /// a damaged one reads as no session rather than failing.
    #[cfg(unix)]
    #[test]
    fn a_widened_file_is_made_private_and_a_damaged_one_is_no_session() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("widened");
        let store = SessionStore::at(dir.0.clone(), Session::default());
        let session = Session {
            access: jwt(NOW + 100, "a"),
            refresh: jwt(NOW + 100, "r"),
        };
        store.save(&session).unwrap();
        std::fs::set_permissions(store.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(store.load(), session);
        let mode = std::fs::metadata(store.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        std::fs::write(store.path(), "{not json").unwrap();
        assert!(store.load().is_empty());
        std::fs::write(store.path(), "").unwrap();
        assert!(store.load().is_empty());
    }

    #[test]
    fn status_and_debug_never_show_a_token() {
        let dir = TempDir::new("status");
        let token = jwt(NOW + 100, "secret");
        let store = SessionStore::at(
            dir.0.clone(),
            Session {
                access: token.clone(),
                refresh: String::new(),
            },
        );
        let status = store.status(NOW);
        assert!(status.logged_in);
        assert_eq!(status.access.expires_in_secs, Some(100));
        assert!(!status.refresh.present);
        let shown = format!(
            "{} {:?}",
            serde_json::to_string(&status).unwrap(),
            store.load()
        );
        assert!(!shown.contains(&token), "{shown}");
    }

    #[test]
    fn test_status_logged_in_only_while_a_token_is_unexpired() {
        let dir = TempDir::new("status-expiry");
        let live = jwt(NOW + 100, "live");
        let dead = jwt(NOW - 100, "dead");
        let cases = [
            ("", "", false, false),
            (dead.as_str(), live.as_str(), true, false),
            (live.as_str(), dead.as_str(), true, false),
            ("", "not-a-jwt", true, false),
            (dead.as_str(), "", false, true),
            ("", dead.as_str(), false, true),
            (dead.as_str(), dead.as_str(), false, true),
        ];
        for (access, refresh, logged_in, expired) in cases {
            let store = SessionStore::at(
                dir.0.clone(),
                Session {
                    access: access.to_string(),
                    refresh: refresh.to_string(),
                },
            );
            let status = store.status(NOW);
            let shown = serde_json::to_value(&status).unwrap();
            assert_eq!(
                (status.logged_in, status.expired),
                (logged_in, expired),
                "an expired access token with a live refresh token is still a session; \
                 two dead tokens are not: {shown}"
            );
            assert_eq!(shown.get("expired").is_some(), expired, "{shown}");
        }
    }

    #[test]
    fn test_session_errors_name_the_login_step_frontends_rewrite() {
        for err in [
            no_session(),
            session_rejected(),
            refresh_rejected(),
            no_refresh_token(),
        ] {
            assert_eq!(err.code(), crate::error::ErrorCode::AuthError);
            assert!(err.to_string().contains(LOGIN_STEP), "{err}");
        }
    }

    mod properties {
        use std::cell::RefCell;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use proptest::prelude::*;

        use super::*;

        const DAY: i64 = 86_400;

        fn percent_encode(raw: &str) -> String {
            raw.bytes()
                .map(|byte| match byte {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                        (byte as char).to_string()
                    }
                    other => format!("%{other:02X}"),
                })
                .collect()
        }

        fn envelope(access: &str, refresh: &str, wrapped: bool, nesting: &[String]) -> String {
            let slot = |token: &str| match wrapped {
                true => serde_json::json!({ "token": token, "expired_at": "2026-10-19" }),
                false => serde_json::json!(token),
            };
            let pair = serde_json::json!({ "access": slot(access), "refresh": slot(refresh) });
            nesting
                .iter()
                .fold(
                    pair,
                    |inner, key| serde_json::json!({ key.as_str(): inner, "version": 3 }),
                )
                .to_string()
        }

        #[derive(Debug, Clone)]
        enum Step {
            Use { process: usize, later_secs: i64 },
            Rejected { process: usize },
            Outage(bool),
        }

        fn step() -> impl Strategy<Value = Step> {
            prop_oneof![
                4 => (0..3usize, 0..2 * DAY)
                    .prop_map(|(process, later_secs)| Step::Use { process, later_secs }),
                1 => (0..3usize).prop_map(|process| Step::Rejected { process }),
                1 => any::<bool>().prop_map(Step::Outage),
            ]
        }

        struct Stockbit {
            generation: u32,
            issued_at: i64,
            now: i64,
            down: bool,
            spent_tokens_seen: u32,
        }

        impl Stockbit {
            fn access(&self) -> String {
                jwt(self.issued_at + DAY, &format!("a{}", self.generation))
            }

            fn refresh(&self) -> String {
                jwt(self.issued_at + 7 * DAY, &format!("r{}", self.generation))
            }

            fn rotate(&mut self, presented: &str) -> Result<String, IdxError> {
                if self.down {
                    return Err(IdxError::Http("stockbit is unreachable".to_string()));
                }
                if presented != self.refresh() {
                    self.spent_tokens_seen += 1;
                    return Err(IdxError::AuthError(
                        "refresh token already spent".to_string(),
                    ));
                }
                self.generation += 1;
                self.issued_at = self.now;
                Ok(refresh_body(&self.access(), &self.refresh()))
            }
        }

        proptest! {
            #[test]
            fn any_paste_is_a_session_of_tokens_or_nothing(raw in "\\PC{0,300}") {
                if let Some(session) = session_from_paste(&raw) {
                    prop_assert!(!session.is_empty());
                    for token in [&session.access, &session.refresh] {
                        prop_assert!(token.is_empty() || looks_like_jwt(token), "{token}");
                    }
                }
            }

            #[test]
            fn the_cookie_gives_back_its_pair_however_stockbit_wraps_it(
                access_exp in 0..4_000_000_000i64,
                refresh_exp in 0..4_000_000_000i64,
                wrapped in any::<bool>(),
                nesting in proptest::collection::vec("[a-z]{1,8}", 0..3),
                encoded in any::<bool>(),
                padding in "[ \\t\\n]{0,3}",
            ) {
                let (access, refresh) = (jwt(access_exp, "a"), jwt(refresh_exp, "r"));
                prop_assert_eq!(token_expiry(&access), Some(access_exp));
                let json = envelope(&access, &refresh, wrapped, &nesting);
                let cookie = if encoded { percent_encode(&json) } else { json };
                let pasted = session_from_paste(&format!("{padding}{cookie}{padding}"));
                prop_assert_eq!(pasted, Some(Session { access, refresh }));
            }

            #[test]
            fn a_bare_refresh_token_is_a_session_with_or_without_bearer(
                exp in 0..4_000_000_000i64,
                prefix in "(Bearer |bearer )?",
                padding in "[ \\n]{0,3}",
            ) {
                let refresh = jwt(exp, "r");
                let pasted = session_from_paste(&format!("{padding}{prefix}{refresh}{padding}"));
                prop_assert_eq!(pasted, Some(Session { access: String::new(), refresh }));
            }
        }

        #[test]
        fn threads_sharing_a_session_never_spend_a_refresh_token_twice() {
            use std::sync::Mutex;
            use std::sync::atomic::AtomicI64;

            for round in 0..20 {
                let dir = TempDir::new(&format!("threads-{round}"));
                let stockbit = Mutex::new(Stockbit {
                    generation: 0,
                    issued_at: NOW,
                    now: NOW,
                    down: false,
                    spent_tokens_seen: 0,
                });
                let signed_in = {
                    let stockbit = stockbit.lock().unwrap();
                    Session {
                        access: stockbit.access(),
                        refresh: stockbit.refresh(),
                    }
                };
                SessionStore::at(dir.0.clone(), Session::default())
                    .save(&signed_in)
                    .unwrap();
                let clock = AtomicI64::new(NOW);
                let refresher = |presented: &str| {
                    let mut stockbit = stockbit.lock().unwrap();
                    stockbit.now = stockbit.now.max(clock.load(Ordering::SeqCst));
                    stockbit.rotate(presented)
                };

                std::thread::scope(|scope| {
                    for _ in 0..3 {
                        let (dir, clock, refresher) = (&dir, &clock, &refresher);
                        scope.spawn(move || {
                            let process = SessionStore::at(dir.0.clone(), Session::default());
                            for _ in 0..15 {
                                let now = clock.fetch_add(DAY / 2, Ordering::SeqCst) + DAY / 2;
                                let access = process
                                    .access(refresher, now)
                                    .expect("a reachable Stockbit and a live session give a token");
                                assert!(
                                    token_expiry(&access).is_some_and(|exp| now < exp),
                                    "an expired access token was handed out"
                                );
                            }
                        });
                    }
                });

                let stockbit = stockbit.lock().unwrap();
                assert_eq!(
                    stockbit.spent_tokens_seen, 0,
                    "round {round}: a spent refresh token was presented"
                );
                assert!(
                    stockbit.generation > 0,
                    "round {round}: the access tokens expired, so some thread refreshed"
                );
                assert_eq!(
                    SessionStore::at(dir.0.clone(), Session::default())
                        .load()
                        .refresh,
                    stockbit.refresh(),
                    "round {round}: the file holds the one refresh token Stockbit still accepts"
                );
            }
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(96))]

            #[test]
            fn processes_sharing_a_session_never_spend_a_refresh_token_twice(
                steps in proptest::collection::vec(step(), 1..40),
            ) {
                static CASE: AtomicUsize = AtomicUsize::new(0);
                let dir = TempDir::new(&format!("model-{}", CASE.fetch_add(1, Ordering::Relaxed)));
                let processes: Vec<SessionStore> = (0..3)
                    .map(|_| SessionStore::at(dir.0.clone(), Session::default()))
                    .collect();
                let stockbit = RefCell::new(Stockbit {
                    generation: 0,
                    issued_at: NOW,
                    now: NOW,
                    down: false,
                    spent_tokens_seen: 0,
                });
                let signed_in = Session {
                    access: stockbit.borrow().access(),
                    refresh: stockbit.borrow().refresh(),
                };
                processes[0].save(&signed_in).unwrap();
                let refresher = |presented: &str| stockbit.borrow_mut().rotate(presented);
                let mut last_seen: Vec<String> = vec![signed_in.access.clone(); 3];

                for step in steps {
                    match step {
                        Step::Outage(down) => stockbit.borrow_mut().down = down,
                        Step::Use { process, later_secs } => {
                            let now = {
                                let mut stockbit = stockbit.borrow_mut();
                                let session_ends = stockbit.issued_at + 7 * DAY - 1;
                                stockbit.now = (stockbit.now + later_secs).min(session_ends);
                                stockbit.now
                            };
                            match processes[process].access(&refresher, now) {
                                Ok(access) => {
                                    prop_assert!(
                                        token_expiry(&access).is_some_and(|exp| now < exp),
                                        "an expired access token was handed out"
                                    );
                                    last_seen[process] = access;
                                }
                                Err(err) => prop_assert!(
                                    stockbit.borrow().down,
                                    "a reachable Stockbit and a live session failed: {err}"
                                ),
                            }
                        }
                        Step::Rejected { process } => {
                            let rejected = last_seen[process].clone();
                            match processes[process].after_rejection(&rejected, &refresher) {
                                Ok(access) => {
                                    prop_assert_ne!(&access, &rejected);
                                    last_seen[process] = access;
                                }
                                Err(err) => prop_assert!(stockbit.borrow().down, "{err}"),
                            }
                        }
                    }
                    let stockbit = stockbit.borrow();
                    prop_assert_eq!(stockbit.spent_tokens_seen, 0);
                    prop_assert_eq!(
                        processes[0].load().refresh,
                        stockbit.refresh(),
                        "the file always holds the one refresh token Stockbit still accepts"
                    );
                }
            }
        }
    }
}
