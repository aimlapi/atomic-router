//! Naming: plugin slugs and registered MCP tool names (D64, D77, D86).

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

/// The function-calling limit for a registered MCP tool name (D64).
pub const MCP_NAME_MAX_LEN: usize = 64;

/// Splits a plugin key `github:<org>/<repo>:<asset>` into `(org, repo, asset)`.
pub fn parse_github_key(plugin_key: &str) -> Option<(&str, &str, &str)> {
    let rest = plugin_key.strip_prefix("github:")?;
    let (repo_path, asset) = rest.split_once(':')?;
    if asset.is_empty() || asset.contains(':') {
        return None;
    }
    let (org, repo) = repo_path.split_once('/')?;
    if org.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    Some((org, repo, asset))
}

/// Splits an installed GitHub id `github:<org>/<repo>:<tag>:<asset>` into
/// `(org, repo, tag, asset)`.
pub fn parse_github_id(plugin_id: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = plugin_id.strip_prefix("github:")?;
    let (repo_path, tail) = rest.split_once(':')?;
    let (tag, asset) = tail.split_once(':')?;
    if tag.is_empty() || asset.is_empty() || asset.contains(':') {
        return None;
    }
    let (org, repo) = repo_path.split_once('/')?;
    if org.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    Some((org, repo, tag, asset))
}

/// The stem of a `local:<stem>` plugin key or id.
pub fn local_stem(plugin_key: &str) -> Option<&str> {
    plugin_key
        .strip_prefix("local:")
        .filter(|stem| !stem.is_empty())
}

