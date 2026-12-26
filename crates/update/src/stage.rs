//! Download + verify + stage a release (D247, r1 §8.2): `SHA256SUMS` and its minisign
//! signature, the platform asset (streamed to `.part`, capped), strict tar extraction,
//! an exact `--version` check and the persistent `staged` record.

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::github::{self, GithubError};
use crate::state::{
    BINARY_NAME, StagedBinary, UpdateDownload, UpdateError, UpdateErrorKind, UpdateStatus,
    create_dir_0700, next_counter, now_rfc3339, set_mode, sync_dir, write_file_mode,
};
use crate::verify::{self, VerifyError};
use crate::{UpdateService, tar};

/// Maximum compressed asset size (128 MiB).
pub const ASSET_MAX_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum extracted binary size (256 MiB).
pub const BINARY_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum `SHA256SUMS` size (1 MiB).
pub const SHA256SUMS_MAX_BYTES: u64 = 1024 * 1024;
/// Maximum signature size (64 KiB).
pub const SIGNATURE_MAX_BYTES: u64 = 64 * 1024;
/// Timeout for the staged binary `--version` check.
pub const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout for metadata downloads (sums + signature).
pub const METADATA_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// Timeout for the asset download.
pub const ASSET_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Progress persist throttle during a download.
const PROGRESS_PERSIST_INTERVAL_MS: u64 = 250;

/// `--version` check failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VersionCheckError {
    #[error("spawn {binary}: {error}")]
    Spawn { binary: String, error: String },
    #[error("`--version` timed out after {}s", timeout_ms / 1000)]
    Timeout { timeout_ms: u64 },
    #[error("`--version` exited with status {status:?}")]
    BadStatus { status: Option<i32> },
    #[error("`--version` printed {got:?}, expected {expected:?}")]
    Mismatch { got: String, expected: String },
}

fn io_kind(error: &std::io::Error) -> UpdateErrorKind {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => UpdateErrorKind::Permission,
        std::io::ErrorKind::StorageFull => UpdateErrorKind::DiskFull,
        _ => UpdateErrorKind::Other,
    }
}

fn io_error(context: &str, error: std::io::Error) -> UpdateError {
    UpdateError::new(io_kind(&error), format!("{context}: {error}"))
}

/// Runs `binary --version` with a clean environment and a timeout, expecting exactly
/// `atomic-router <version>`.
pub async fn verify_binary_version(
    binary: &Path,
    version: &str,
    timeout: Duration,
) -> Result<(), VersionCheckError> {
    let mut command = tokio::process::Command::new(binary);
    command
        .arg("--version")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().map_err(|error| VersionCheckError::Spawn {
        binary: binary.display().to_string(),
        error: error.to_string(),
    })?;
    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(VersionCheckError::Spawn {
                binary: binary.display().to_string(),
                error: error.to_string(),
            });
        }
        Err(_) => {
            return Err(VersionCheckError::Timeout {
                timeout_ms: timeout.as_millis() as u64,
            });
        }
    };
    if !output.status.success() {
        return Err(VersionCheckError::BadStatus {
            status: output.status.code(),
        });
    }
    let got = String::from_utf8_lossy(&output.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    let expected = format!("atomic-router {version}");
    if got != expected {
        return Err(VersionCheckError::Mismatch { got, expected });
    }
    Ok(())
}

