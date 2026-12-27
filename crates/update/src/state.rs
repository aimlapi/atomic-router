//! Persistent update state (`<managed_dir>/updates/state.json`, 0600) and the wire
//! shapes of `spec/data-shapes.md` §6 (`UpdateInfo`, `UpdateLatest`, `UpdateDownload`,
//! `UpdateError`) plus the cross-process `.lock` (D247, r1 §8.2).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use atomic_router_config::schema::UpdateConfig;
use serde::{Deserialize, Serialize};

use crate::UPDATE_SCHEMA;

/// State file name inside the updates directory.
pub const STATE_FILE_NAME: &str = "state.json";
/// Lock file name inside the updates directory.
pub const LOCK_FILE_NAME: &str = ".lock";
/// A `.lock` older than this is considered stale.
pub const LOCK_STALE_MS: u64 = 10 * 60 * 1000;
/// Subdirectory holding the last-known-good binary.
pub const PREVIOUS_DIR_NAME: &str = "previous";
/// File name of the staged / previous binary.
pub const BINARY_NAME: &str = "atomic-router";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The state machine status (`spec/data-shapes.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Available,
    Downloading,
    Staged,
    Applying,
    Error,
}

impl UpdateStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking => "checking",
            Self::Available => "available",
            Self::Downloading => "downloading",
            Self::Staged => "staged",
            Self::Applying => "applying",
            Self::Error => "error",
        }
    }
}

/// `UpdateError.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateErrorKind {
    Network,
    RateLimited,
    NotFoundOrPrivate,
    UnsupportedPlatform,
    Checksum,
    Signature,
    VersionMismatch,
    DiskFull,
    Permission,
    ManagedExternally,
    /// Plugin update: a registry index failed validation.
    InvalidIndex,
    /// Plugin update: a registry or release was not found.
    NotFound,
    Other,
}

impl UpdateErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::RateLimited => "rate_limited",
            Self::NotFoundOrPrivate => "not_found_or_private",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::Checksum => "checksum",
            Self::Signature => "signature",
            Self::VersionMismatch => "version_mismatch",
            Self::DiskFull => "disk_full",
            Self::Permission => "permission",
            Self::ManagedExternally => "managed_externally",
            Self::InvalidIndex => "invalid_index",
            Self::NotFound => "not_found",
            Self::Other => "other",
        }
    }
}

/// The latest known release (`UpdateLatest` on the wire, `StagedRelease` on disk).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateLatest {
    /// Version without the leading `v` (`0.4.0`).
    pub version: String,
    /// Release tag (`v0.4.0`).
    pub tag: String,
    /// Changelog / release page link.
    pub release_url: String,
    /// Matched release asset name (`atomic-router-<target>.tar.gz`).
    pub asset: String,
    /// Asset size in bytes when known (API metadata or after download).
    pub size: Option<u64>,
    /// Asset SHA-256 hex when known (API digest or `SHA256SUMS`).
    pub sha256: Option<String>,
    /// Whether `SHA256SUMS.minisig` already verified for this release.
    pub signature_verified: bool,
}

/// Alias used by the state layout description.
pub type StagedRelease = UpdateLatest;

/// The verified staged binary on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedBinary {
    pub version: String,
    pub tag: String,
    /// Absolute path of the staged `atomic-router` binary.
    pub path: String,
    /// Asset SHA-256 hex verified against `SHA256SUMS`.
    pub sha256: String,
    /// Asset size in bytes.
    pub size: u64,
    pub signature_verified: bool,
    /// RFC 3339 UTC timestamp when the staged binary verified.
    pub verified_at: String,
}

/// In-flight download progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDownload {
    pub bytes: u64,
    pub total: Option<u64>,
    pub started_at: String,
}

/// A recorded check/download/apply failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateError {
    pub at: String,
    pub kind: UpdateErrorKind,
    pub message: String,
    pub retry_at: Option<String>,
}

impl UpdateError {
    pub fn new(kind: UpdateErrorKind, message: impl Into<String>) -> Self {
        Self {
            at: now_rfc3339(),
            kind,
            message: message.into(),
            retry_at: None,
        }
    }

    pub fn with_retry_at(mut self, retry_at: Option<String>) -> Self {
        self.retry_at = retry_at;
        self
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)
    }
}

impl std::error::Error for UpdateError {}

/// Failure backoff (`backoff: {failures, next_check_at}`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Backoff {
    pub failures: u32,
    pub next_check_at: Option<String>,
}

/// A pending binary replacement (written before the rename; drives the boot guard).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub from_version: String,
    pub to_version: String,
    pub boots: u32,
    pub backup_path: String,
    pub started_at: String,
}

/// Last plugin-refresh warning; never changes the binary status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginError {
    pub at: String,
    pub message: String,
}

