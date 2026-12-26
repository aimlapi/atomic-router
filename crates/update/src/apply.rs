//! Apply/restart primitives (D247, r1 §4): backup the running binary, write `pending`
//! before replacing, atomically rename a sibling temp over the installed executable,
//! then signal the restart after ~300 ms. The composition root performs the drain and
//! the actual restart (exit 75 under a service supervisor, `execv` in the foreground).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::state::{
    BINARY_NAME, PREVIOUS_DIR_NAME, Pending, UpdateError, UpdateErrorKind, UpdateStatus,
    create_dir_0700, next_counter, now_rfc3339, set_mode, sync_dir, write_file_mode,
};
use crate::{UpdateService, current_version};

/// Delay between accepting `apply` and signaling the restart so the 202 response flushes.
pub const APPLY_DELAY_MS: u32 = 300;

/// How the process must restart after an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartMode {
    /// Under launchd/systemd: exit 75 and let the supervisor start the new binary.
    Service,
    /// Foreground: `execv` the new binary with the original argv.
    Foreground,
}

/// Service supervisors that set a marker env var (r1 §4.3).
pub const SERVICE_ENV_VARS: &[&str] = &["XPC_SERVICE_NAME", "INVOCATION_ID", "JOURNAL_STREAM"];

/// Detects the restart mode from the process environment.
pub fn detect_mode() -> RestartMode {
    detect_mode_with(|name| std::env::var(name).ok())
}

/// [`detect_mode`] with an injectable environment lookup (tests).
pub fn detect_mode_with(get: impl Fn(&str) -> Option<String>) -> RestartMode {
    if SERVICE_ENV_VARS.iter().any(|name| {
        get(name).is_some_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0"
        })
    }) {
        RestartMode::Service
    } else {
        RestartMode::Foreground
    }
}

/// Paths owned by a package manager the updater must not replace.
pub const MANAGED_PATH_MARKERS: &[&str] = &["/Cellar/", "/opt/homebrew/", "/nix/store/"];

/// `true` when `path` lives in a package-manager-owned prefix.
pub fn is_managed_externally(path: &Path) -> bool {
    let text = path.to_string_lossy();
    MANAGED_PATH_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
}

/// Errors from [`apply`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    #[error("no staged update")]
    NotStaged,
    #[error("install directory is not writable: {}", path.display())]
    NotWritable { path: PathBuf },
    #[error("installation is managed externally: {}", path.display())]
    ManagedExternally { path: PathBuf },
    #[error("staged update failed verification: {0}")]
    Verify(String),
    #[error("apply failed: {0}")]
    Io(String),
}

impl ApplyError {
    /// `details.reason` for the admin op's 409 `conflict`.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NotStaged => "update_not_staged",
            Self::NotWritable { .. } => "install_dir_not_writable",
            Self::ManagedExternally { .. } => "managed_externally",
            Self::Verify(_) => "staged_verification_failed",
            Self::Io(_) => "update_not_staged",
        }
    }

    /// `details.path` when the error concerns a path.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::NotWritable { path } | Self::ManagedExternally { path } => Some(path),
            _ => None,
        }
    }
}

/// The 202 response body of `POST /update/apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyAck {
    pub status: String,
    pub from_version: String,
    pub to_version: String,
    pub restart: RestartMode,
    pub restart_in_ms: u32,
}

impl ApplyAck {
    pub fn applying(
        from_version: impl Into<String>,
        to_version: impl Into<String>,
        restart: RestartMode,
    ) -> Self {
        Self {
            status: "applying".to_string(),
            from_version: from_version.into(),
            to_version: to_version.into(),
            restart,
            restart_in_ms: APPLY_DELAY_MS,
        }
    }
}