/// A valid registry owner: `[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})` (D261).
pub fn valid_registry_owner(owner: &str) -> bool {
    let mut chars = owner.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    owner.len() <= 39 && chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A valid registry repo name: `[A-Za-z0-9._-]{1,100}`, excluding `.` / `..` (D261).
pub fn valid_registry_repo(repo: &str) -> bool {
    repo != "."
        && repo != ".."
        && !repo.is_empty()
        && repo.len() <= 100
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Parses a registry source (`owner/repo`, `github:owner/repo`,
/// `https://github.com/owner/repo`) into `(owner, repo)` (D261). The host must be
/// `github.com` (lowercased; trailing `/` and `.git` stripped); owner and repo must match
/// the registry identity patterns.
pub fn parse_registry_id(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let rest = if let Some(rest) = trimmed.strip_prefix("github:") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        let (host, path) = rest.split_once('/')?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    } else if trimmed.contains("://") {
        return None;
    } else {
        trimmed
    };
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, repo) = rest.split_once('/')?;
    if repo.contains('/') || !valid_registry_owner(owner) || !valid_registry_repo(repo) {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

/// The canonical registry id `github:<owner>/<repo>` (D261).
pub fn registry_id(owner: &str, repo: &str) -> String {
    format!("github:{owner}/{repo}")
}

/// Parses a `registry:<plugin-id>` or `registry:<owner>/<repo>:<plugin-id>` source into
/// `(Some((owner, repo)) | None, plugin-id)`; `None` when the syntax is invalid.
pub fn parse_registry_source(raw: &str) -> Option<(Option<(String, String)>, String)> {
    let rest = raw.strip_prefix("registry:")?;
    if let Some((repo_part, plugin_id)) = rest.split_once(':') {
        let (owner, repo) = repo_part.split_once('/')?;
        if !valid_registry_owner(owner) || !valid_registry_repo(repo) {
            return None;
        }
        if !valid_registry_plugin_id(plugin_id) {
            return None;
        }
        return Some((
            Some((owner.to_string(), repo.to_string())),
            plugin_id.to_string(),
        ));
    }
    if !valid_registry_plugin_id(rest) {
        return None;
    }
    Some((None, rest.to_string()))
}

/// A registry plugin id: `^[a-z0-9][a-z0-9_]{0,31}$` (D261).
pub fn valid_registry_plugin_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {}
        _ => return false,
    }
    id.len() <= 32 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn normalize_chars(raw: &str, allow_dot: bool) -> String {
    raw.chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || c == '_'
                || c == '-'
                || (allow_dot && c == '.')
            {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Directory-safe plugin slug (D77): `github_<org>_<repo>__<asset>` or `local_<stem>`,
/// lowercased, chars outside `[a-z0-9._-]` → `_`.
pub fn slug(plugin_key: &str) -> String {
    let raw = if let Some((org, repo, asset)) = parse_github_key(plugin_key) {
        format!("github_{org}_{repo}__{asset}")
    } else if let Some(stem) = local_stem(plugin_key) {
        format!("local_{stem}")
    } else {
        plugin_key.to_string()
    };
    normalize_chars(&raw, true)
}

/// Short provider reference for a plugin key, used by provider-qualified tool names
/// (`fal:image_generate`) and short admin plugin references (D200, D201):
/// `local:<stem>` → `<stem>`; `github:<org>/<repo>:<asset>` → the asset stem without
/// `.wasm` and without a leading `atomic_router_provider_` (e.g. `fal`).
pub fn short_plugin_name(plugin_key: &str) -> Option<String> {
    if let Some(stem) = local_stem(plugin_key) {
        return Some(stem.to_string());
    }
    if let Some((_org, _repo, asset)) = parse_github_key(plugin_key) {
        let stem = asset.strip_suffix(".wasm").unwrap_or(asset);
        let short = stem.strip_prefix("atomic_router_provider_").unwrap_or(stem);
        return (!short.is_empty()).then(|| short.to_string());
    }
    None
}

/// Lowercase, replace anything outside `[a-z0-9_-]` with `_`, then truncate names over
/// 64 chars to `raw[..55] + "_" + sha256_hex(raw)[..8]` (D64, D86).
pub fn normalize_mcp_name(raw: &str) -> String {
    let normalized = normalize_chars(raw, false);
    if normalized.len() <= MCP_NAME_MAX_LEN {
        return normalized;
    }
    let digest = sha256_hex(normalized.as_bytes());
    format!("{}_{}", &normalized[..55], &digest[..8])
}

/// The registered MCP tool name for a plugin entry (D64): `<org>_<repo>__<asset>__<tool>`
/// for a GitHub plugin, `local_<stem>__<tool>` for a local plugin.
pub fn mcp_name(plugin_key: &str, tool_name: &str) -> String {
    let raw = if let Some((org, repo, asset)) = parse_github_key(plugin_key) {
        format!("{org}_{repo}__{asset}__{tool_name}")
    } else if let Some(stem) = local_stem(plugin_key) {
        format!("local_{stem}__{tool_name}")
    } else {
        format!("{plugin_key}__{tool_name}")
    };
    normalize_mcp_name(&raw)
}

/// Router-owned MCP tool names are reserved: `search_tool` and `admin_*` (D86, D105).
pub fn is_reserved_mcp_name(name: &str) -> bool {
    name == "search_tool" || name.starts_with("admin_")
}

/// The plugin key of a GitHub installed id: `github:<org>/<repo>:<asset>` (D77).
pub fn github_plugin_key(id: &str) -> Option<String> {
    let (org, repo, _, asset) = parse_github_id(id)?;
    Some(format!("github:{org}/{repo}:{asset}"))
}

/// The plugin key of a local `.wasm` path: `local:<stem>` (D77, D40).
pub fn local_plugin_key(path: &str) -> Option<String> {
    let stem = std::path::Path::new(path).file_stem()?.to_str()?;
    if stem.is_empty() {
        return None;
    }
    Some(format!("local:{stem}"))
}

/// Lowercase hex of the SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_follow_d77() {
        assert_eq!(
            slug("github:Acme/Router-Tools:release.wasm"),
            "github_acme_router-tools__release.wasm"
        );
        assert_eq!(slug("local:My Plugin.v2"), "local_my_plugin.v2");
        assert_eq!(slug("local:demo"), "local_demo");
    }

    #[test]
    fn mcp_names_are_composite_normalized() {
        assert_eq!(
            mcp_name("github:acme/tools:echo.wasm", "Echo Tool"),
            "acme_tools__echo_wasm__echo_tool"
        );
        assert_eq!(mcp_name("local:demo", "echo"), "local_demo__echo");
        assert_eq!(mcp_name("local:demo", "a.b/c"), "local_demo__a_b_c");
    }

    #[test]
    fn long_names_truncate_with_hash() {
        let tool = "x".repeat(80);
        let raw = format!("local_demo__{tool}");
        let name = mcp_name("local:demo", &tool);
        assert_eq!(name.len(), 64);
        let expected = format!("{}_{}", &raw[..55], &sha256_hex(raw.as_bytes())[..8]);
        assert_eq!(name, expected);
        // short names are not touched
        assert_eq!(normalize_mcp_name("local_demo__echo"), "local_demo__echo");
    }

    #[test]
    fn coordinates_parse() {
        assert_eq!(
            parse_github_key("github:org/repo:asset"),
            Some(("org", "repo", "asset"))
        );
        assert_eq!(
            parse_github_id("github:org/repo:v1:asset"),
            Some(("org", "repo", "v1", "asset"))
        );
        assert_eq!(parse_github_key("local:demo"), None);
        assert_eq!(local_stem("local:demo"), Some("demo"));
        assert_eq!(local_stem("local:"), None);
    }

    #[test]
    fn registry_ids_parse_and_canonicalize() {
        for raw in [
            "aimlapi/atomic-router-plugins",
            "github:aimlapi/atomic-router-plugins",
            "https://github.com/aimlapi/atomic-router-plugins",
            "https://github.com/aimlapi/atomic-router-plugins/",
            "https://github.com/aimlapi/atomic-router-plugins.git",
            "https://GitHub.com/aimlapi/atomic-router-plugins",
            "  github:aimlapi/atomic-router-plugins  ",
        ] {
            assert_eq!(
                parse_registry_id(raw),
                Some(("aimlapi".to_string(), "atomic-router-plugins".to_string())),
                "{raw}"
            );
        }
        assert_eq!(
            registry_id("aimlapi", "atomic-router-plugins"),
            "github:aimlapi/atomic-router-plugins"
        );
        for bad in [
            "",
            "aimlapi",
            "https://gitlab.com/a/b",
            "http://github.com/a/b",
            "github:a/b/c",
            "-bad/repo",
            "owner/",
        ] {
            assert_eq!(parse_registry_id(bad), None, "{bad}");
        }
        let long_owner = "a".repeat(40);
        assert_eq!(parse_registry_id(&format!("{long_owner}/repo")), None);
        assert!(valid_registry_plugin_id("openrouter"));
        assert!(valid_registry_plugin_id("atomic_mail"));
        assert!(!valid_registry_plugin_id("OpenRouter"));
        assert!(!valid_registry_plugin_id(""));
        assert_eq!(
            parse_registry_source("registry:openrouter"),
            Some((None, "openrouter".to_string()))
        );
        assert_eq!(
            parse_registry_source("registry:aimlapi/atomic-router-plugins:jobs"),
            Some((
                Some(("aimlapi".to_string(), "atomic-router-plugins".to_string())),
                "jobs".to_string()
            ))
        );
        assert_eq!(parse_registry_source("registry:"), None);
        assert_eq!(parse_registry_source("registry:a/b:Bad"), None);
        assert_eq!(parse_registry_source("registry:a/b"), None);
    }

    #[test]
    fn reserved_names() {
        assert!(is_reserved_mcp_name("search_tool"));
        assert!(is_reserved_mcp_name("admin_plugins_list"));
        assert!(!is_reserved_mcp_name("local_demo__echo"));
    }
}