/// Optional last bound addresses (reserved; sticky fallback ports are not in v0.4.0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastBound {
    pub data: String,
    pub mcp: String,
    pub admin: String,
}

/// Persistent `<managed_dir>/updates/state.json` (schema v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    pub schema: u32,
    pub status: UpdateStatus,
    pub checked_at: Option<String>,
    pub last_success_at: Option<String>,
    pub api_etag: Option<String>,
    pub latest: Option<StagedRelease>,
    pub staged: Option<StagedBinary>,
    pub download: Option<UpdateDownload>,
    pub ignored_version: Option<String>,
    pub last_error: Option<UpdateError>,
    pub backoff: Backoff,
    pub failed_version: Option<String>,
    pub pending: Option<Pending>,
    pub plugin_error: Option<PluginError>,
    pub last_bound: Option<LastBound>,
    /// Sticky after the boot guard restored the previous binary.
    pub rolled_back: bool,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            schema: UPDATE_SCHEMA,
            status: UpdateStatus::Idle,
            checked_at: None,
            last_success_at: None,
            api_etag: None,
            latest: None,
            staged: None,
            download: None,
            ignored_version: None,
            last_error: None,
            backoff: Backoff::default(),
            failed_version: None,
            pending: None,
            plugin_error: None,
            last_bound: None,
            rolled_back: false,
        }
    }
}

/// `UpdateInfo` returned by the admin ops (`spec/data-shapes.md` §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub enabled: bool,
    pub channel: String,
    pub status: UpdateStatus,
    pub checked_at: Option<String>,
    pub last_success_at: Option<String>,
    pub latest: Option<UpdateLatest>,
    pub staged: bool,
    pub download: Option<UpdateDownload>,
    pub ignored_version: Option<String>,
    pub applying: bool,
    pub rolled_back: bool,
    pub restart_required: bool,
    pub last_error: Option<UpdateError>,
    pub plugin_error: Option<PluginError>,
}

impl UpdateInfo {
    /// Builds the wire view from the persistent state and the effective config.
    pub fn from_state(current_version: &str, config: &UpdateConfig, state: &UpdateState) -> Self {
        let enabled = config.enabled;
        let status = if enabled {
            state.status
        } else {
            UpdateStatus::Idle
        };
        let staged = state.staged.as_ref().is_some_and(|staged| {
            state
                .latest
                .as_ref()
                .is_some_and(|latest| latest.version == staged.version)
        });
        let applying = enabled && state.status == UpdateStatus::Applying;
        Self {
            current_version: current_version.to_string(),
            enabled,
            channel: config.channel.clone(),
            status,
            checked_at: state.checked_at.clone(),
            last_success_at: state.last_success_at.clone(),
            latest: state.latest.clone(),
            staged,
            download: if status == UpdateStatus::Downloading {
                state.download.clone()
            } else {
                None
            },
            ignored_version: state.ignored_version.clone(),
            applying,
            rolled_back: state.rolled_back,
            restart_required: enabled && staged && !applying,
            last_error: state.last_error.clone(),
            plugin_error: state.plugin_error.clone(),
        }
    }
}

/// Errors from state persistence / locking.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("state io: {0}")]
    Io(String),
    #[error("state serialize: {0}")]
    Serialize(String),
}

/// Errors from acquiring the updates `.lock`.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("another update is already in progress ({0})")]
    Locked(String),
    #[error("lock io: {0}")]
    Io(String),
}

/// Reads `<dir>/state.json`; a missing or unreadable file yields the default state.
pub fn load(dir: &Path) -> UpdateState {
    let path = dir.join(STATE_FILE_NAME);
    let Ok(text) = fs::read_to_string(&path) else {
        return UpdateState::default();
    };
    match serde_json::from_str::<UpdateState>(&text) {
        Ok(mut state) => {
            state.schema = UPDATE_SCHEMA;
            state
        }
        Err(error) => {
            tracing::warn!("update state {} is unreadable: {error}", path.display());
            UpdateState::default()
        }
    }
}

/// Atomically writes `<dir>/state.json` (temp + fsync + rename + fsync dir, 0600).
pub fn save(dir: &Path, state: &UpdateState) -> Result<(), StateError> {
    create_dir_0700(dir).map_err(|error| StateError::Io(error.to_string()))?;
    let mut state = state.clone();
    state.schema = UPDATE_SCHEMA;
    let mut body =
        serde_json::to_vec_pretty(&state).map_err(|e| StateError::Serialize(e.to_string()))?;
    body.push(b'\n');
    let tmp = dir.join(format!(
        ".{STATE_FILE_NAME}.{}.{}.tmp",
        std::process::id(),
        next_counter()
    ));
    let write_result = write_file_mode(&tmp, &body, 0o600, true);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(StateError::Io(error.to_string()));
    }
    if let Err(error) = fs::rename(&tmp, dir.join(STATE_FILE_NAME)) {
        let _ = fs::remove_file(&tmp);
        return Err(StateError::Io(error.to_string()));
    }
    let _ = set_mode(&dir.join(STATE_FILE_NAME), 0o600);
    sync_dir(dir);
    Ok(())
}

