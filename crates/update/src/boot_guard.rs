//! Crash-loop guard (D247, r1 §4.5): `pending` is written before the binary rename;
//! every boot of the new version increments `boots`; more than two failed boots restore
//! `previous/atomic-router-<old>` over the installed executable and exit 75. A
//! successful readiness clears `pending` and triggers the plugin refresh.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::state::{
    PREVIOUS_DIR_NAME, Pending, PluginError, UpdateError, UpdateErrorKind, UpdateStatus, load,
    next_counter, now_rfc3339, save, set_mode, sync_dir, write_file_mode,
};
use crate::{UpdateService, current_version};

/// Outcome of [`boot_guard_at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootGuardOutcome {
    /// No pending update for this version (or still within the retry budget).
    Proceed,
    /// The previous binary was restored over the install path; the caller exits 75.
    RolledBack {
        from_version: String,
        to_version: String,
    },
}

fn state_dir(managed_dir: &Path) -> PathBuf {
    managed_dir.join("updates")
}

/// Runs the boot guard before the database/listeners open. On a rollback the process
/// exits with code 75 so the supervisor starts the restored binary.
pub fn boot_guard(managed_dir: &Path, current_version: &str) {
    let install_path = crate::resolve_exe();
    if let BootGuardOutcome::RolledBack {
        from_version,
        to_version,
    } = boot_guard_at(managed_dir, current_version, &install_path)
    {
        tracing::warn!(
            "update to {to_version} rolled back to {from_version}; restoring previous binary and exiting 75"
        );
        std::process::exit(75);
    }
}

/// [`boot_guard`] with an explicit install path and without exiting (tests, callers
/// that own the exit).
pub fn boot_guard_at(
    managed_dir: &Path,
    current_version: &str,
    install_path: &Path,
) -> BootGuardOutcome {
    let dir = state_dir(managed_dir);
    let mut state = load(&dir);
    let Some(pending) = state.pending.clone() else {
        return BootGuardOutcome::Proceed;
    };
    if pending.to_version != current_version {
        return BootGuardOutcome::Proceed;
    }
    let mut pending = pending;
    pending.boots = pending.boots.saturating_add(1);
    state.pending = Some(pending.clone());
    let _ = save(&dir, &state);
    if pending.boots <= 2 {
        return BootGuardOutcome::Proceed;
    }

    // Two failed starts of the new version: restore the previous binary.
    let backup_path = PathBuf::from(&pending.backup_path);
    let restore_error = restore_previous(&backup_path, install_path).err();
    state.pending = None;
    state.rolled_back = true;
    state.failed_version = Some(pending.to_version.clone());
    state.staged = None;
    state.latest = None;
    state.download = None;
    state.status = UpdateStatus::Error;
    state.last_error = Some(UpdateError::new(
        UpdateErrorKind::Other,
        match &restore_error {
            Some(error) => format!(
                "update to {} rolled back after failed boots (restore failed: {error})",
                pending.to_version
            ),
            None => format!(
                "update to {} rolled back after failed boots",
                pending.to_version
            ),
        },
    ));
    let _ = save(&dir, &state);
    if let Some(error) = restore_error {
        tracing::warn!("boot guard restore failed: {error}");
    }
    BootGuardOutcome::RolledBack {
        from_version: pending.from_version,
        to_version: pending.to_version,
    }
}

fn restore_previous(backup: &Path, install_path: &Path) -> Result<(), String> {
    let bytes = fs::read(backup).map_err(|error| format!("read {}: {error}", backup.display()))?;
    let install_dir = install_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let temp = install_dir.join(format!(
        ".atomic-router.restore.{}.{}.tmp",
        std::process::id(),
        next_counter()
    ));
    write_file_mode(&temp, &bytes, 0o755, true)
        .map_err(|error| format!("write {}: {error}", temp.display()))?;
    fs::rename(&temp, install_path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!("rename over {}: {error}", install_path.display())
    })?;
    let _ = set_mode(install_path, 0o755);
    sync_dir(&install_dir);
    Ok(())
}

/// `true` when an apply is pending for this process (pending exists with
/// `from_version == current_version` and a different `to_version`). Read-only.
pub fn boot_guard_pre_restart(managed_dir: &Path, current_version: &str) -> bool {
    let state = load(&state_dir(managed_dir));
    state.pending.as_ref().is_some_and(|pending| {
        pending.from_version == current_version && pending.to_version != current_version
    })
}

/// Clears `pending` after readiness and, when a binary update just completed, triggers
/// the default-plugin refresh (`update_plugins`).
pub fn mark_ready(service: &Arc<UpdateService>) {
    let pending: Option<Pending> = service.with_state(|st| {
        if st
            .pending
            .as_ref()
            .is_some_and(|p| p.to_version == current_version())
        {
            let pending = st.pending.take();
            st.status = UpdateStatus::Idle;
            st.latest = None;
            st.staged = None;
            st.download = None;
            st.last_error = None;
            st.rolled_back = false;
            st.failed_version = None;
            st.plugin_error = None;
            pending
        } else {
            None
        }
    });
    let Some(pending) = pending else {
        return;
    };
    // The staged version directory for the now-running version is no longer needed;
    // validate the semver before joining/removing a path from persisted state (L5).
    if semver::Version::parse(&pending.to_version).is_ok() {
        let _ = fs::remove_dir_all(service.state_dir().join(&pending.to_version));
    }
    let _ = PREVIOUS_DIR_NAME; // `previous/` stays until the next successful update.
    if !service.config().update_plugins {
        return;
    }
    let Some(refresher) = service.plugin_refresher() else {
        return;
    };
    let from_tag = format!("v{}", pending.from_version);
    let to_tag = format!("v{}", pending.to_version);
    let errors = refresher.reinstall_default_plugins(&from_tag, &to_tag);
    if !errors.is_empty() {
        let message = errors
            .iter()
            .map(|error| format!("{}: {}", error.plugin_key, error.message))
            .collect::<Vec<_>>()
            .join("; ");
        service.with_state(|st| {
            st.plugin_error = Some(PluginError {
                at: now_rfc3339(),
                message,
            });
        });
    }
}
