//! Token rules shared by the admin bearer check and the opt-in data-plane auth (D135,
//! D136): constant-time comparison, minimum token length and the allowed charset.

/// Minimum admin token length (32 hex chars is 16 bytes; 32 chars is the floor).
pub const MIN_ADMIN_TOKEN_LEN: usize = 32;
/// Minimum data-plane token length when `[auth] data_tokens` is configured.
pub const MIN_DATA_TOKEN_LEN: usize = 8;

/// Constant-time byte comparison. Length is not secret; equal-length inputs compare in
/// time independent of the first differing byte.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// A usable admin token: at least [`MIN_ADMIN_TOKEN_LEN`] ASCII graphic characters (no
/// whitespace).
pub fn valid_admin_token(token: &str) -> bool {
    token.len() >= MIN_ADMIN_TOKEN_LEN && token.bytes().all(|byte| byte.is_ascii_graphic())
}

/// A usable data-plane token: at least [`MIN_DATA_TOKEN_LEN`] ASCII graphic characters.
pub fn valid_data_token(token: &str) -> bool {
    token.len() >= MIN_DATA_TOKEN_LEN && token.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_compares_bytes() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn token_rules() {
        assert!(valid_admin_token(&"a".repeat(MIN_ADMIN_TOKEN_LEN)));
        assert!(!valid_admin_token(&"a".repeat(MIN_ADMIN_TOKEN_LEN - 1)));
        assert!(!valid_admin_token(&format!(
            "{} ",
            "a".repeat(MIN_ADMIN_TOKEN_LEN)
        )));
        assert!(!valid_admin_token(""));
        assert!(valid_data_token("secret-token-1"));
        assert!(!valid_data_token("short"));
        assert!(!valid_data_token("has space"));
    }
}
