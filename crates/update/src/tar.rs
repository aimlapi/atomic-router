//! Strict tar.gz extraction (D247): exactly one regular file named `atomic-router`,
//! no absolute or `..` paths, bounded entry count and size.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;

/// Cap on archive entries inspected before rejecting the archive.
pub const MAX_ENTRIES: usize = 32;

/// Tar extraction failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TarError {
    #[error("archive io: {0}")]
    Io(String),
    #[error("archive path is unsafe: {0:?}")]
    UnsafePath(String),
    #[error("archive has too many entries (>{MAX_ENTRIES})")]
    TooManyEntries,
    #[error("extracted file exceeds {0} bytes")]
    SizeCap(u64),
    #[error("archive has no entry named `atomic-router`")]
    MissingBinary,
    #[error("unexpected archive entry: {0}")]
    UnexpectedEntry(String),
}

/// Extracts the single `atomic-router` regular file from a gzipped tar archive.
pub fn extract_binary(archive: &[u8], max_bytes: u64) -> Result<Vec<u8>, TarError> {
    let decoder = GzDecoder::new(archive);
    let mut tar = tar::Archive::new(decoder);
    let entries = tar
        .entries()
        .map_err(|error| TarError::Io(error.to_string()))?;
    let mut count = 0usize;
    let mut binary: Option<Vec<u8>> = None;
    for entry in entries {
        count += 1;
        if count > MAX_ENTRIES {
            return Err(TarError::TooManyEntries);
        }
        let entry = entry.map_err(|error| TarError::Io(error.to_string()))?;
        let path = entry
            .path()
            .map_err(|error| TarError::Io(error.to_string()))?
            .into_owned();
        let normalized = normalize_path(&path)?;
        if !entry.header().entry_type().is_file() {
            return Err(TarError::UnexpectedEntry(normalized.display().to_string()));
        }
        if normalized != Path::new(crate::state::BINARY_NAME) {
            return Err(TarError::UnexpectedEntry(normalized.display().to_string()));
        }
        if binary.is_some() {
            return Err(TarError::UnexpectedEntry(normalized.display().to_string()));
        }
        let declared = entry.header().size().unwrap_or(0);
        if declared > max_bytes {
            return Err(TarError::SizeCap(max_bytes));
        }
        let mut bytes = Vec::with_capacity(declared.min(max_bytes) as usize);
        let mut limited = entry.take(max_bytes.saturating_add(1));
        limited
            .read_to_end(&mut bytes)
            .map_err(|error| TarError::Io(error.to_string()))?;
        if bytes.len() as u64 > max_bytes {
            return Err(TarError::SizeCap(max_bytes));
        }
        binary = Some(bytes);
    }
    binary.ok_or(TarError::MissingBinary)
}

fn normalize_path(path: &Path) -> Result<PathBuf, TarError> {
    if path.is_absolute() {
        return Err(TarError::UnsafePath(path.display().to_string()));
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(TarError::UnsafePath(path.display().to_string()));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(TarError::UnsafePath(path.display().to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, data) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                builder.append_data(&mut header, name, *data).unwrap();
            }
            builder.finish().unwrap();
        }
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &tar_bytes).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn extracts_single_binary() {
        let archive = gz(&[("atomic-router", b"binary-bytes")]);
        assert_eq!(extract_binary(&archive, 1024).unwrap(), b"binary-bytes");
        // Leading ./ is tolerated.
        let archive = gz(&[("./atomic-router", b"binary-bytes")]);
        assert_eq!(extract_binary(&archive, 1024).unwrap(), b"binary-bytes");
    }

    #[test]
    fn rejects_extra_entries_missing_and_bad_paths() {
        let archive = gz(&[("atomic-router", b"x"), ("README", b"y")]);
        assert!(matches!(
            extract_binary(&archive, 1024),
            Err(TarError::UnexpectedEntry(_))
        ));
        let archive = gz(&[("other", b"x")]);
        assert!(matches!(
            extract_binary(&archive, 1024),
            Err(TarError::UnexpectedEntry(_))
        ));
        let archive = gz(&[]);
        assert_eq!(
            extract_binary(&archive, 1024).unwrap_err(),
            TarError::MissingBinary
        );

        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            {
                let gnu = header.as_gnu_mut().unwrap();
                let name = b"../atomic-router";
                gnu.name[..name.len()].copy_from_slice(name);
            }
            header.set_cksum();
            builder.append(&header, &b"x"[..]).unwrap();
            builder.finish().unwrap();
        }
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &tar_bytes).unwrap();
        let archive = encoder.finish().unwrap();
        assert!(matches!(
            extract_binary(&archive, 1024),
            Err(TarError::UnsafePath(_))
        ));

        let archive = gz(&[("atomic-router", b"1234567890")]);
        assert_eq!(
            extract_binary(&archive, 4).unwrap_err(),
            TarError::SizeCap(4)
        );
        assert!(matches!(
            extract_binary(b"not gzip", 1024),
            Err(TarError::Io(_))
        ));
    }
}
