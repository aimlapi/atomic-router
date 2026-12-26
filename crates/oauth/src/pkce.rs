//! PKCE S256 (RFC 7636), cancellation-resistant `state` and flow ids (D271).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// `base64url` of `bytes` random bytes from the OS CSPRNG.
pub fn random_b64url(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("OS randomness unavailable");
    URL_SAFE_NO_PAD.encode(buffer)
}

/// PKCE code verifier: `base64url(64 random bytes)` (86 chars, within RFC 7636's 43..128).
pub fn generate_verifier() -> String {
    random_b64url(64)
}

/// PKCE S256 challenge: `base64url(SHA256(ASCII(verifier)))`.
pub fn challenge_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Single-use `state`: `base64url(32 random bytes)`.
pub fn generate_state() -> String {
    random_b64url(32)
}

/// Flow id: 16 random bytes as lowercase hex.
pub fn flow_id() -> String {
    let mut buffer = [0u8; 16];
    getrandom::fill(&mut buffer).expect("OS randomness unavailable");
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_appendix_b_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            challenge_s256(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifier_state_and_flow_id_shapes() {
        let verifier = generate_verifier();
        assert_eq!(verifier.len(), 86);
        assert!(
            verifier
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert!((43..=128).contains(&verifier.len()));
        let challenge = challenge_s256(&verifier);
        assert_eq!(challenge.len(), 43);
        let state = generate_state();
        assert_eq!(state.len(), 43);
        let a = generate_state();
        let b = generate_state();
        assert_ne!(a, b);
        let id = flow_id();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