/// Validates the staged update, backs up the running binary, writes `pending`, replaces
/// the executable atomically and schedules the restart signal after ~300 ms.
pub async fn apply(service: &Arc<UpdateService>) -> Result<ApplyAck, ApplyError> {
    let state = service.state_snapshot();
    // Idempotent while applying: return the same 202 body.
    if state.status == UpdateStatus::Applying
        && let Some(pending) = &state.pending
    {
        return Ok(ApplyAck::applying(
            pending.from_version.clone(),
            pending.to_version.clone(),
            detect_mode(),
        ));
    }
    let Some(staged) = state.staged.clone() else {
        return Err(ApplyError::NotStaged);
    };
    let staged_path = PathBuf::from(&staged.path);
    if !staged_path.is_file() {
        return Err(ApplyError::NotStaged);
    }
    // L5: re-verify the staged binary before backing up/replacing (TOC-TOU within the same
    // user): semver version, signature flag and SHA-256 against the recorded state.
    if semver::Version::parse(&staged.version).is_err() {
        return Err(ApplyError::Verify(format!(
            "staged version {:?} is not valid semver",
            staged.version
        )));
    }
    if !staged.signature_verified {
        return Err(ApplyError::Verify(
            "staged signature was not verified".to_string(),
        ));
    }
    let actual_sha = crate::verify::sha256_file(&staged_path)
        .map_err(|error| ApplyError::Verify(format!("hash staged binary: {error}")))?;
    if !actual_sha.eq_ignore_ascii_case(&staged.sha256) {
        return Err(ApplyError::Verify(format!(
            "staged binary sha256 {actual_sha} does not match recorded {}",
            staged.sha256
        )));
    }
    let install_path = service.install_path().to_path_buf();
    if is_managed_externally(&install_path) {
        return Err(ApplyError::ManagedExternally { path: install_path });
    }
    let install_dir = install_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    probe_writable(&install_dir).map_err(|_| ApplyError::NotWritable {
        path: install_dir.clone(),
    })?;

    let from_version = current_version().to_string();
    let to_version = staged.version.clone();
    let lock = service
        .hold_lock()
        .map_err(|error| ApplyError::Io(error.to_string()))?;

    // 1. Backup the current binary (last known good).
    let previous_dir = service.state_dir().join(PREVIOUS_DIR_NAME);
    create_dir_0700(&previous_dir).map_err(|error| ApplyError::Io(error.to_string()))?;
    let backup_path = previous_dir.join(format!("{BINARY_NAME}-{from_version}"));
    let backup_bytes = fs::read(&install_path)
        .map_err(|error| ApplyError::Io(format!("read running binary: {error}")))?;
    let backup_tmp = previous_dir.join(format!(
        ".{BINARY_NAME}-{from_version}.{}.{}.tmp",
        std::process::id(),
        next_counter()
    ));
    write_file_mode(&backup_tmp, &backup_bytes, 0o755, true)
        .map_err(|error| ApplyError::Io(format!("write backup: {error}")))?;
    if let Err(error) = fs::rename(&backup_tmp, &backup_path) {
        let _ = fs::remove_file(&backup_tmp);
        return Err(ApplyError::Io(format!("rename backup: {error}")));
    }
    sync_dir(&previous_dir);
    let _ = set_mode(&backup_path, 0o755);

    // 2. `pending` + `applying` are persisted before the rename.
    let pending = Pending {
        from_version: from_version.clone(),
        to_version: to_version.clone(),
        boots: 0,
        backup_path: backup_path.to_string_lossy().into_owned(),
        started_at: now_rfc3339(),
    };
    service.with_state(|st| {
        st.pending = Some(pending);
        st.status = UpdateStatus::Applying;
        st.download = None;
        st.last_error = None;
    });

    // 3. Copy the staged binary to a sibling temp in the install dir, then rename over.
    let staged_bytes = match fs::read(&staged_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            revert_pending(service, &format!("read staged binary: {error}"));
            return Err(ApplyError::Io(format!("read staged binary: {error}")));
        }
    };
    let temp = install_dir.join(format!(
        ".{BINARY_NAME}.update.{}.{}.tmp",
        std::process::id(),
        next_counter()
    ));
    if let Err(error) = write_file_mode(&temp, &staged_bytes, 0o755, true) {
        let _ = fs::remove_file(&temp);
        revert_pending(service, &format!("write new binary: {error}"));
        return Err(ApplyError::Io(format!("write new binary: {error}")));
    }
    if let Err(error) = fs::rename(&temp, &install_path) {
        let _ = fs::remove_file(&temp);
        revert_pending(service, &format!("replace binary: {error}"));
        return Err(ApplyError::Io(format!("replace binary: {error}")));
    }
    let _ = set_mode(&install_path, 0o755);
    sync_dir(&install_dir);
    drop(lock);

    // 4. Schedule the restart signal ~300 ms later so the 202 response can flush.
    service.signal_restart_after(Duration::from_millis(APPLY_DELAY_MS as u64));
    Ok(ApplyAck::applying(from_version, to_version, detect_mode()))
}

