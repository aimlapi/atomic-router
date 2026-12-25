//! Private `/data` writes (D207): PII files (`profile.json`, `resume.md`,
//! `applications.jsonl`, suggestions/embeddings/contacts) are written 0600 inside 0700
//! directories where the host filesystem has POSIX modes; on wasm32-wasip2 (`cfg(unix)`
//! is false) the host process umask (`0o077`, Fix E) governs created files.

use std::path::Path;

use crate::{ProviderError, provider_error};

fn internal(message: impl Into<String>) -> ProviderError {
    provider_error(500, "internal", message)
}

#[cfg(unix)]
fn chmod(path: &Path, mode: u32) -> Result<(), ProviderError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| internal(format!("set permissions on {}: {error}", path.display())))
}

#[cfg(not(unix))]
fn chmod(_path: &Path, _mode: u32) -> Result<(), ProviderError> {
    Ok(())
}

/// Creates `dir` (and parents) and narrows it to 0700 on unix.
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), ProviderError> {
    std::fs::create_dir_all(dir)
        .map_err(|error| internal(format!("create data directory: {error}")))?;
    chmod(dir, 0o700)
}

/// Narrows an existing file to 0600 on unix.
pub(crate) fn set_private_file(path: &Path) -> Result<(), ProviderError> {
    chmod(path, 0o600)
}

/// Writes `dir/file` atomically (temp file + rename), creating private (0700) parent
/// directories and a 0600 file.
pub(crate) fn write_bytes_atomic(
    dir: &Path,
    file: &str,
    bytes: &[u8],
) -> Result<(), ProviderError> {
    ensure_private_dir(dir)?;
    let path = dir.join(file);
    let parent = path.parent().unwrap_or(dir);
    ensure_private_dir(parent)?;
    let tmp = parent.join(format!(
        "{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("data")
    ));
    std::fs::write(&tmp, bytes).map_err(|error| internal(format!("write {file}: {error}")))?;
    if let Err(error) = set_private_file(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(internal(format!("replace {file}: {error}")));
    }
    set_private_file(&path)
}