/// Downloads, verifies and stages the `latest` release of `service`.
pub async fn stage(service: &Arc<UpdateService>) -> Result<(), UpdateError> {
    // L10: hold the cross-process `.lock` across the stage (download, verify, state) so
    // two instances sharing a managed dir cannot clobber `.part` files or state.
    let _lock = service.hold_lock().map_err(|error| {
        UpdateError::new(
            UpdateErrorKind::Other,
            format!("another update is in progress: {error}"),
        )
    })?;
    let Some(latest) = service.state_read(|st| st.latest.clone()) else {
        return Err(UpdateError::new(
            UpdateErrorKind::Other,
            "no available release to stage",
        ));
    };
    // Already staged for this version: nothing to do.
    let staged_now = service.state_read(|st| st.staged.clone());
    if let Some(staged) = staged_now
        && staged.version == latest.version
        && Path::new(&staged.path).is_file()
    {
        return Ok(());
    }

    let config = service.config();
    let repo = config.repo.clone();
    let base = service.github_base_url().to_string();
    let token = service.token().map(str::to_string);
    let pubkey = service.pubkey().to_string();
    let asset = latest.asset.clone();
    let tag = latest.tag.clone();
    let version = latest.version.clone();
    let release_dir = service.state_dir().join(&version);
    create_dir_0700(&release_dir).map_err(|error| io_error("create stage dir", error))?;

    let download_base = format!("{base}/{repo}/releases/download/{tag}");
    let sums_url = format!("{download_base}/SHA256SUMS");
    let sig_url = format!("{download_base}/SHA256SUMS.minisig");
    let asset_url = format!("{download_base}/{asset}");

    let client = service.http_client();

    // SHA256SUMS (cap 1 MiB).
    let sums_path = release_dir.join("SHA256SUMS");
    let sums_part = release_dir.join("SHA256SUMS.part");
    github::download(
        client,
        &sums_url,
        token.as_deref(),
        &sums_part,
        SHA256SUMS_MAX_BYTES,
        METADATA_DOWNLOAD_TIMEOUT,
    )
    .await
    .map_err(GithubError::into_update_error)?;
    fs::rename(&sums_part, &sums_path).map_err(|error| io_error("rename SHA256SUMS", error))?;
    let _ = set_mode(&sums_path, 0o600);

    // SHA256SUMS.minisig (cap 64 KiB).
    let sig_path = release_dir.join("SHA256SUMS.minisig");
    let sig_part = release_dir.join("SHA256SUMS.minisig.part");
    github::download(
        client,
        &sig_url,
        token.as_deref(),
        &sig_part,
        SIGNATURE_MAX_BYTES,
        METADATA_DOWNLOAD_TIMEOUT,
    )
    .await
    .map_err(|error| {
        if error.kind == UpdateErrorKind::NotFoundOrPrivate {
            UpdateError::new(
                UpdateErrorKind::Signature,
                format!("SHA256SUMS.minisig missing: {}", error.message),
            )
        } else {
            error.into_update_error()
        }
    })?;
    fs::rename(&sig_part, &sig_path)
        .map_err(|error| io_error("rename SHA256SUMS.minisig", error))?;
    let _ = set_mode(&sig_path, 0o600);

    let sums_bytes = fs::read(&sums_path).map_err(|error| io_error("read SHA256SUMS", error))?;
    let sig_bytes = fs::read(&sig_path).map_err(|error| io_error("read signature", error))?;

    // Signature over SHA256SUMS with trusted comment `atomic-router <tag>`; fail closed.
    verify::verify_sums_signature(&sums_bytes, &sig_bytes, &pubkey, &tag).map_err(|error| {
        let message = match &error {
            VerifyError::TrustedCommentMismatch { got, expected } => {
                format!("trusted comment mismatch: got {got:?}, expected {expected:?}")
            }
            other => other.to_string(),
        };
        UpdateError::new(UpdateErrorKind::Signature, message)
    })?;

    let sums_text = String::from_utf8_lossy(&sums_bytes);
    let expected = verify::expected_sha256(&sums_text, &asset).ok_or_else(|| {
        UpdateError::new(
            UpdateErrorKind::Checksum,
            format!("SHA256SUMS has no entry for {asset}"),
        )
    })?;
    // Cross-check the GitHub API asset digest when the API path provided one.
    if let Some(api_sha) = latest.sha256.as_deref()
        && !api_sha.eq_ignore_ascii_case(&expected)
    {
        return Err(UpdateError::new(
            UpdateErrorKind::Checksum,
            format!("GitHub asset digest {api_sha} disagrees with SHA256SUMS {expected}"),
        ));
    }

    // Start the asset download: status `downloading` with progress.
    let started_at = now_rfc3339();
    let total_hint = latest.size;
    service.with_state(|st| {
        st.status = UpdateStatus::Downloading;
        st.download = Some(UpdateDownload {
            bytes: 0,
            total: total_hint,
            started_at: started_at.clone(),
        });
        st.last_error = None;
    });

    let asset_path = release_dir.join(&asset);
    let asset_part = release_dir.join(format!("{asset}.part"));
    let progress_service = Arc::clone(service);
    let progress_started = started_at.clone();
    let mut last_persist = Instant::now();
    let downloaded = github::download_with_progress(
        client,
        &asset_url,
        token.as_deref(),
        &asset_part,
        ASSET_MAX_BYTES,
        ASSET_DOWNLOAD_TIMEOUT,
        move |bytes, total| {
            if last_persist.elapsed() < Duration::from_millis(PROGRESS_PERSIST_INTERVAL_MS) {
                return;
            }
            last_persist = Instant::now();
            let started_at = progress_started.clone();
            progress_service.with_state(|st| {
                st.download = Some(UpdateDownload {
                    bytes,
                    total,
                    started_at,
                });
            });
        },
    )
    .await
    .map_err(GithubError::into_update_error)?;

    fs::rename(&asset_part, &asset_path).map_err(|error| io_error("rename asset", error))?;
    let _ = set_mode(&asset_path, 0o600);
    let asset_size = downloaded
        .total
        .filter(|length| *length == downloaded.bytes)
        .unwrap_or(downloaded.bytes);

    // Asset SHA-256 against SHA256SUMS (and the API digest when present).
    let actual = verify::sha256_file(&asset_path).map_err(|error| io_error("hash asset", error))?;
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(UpdateError::new(
            UpdateErrorKind::Checksum,
            format!("asset sha256 {actual} does not match SHA256SUMS {expected}"),
        ));
    }
    if let Some(api_sha) = latest.sha256.as_deref()
        && !api_sha.eq_ignore_ascii_case(&actual)
    {
        return Err(UpdateError::new(
            UpdateErrorKind::Checksum,
            format!("asset sha256 {actual} disagrees with GitHub asset digest {api_sha}"),
        ));
    }

    // Strict extraction.
    let archive = fs::read(&asset_path).map_err(|error| io_error("read asset", error))?;
    let binary_bytes = tar::extract_binary(&archive, BINARY_MAX_BYTES).map_err(|error| {
        UpdateError::new(UpdateErrorKind::Other, format!("extract {asset}: {error}"))
    })?;
    // L5: the staged `sha256` is the extracted binary's SHA-256, which `apply` re-verifies
    // against the staged file before replacing the installed executable.
    let binary_sha = verify::sha256_hex(&binary_bytes);
    let binary_path = release_dir.join(BINARY_NAME);
    let binary_tmp = release_dir.join(format!(
        ".{BINARY_NAME}.{}.{}.tmp",
        std::process::id(),
        next_counter()
    ));
    write_file_mode(&binary_tmp, &binary_bytes, 0o755, true)
        .map_err(|error| io_error("write staged binary", error))?;
    if let Err(error) = fs::rename(&binary_tmp, &binary_path) {
        let _ = fs::remove_file(&binary_tmp);
        return Err(io_error("rename staged binary", error));
    }
    let _ = set_mode(&binary_path, 0o755);
    sync_dir(&release_dir);

    // `--version` exact check (5 s, clean env).
    verify_binary_version(&binary_path, &version, VERSION_CHECK_TIMEOUT)
        .await
        .map_err(|error| UpdateError::new(UpdateErrorKind::VersionMismatch, error.to_string()))?;

    let verified_at = now_rfc3339();
    let old_stage_dir = service.state_read(|st| {
        st.staged
            .as_ref()
            .filter(|staged| staged.version != version)
            .map(|staged| staged.version.clone())
    });
    let staged = StagedBinary {
        version: version.clone(),
        tag: tag.clone(),
        path: binary_path.to_string_lossy().into_owned(),
        sha256: binary_sha.clone(),
        size: asset_size,
        signature_verified: true,
        verified_at,
    };
    service.with_state(|st| {
        if let Some(latest) = st.latest.as_mut()
            && latest.version == version
        {
            latest.size = Some(asset_size);
            latest.sha256 = Some(actual.clone());
            latest.signature_verified = true;
        }
        st.staged = Some(staged);
        st.status = UpdateStatus::Staged;
        st.download = None;
        st.last_error = None;
        st.failed_version = None;
    });
    if let Some(old_version) = old_stage_dir {
        let _ = fs::remove_dir_all(service.state_dir().join(old_version));
    }
    // Remove leftover partial files from this version dir on success.
    if let Ok(entries) = fs::read_dir(&release_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "part") {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(())
}
