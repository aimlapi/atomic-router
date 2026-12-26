//! Compile-time target triple → release asset name (D247). Unknown targets are
//! `unsupported_platform`; there is no "closest" asset fallback.

/// The target triple captured by `build.rs` (`ATOMIC_ROUTER_TARGET`).
pub fn current_target() -> &'static str {
    env!("ATOMIC_ROUTER_TARGET")
}

/// Release asset name for a target triple, or `None` when the target is not shipped.
pub fn asset_name(target: &str) -> Option<&'static str> {
    match target {
        "x86_64-unknown-linux-gnu" => Some("atomic-router-x86_64-unknown-linux-gnu.tar.gz"),
        "aarch64-apple-darwin" => Some("atomic-router-aarch64-apple-darwin.tar.gz"),
        "x86_64-apple-darwin" => Some("atomic-router-x86_64-apple-darwin.tar.gz"),
        _ => None,
    }
}

/// Release asset name for the compiled target.
pub fn current_asset() -> Option<&'static str> {
    asset_name(current_target())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_three_shipped_targets() {
        assert_eq!(
            asset_name("x86_64-unknown-linux-gnu"),
            Some("atomic-router-x86_64-unknown-linux-gnu.tar.gz")
        );
        assert_eq!(
            asset_name("aarch64-apple-darwin"),
            Some("atomic-router-aarch64-apple-darwin.tar.gz")
        );
        assert_eq!(
            asset_name("x86_64-apple-darwin"),
            Some("atomic-router-x86_64-apple-darwin.tar.gz")
        );
    }

    #[test]
    fn unknown_target_is_none() {
        assert_eq!(asset_name("aarch64-unknown-linux-gnu"), None);
        assert_eq!(asset_name("x86_64-pc-windows-msvc"), None);
        assert_eq!(asset_name(""), None);
    }

    #[test]
    fn compiled_target_is_one_of_the_shipped_ones() {
        assert!(current_asset().is_some(), "{}", current_target());
    }
}