/// A held `.lock`; removed on drop when it still carries our pid.
pub struct UpdateLock {
    path: PathBuf,
    pid: u32,
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        if let Ok(text) = fs::read_to_string(&self.path) {
            let owner = text
                .split_whitespace()
                .next()
                .and_then(|p| p.parse::<u32>().ok());
            if owner == Some(self.pid) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

/// Acquires `<dir>/.lock` (contents: `<pid> <unix_ms>`). A lock older than
/// [`LOCK_STALE_MS`] is reclaimed; a fresh lock held by another process is `Locked`.
pub fn lock(dir: &Path) -> Result<UpdateLock, LockError> {
    create_dir_0700(dir).map_err(|error| LockError::Io(error.to_string()))?;
    let path = dir.join(LOCK_FILE_NAME);
    let pid = std::process::id();
    let now_ms = unix_ms_now();
    for attempt in 0..2 {
        if path.exists() {
            if attempt == 0 && lock_is_stale(&path, now_ms) {
                let _ = fs::remove_file(&path);
            } else {
                let content = fs::read_to_string(&path).unwrap_or_default();
                let content = content.trim().to_string();
                return Err(LockError::Locked(content));
            }
        }
        let body = format!("{pid} {now_ms}\n");
        match open_new_mode(&path, 0o600).and_then(|mut file| {
            file.write_all(body.as_bytes())?;
            file.sync_all()
        }) {
            Ok(()) => {
                return Ok(UpdateLock { path, pid });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt == 0 {
                    continue;
                }
                return Err(LockError::Locked(String::new()));
            }
            Err(error) => return Err(LockError::Io(error.to_string())),
        }
    }
    Err(LockError::Locked(String::new()))
}

fn lock_is_stale(path: &Path, now_ms: u64) -> bool {
    if let Ok(text) = fs::read_to_string(path)
        && let Some(ts) = text
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<u64>().ok())
    {
        if now_ms.saturating_sub(ts) > LOCK_STALE_MS {
            return true;
        }
        return false;
    }
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|age| now_ms.saturating_sub(age.as_millis() as u64) > LOCK_STALE_MS)
        .unwrap_or(false)
}

/// Creates `dir` with mode 0700 (existing directories are tightened best effort).
pub fn create_dir_0700(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        let _ = set_mode(dir, 0o700);
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }
    let _ = set_mode(dir, 0o700);
    Ok(())
}

/// Sets Unix file mode (no-op elsewhere).
pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// Writes `body` to `path` with `mode`, optionally fsyncing the file.
pub fn write_file_mode(path: &Path, body: &[u8], mode: u32, sync: bool) -> std::io::Result<()> {
    let mut file = open_new_mode(path, mode)?;
    file.write_all(body)?;
    file.flush()?;
    if sync {
        file.sync_all()?;
    }
    Ok(())
}

