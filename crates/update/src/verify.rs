//! Integrity checks for the release metadata (D247): Ed25519 minisign signature over
//! `SHA256SUMS` (with the trusted comment binding the tag) and the asset SHA-256 line.
//!
//! Verification uses `minisign-verify` (zero-dependency Ed25519 + BLAKE2b verifier),
//! which verifies both the signature and the global comment signature over the trusted
//! comment; the comment itself is checked against `atomic-router <tag>`.

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};

/// Signature verification failures (all fail closed).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    #[error("invalid minisign public key: {0}")]
    InvalidKey(String),
    #[error("malformed minisign signature: {0}")]
    MalformedSignature(String),
    #[error("signature was made with a different key")]
    KeyMismatch,
    #[error("minisign signature verification failed")]
    InvalidSignature,
    #[error("trusted comment mismatch: got {got:?}, expected {expected:?}")]
    TrustedCommentMismatch { got: String, expected: String },
}

/// Verifies the minisign signature over `sums` and that the trusted comment is exactly
/// `atomic-router <expected_tag>`.
pub fn verify_sums_signature(
    sums: &[u8],
    sig: &[u8],
    pubkey: &str,
    expected_tag: &str,
) -> Result<(), VerifyError> {
    let public_key = parse_public_key(pubkey)?;
    let sig_text = std::str::from_utf8(sig)
        .map_err(|error| VerifyError::MalformedSignature(error.to_string()))?;
    let signature = Signature::decode(sig_text)
        .map_err(|error| VerifyError::MalformedSignature(error.to_string()))?;
    public_key
        .verify(sums, &signature, true)
        .map_err(|error| match error {
            minisign_verify::Error::UnexpectedKeyId => VerifyError::KeyMismatch,
            minisign_verify::Error::UnexpectedAlgorithm
            | minisign_verify::Error::UnsupportedAlgorithm => {
                VerifyError::MalformedSignature(error.to_string())
            }
            _ => VerifyError::InvalidSignature,
        })?;
    let expected = format!("atomic-router {expected_tag}");
    let got = signature.trusted_comment().to_string();
    if got != expected {
        return Err(VerifyError::TrustedCommentMismatch { got, expected });
    }
    Ok(())
}

fn parse_public_key(pubkey: &str) -> Result<PublicKey, VerifyError> {
    let trimmed = pubkey.trim();
    if trimmed.is_empty() {
        return Err(VerifyError::InvalidKey("empty public key".into()));
    }
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let key_line = lines
        .iter()
        .rev()
        .find(|line| line.starts_with("RW"))
        .copied()
        .ok_or_else(|| VerifyError::InvalidKey("missing base64 `RW…` key line".into()))?;
    let parsed = if lines.len() >= 2 && lines[0].starts_with("untrusted comment:") {
        PublicKey::decode(trimmed)
    } else {
        PublicKey::from_base64(key_line)
    };
    parsed.map_err(|error| VerifyError::InvalidKey(error.to_string()))
}

/// Finds the SHA-256 hex digest for `asset` in a `SHA256SUMS` file (`<hex>  <name>` or
/// `<hex> *<name>`, with an optional `./` prefix on the name).
pub fn expected_sha256(sums: &str, asset: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name == asset {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Lowercase hex SHA-256 of a file (streamed).
pub fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test-only minisign Ed25519 keypair generated with `minisign -G -E -W`.
    // The real release secret key is not in the repository.
    const TEST_PUBKEY: &str = "untrusted comment: minisign public key 7DCD249CEBF0FF6C\nRWRs//DrnCTNffNX8hNlE4LRmsOVV18yjy5B6+NoFNo1+jGarQAaIEDb\n";
    const TEST_SIG: &str = "untrusted comment: signature from minisign secret key\nRURs//DrnCTNfcB6hRknwp1bCSzUlQFe3cVYy8lAyj9aB0oN1m67/t3/pzbxU7rn8hh3eIVw+vApdkrI8iwWBPS1UVXiqGvGPwk=\ntrusted comment: atomic-router v0.4.0\nEaozYG9yTgJVZiXbvH2Dg6FGVhvElbsXeRz+AHTzOs3fPsePOqDLQvo51l3aeHMHnfJAdYmTCc1i7bpF3JP3Aw==\n";
    const TEST_SUMS: &[u8] = b"hello\n";

    #[test]
    fn verifies_valid_signature_and_comment() {
        verify_sums_signature(TEST_SUMS, TEST_SIG.as_bytes(), TEST_PUBKEY, "v0.4.0").unwrap();
        // Also accepts the bare base64 public key line.
        let bare = "RWRs//DrnCTNffNX8hNlE4LRmsOVV18yjy5B6+NoFNo1+jGarQAaIEDb";
        verify_sums_signature(TEST_SUMS, TEST_SIG.as_bytes(), bare, "v0.4.0").unwrap();
    }

    #[test]
    fn rejects_wrong_comment_wrong_message_wrong_key_and_garbage() {
        let err = verify_sums_signature(TEST_SUMS, TEST_SIG.as_bytes(), TEST_PUBKEY, "v0.4.1")
            .unwrap_err();
        assert!(
            matches!(err, VerifyError::TrustedCommentMismatch { .. }),
            "{err}"
        );
        let err = verify_sums_signature(b"tampered\n", TEST_SIG.as_bytes(), TEST_PUBKEY, "v0.4.0")
            .unwrap_err();
        assert_eq!(err, VerifyError::InvalidSignature);
        let other_pub = "untrusted comment: minisign public key 4AA35F3D8B22D725\nRWQl1yKLPV+jSleYF0Oux/IdvMLfcvl9+uPxR7HA1eWEhF3U/+zzaB/S";
        let err =
            verify_sums_signature(TEST_SUMS, TEST_SIG.as_bytes(), other_pub, "v0.4.0").unwrap_err();
        assert_eq!(err, VerifyError::KeyMismatch);
        assert!(verify_sums_signature(TEST_SUMS, b"junk", TEST_PUBKEY, "v0.4.0").is_err());
        assert!(
            verify_sums_signature(TEST_SUMS, TEST_SIG.as_bytes(), "RWnotbase64", "v0.4.0").is_err()
        );
    }

    #[test]
    fn parses_sha256sums_lines() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{}  atomic-router-x86_64-unknown-linux-gnu.tar.gz\n{} *atomic-router-aarch64-apple-darwin.tar.gz\nnot a line\n{}  ./atomic-router-x86_64-apple-darwin.tar.gz\n",
            hash.to_uppercase(),
            "b".repeat(64),
            "c".repeat(64)
        );
        assert_eq!(
            expected_sha256(&sums, "atomic-router-x86_64-unknown-linux-gnu.tar.gz"),
            Some(hash)
        );
        assert_eq!(
            expected_sha256(&sums, "atomic-router-aarch64-apple-darwin.tar.gz"),
            Some("b".repeat(64))
        );
        assert_eq!(
            expected_sha256(&sums, "atomic-router-x86_64-apple-darwin.tar.gz"),
            Some("c".repeat(64))
        );
        assert_eq!(expected_sha256(&sums, "missing.tar.gz"), None);
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"hello\n"),
            "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
        );
    }
}