fn revert_pending(service: &Arc<UpdateService>, message: &str) {
    service.with_state(|st| {
        if st.pending.as_ref().is_some_and(|p| p.boots == 0) {
            st.pending = None;
        }
        st.status = UpdateStatus::Error;
        st.last_error = Some(UpdateError::new(UpdateErrorKind::Other, message));
    });
}

fn probe_writable(dir: &Path) -> io::Result<()> {
    let probe = dir.join(format!(
        ".atomic-router.writeprobe.{}.{}",
        std::process::id(),
        next_counter()
    ));
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)?;
    drop(file);
    let _ = fs::remove_file(&probe);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_service_mode_from_supervisor_env() {
        assert_eq!(detect_mode_with(|_| None), RestartMode::Foreground);
        for name in SERVICE_ENV_VARS {
            let mode = detect_mode_with(|key| (key == *name).then(|| "1".to_string()));
            assert_eq!(mode, RestartMode::Service, "{name}");
        }
        assert_eq!(
            detect_mode_with(|key| (key == "XPC_SERVICE_NAME").then(String::new)),
            RestartMode::Foreground
        );
        // macOS launchd sets XPC_SERVICE_NAME=0 for non-XPC processes; that is foreground.
        assert_eq!(
            detect_mode_with(|key| (key == "XPC_SERVICE_NAME").then(|| "0".to_string())),
            RestartMode::Foreground
        );
        // A real launchd job label is service mode; INVOCATION_ID/JOURNAL_STREAM too.
        assert_eq!(
            detect_mode_with(|key| (key == "XPC_SERVICE_NAME")
                .then(|| "com.aimlapi.atomic-router.abc".to_string())),
            RestartMode::Service
        );
        assert_eq!(
            detect_mode_with(|key| (key == "JOURNAL_STREAM").then(|| "8:12345".to_string())),
            RestartMode::Service
        );
    }

    #[test]
    fn detects_package_manager_paths() {
        assert!(is_managed_externally(Path::new(
            "/opt/homebrew/Cellar/atomic-router/0.3.1/bin/atomic-router"
        )));
        assert!(is_managed_externally(Path::new(
            "/nix/store/abc/bin/atomic-router"
        )));
        assert!(!is_managed_externally(Path::new(
            "/Users/me/.local/bin/atomic-router"
        )));
    }

    #[test]
    fn ack_serializes_with_the_spec_field_names() {
        let ack = ApplyAck::applying("0.3.1", "0.4.0", RestartMode::Foreground);
        let json = serde_json::to_value(&ack).unwrap();
        assert_eq!(json["status"], "applying");
        assert_eq!(json["from_version"], "0.3.1");
        assert_eq!(json["to_version"], "0.4.0");
        assert_eq!(json["restart"], "foreground");
        assert_eq!(json["restart_in_ms"], 300);
        let svc = ApplyAck::applying("0.3.1", "0.4.0", RestartMode::Service);
        assert_eq!(serde_json::to_value(&svc).unwrap()["restart"], "service");
    }
}