fn open_new_mode(path: &Path, mode: u32) -> std::io::Result<fs::File> {
    let _ = fs::remove_file(path);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(path)
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

/// Best-effort directory fsync after a rename.
pub fn sync_dir(dir: &Path) {
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// Monotonic counter for unique temp names in this process.
pub fn next_counter() -> u64 {
    TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Unix milliseconds now.
pub fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// RFC 3339 UTC with milliseconds (`2026-12-26T12:00:00.123Z`).
pub fn now_rfc3339() -> String {
    rfc3339_ms(SystemTime::now())
}

/// Formats `time` as RFC 3339 UTC with milliseconds.
pub fn rfc3339_ms(time: SystemTime) -> String {
    let millis = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let seconds = millis.div_euclid(1000);
    let ms = millis.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// Formats `unix_ms` (milliseconds since the epoch) as RFC 3339 UTC.
pub fn rfc3339_from_unix_ms(unix_ms: u64) -> String {
    rfc3339_ms(UNIX_EPOCH + std::time::Duration::from_millis(unix_ms))
}

/// Parses RFC 3339 UTC timestamps (`...Z`, optional fractional seconds) to unix ms.
pub fn parse_rfc3339_ms(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    let (hms, frac) = match time.split_once('.') {
        Some((hms, frac)) => (hms, Some(frac)),
        None => (time, None),
    };
    let mut time_parts = hms.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second: i64 = time_parts.next()?.parse().ok()?;
    let millis = match frac {
        Some(frac) => {
            let digits: String = frac.chars().take(3).collect();
            let padded = format!("{digits:0<3}");
            padded.parse::<i64>().ok()?
        }
        None => 0,
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(seconds * 1000 + millis).ok()
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_round_trips() {
        let time = UNIX_EPOCH + std::time::Duration::from_millis(1_798_205_043_123);
        let text = rfc3339_ms(time);
        assert_eq!(text, "2026-12-25T13:24:03.123Z");
        assert_eq!(parse_rfc3339_ms(&text), Some(1_798_205_043_123));
        assert_eq!(
            parse_rfc3339_ms("2026-12-25T13:24:03Z"),
            Some(1_798_205_043_000)
        );
        assert_eq!(parse_rfc3339_ms("nonsense"), None);
    }

    #[test]
    fn state_round_trips_and_defaults_on_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("updates");
        let mut state = load(&state_dir);
        assert_eq!(state.schema, 1);
        assert_eq!(state.status, UpdateStatus::Idle);
        state.status = UpdateStatus::Staged;
        state.checked_at = Some(now_rfc3339());
        state.latest = Some(UpdateLatest {
            version: "0.4.0".into(),
            tag: "v0.4.0".into(),
            release_url: "https://github.com/aimlapi/atomic-router/releases/tag/v0.4.0".into(),
            asset: "atomic-router-aarch64-apple-darwin.tar.gz".into(),
            size: Some(123),
            sha256: Some("ab".repeat(32)),
            signature_verified: true,
        });
        state.backoff = Backoff {
            failures: 2,
            next_check_at: Some("2026-12-26T13:00:00.000Z".into()),
        };
        save(&state_dir, &state).unwrap();
        let loaded = load(&state_dir);
        assert_eq!(loaded.latest, state.latest);
        assert_eq!(loaded.backoff, state.backoff);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(state_dir.join(STATE_FILE_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            let dmode = fs::metadata(&state_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(dmode, 0o700);
        }
        // Unknown/older shapes fall back to defaults instead of failing boot.
        fs::write(state_dir.join(STATE_FILE_NAME), b"{ not json").unwrap();
        assert_eq!(load(&state_dir), UpdateState::default());
        // Comment tolerates missing fields.
        fs::write(state_dir.join(STATE_FILE_NAME), b"{\"status\":\"staged\"}").unwrap();
        let partial = load(&state_dir);
        assert_eq!(partial.status, UpdateStatus::Staged);
        assert_eq!(partial.schema, 1);
    }

    #[test]
    fn lock_is_exclusive_and_reclaimed_when_stale() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("updates");
        let guard = lock(&state_dir).unwrap();
        let content = fs::read_to_string(state_dir.join(LOCK_FILE_NAME)).unwrap();
        assert!(content.starts_with(&format!("{} ", std::process::id())));
        assert!(matches!(lock(&state_dir), Err(LockError::Locked(_))));
        drop(guard);
        assert!(!state_dir.join(LOCK_FILE_NAME).exists());
        // A stale timestamp is reclaimed.
        fs::write(state_dir.join(LOCK_FILE_NAME), b"999999 1\n").unwrap();
        let guard = lock(&state_dir).unwrap();
        drop(guard);
    }

    #[test]
    fn update_info_projects_state() {
        let mut config = UpdateConfig::default();
        let state = UpdateState {
            status: UpdateStatus::Staged,
            latest: Some(UpdateLatest {
                version: "0.4.0".into(),
                tag: "v0.4.0".into(),
                release_url: "u".into(),
                asset: "a".into(),
                size: Some(1),
                sha256: Some("x".into()),
                signature_verified: true,
            }),
            staged: Some(StagedBinary {
                version: "0.4.0".into(),
                tag: "v0.4.0".into(),
                path: "/tmp/x".into(),
                sha256: "x".into(),
                size: 1,
                signature_verified: true,
                verified_at: now_rfc3339(),
            }),
            ..UpdateState::default()
        };
        let info = UpdateInfo::from_state("0.3.1", &config, &state);
        assert!(info.staged);
        assert!(info.restart_required);
        assert!(!info.applying);
        assert_eq!(info.status, UpdateStatus::Staged);
        config.enabled = false;
        let info = UpdateInfo::from_state("0.3.1", &config, &state);
        assert_eq!(info.status, UpdateStatus::Idle);
        assert!(!info.enabled);
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["current_version"], "0.3.1");
        assert_eq!(json["channel"], "stable");
        assert_eq!(json["latest"]["version"], "0.4.0");
        assert_eq!(json["staged"], true);
        assert!(json.get("download").is_some());
        // No state object leaks into staged.
        assert!(json["staged"].is_boolean());
    }
}
