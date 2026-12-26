//! Post-update default-plugin refresh (D247): after a binary update the installed
//! default provider plugins that still point at the old release tag are reinstalled
//! from the new tag through the existing install path.
//!
//! The updater crate owns the selection logic and the refresher trait; the composition
//! root implements [`PluginRefresher`] with the existing GitHub fetch + install path
//! (`Control::install_source` / `install_bytes`). A refresh failure keeps the old wasm
//! and records `plugin_error`; it never rolls the binary back and never touches
//! `config.toml`.

use atomic_router_store::rows::PluginRow;
use serde::{Deserialize, Serialize};

/// The provider wasm asset names shipped in the atomic-router release.
pub const DEFAULT_PROVIDER_ASSETS: &[&str] = &[
    "atomic_router_provider_aimlapi.wasm",
    "atomic_router_provider_openrouter.wasm",
    "atomic_router_provider_fal.wasm",
    "atomic_router_provider_monid.wasm",
    "atomic_router_provider_hirebase.wasm",
    "atomic_router_provider_atomic_mail.wasm",
    "atomic_router_provider_jev.wasm",
    "atomic_router_provider_jobs.wasm",
];

/// Asset names of the shipped default provider plugins.
pub fn default_provider_assets() -> &'static [&'static str] {
    DEFAULT_PROVIDER_ASSETS
}

/// GitHub plugin id (`github:<owner>/<repo>:<tag>:<asset>`).
pub fn github_source_ref(repo: &str, tag: &str, asset: &str) -> String {
    format!("github:{repo}:{tag}:{asset}")
}

/// One installed plugin that should be reinstalled from `to_tag`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshCandidate {
    pub plugin_key: String,
    /// Current source id (`github:<repo>:<from_tag>:<asset>`).
    pub source_ref: String,
    /// Source id on the new tag (`github:<repo>:<to_tag>:<asset>`).
    pub target_source_ref: String,
    pub asset: String,
}

/// Selects installed default provider plugins whose `source_ref` is exactly
/// `github:<repo>:<from_tag>:<asset>` for one of the shipped provider assets.
/// Custom/third-party plugins and local plugins are never selected.
pub fn refresh_candidates(
    plugins: &[PluginRow],
    repo: &str,
    from_tag: &str,
    to_tag: &str,
) -> Vec<RefreshCandidate> {
    let mut out = Vec::new();
    for plugin in plugins {
        if plugin.source.as_str() != "github" {
            continue;
        }
        for asset in DEFAULT_PROVIDER_ASSETS {
            if plugin.source_ref == github_source_ref(repo, from_tag, asset) {
                out.push(RefreshCandidate {
                    plugin_key: plugin.plugin_key.clone(),
                    source_ref: plugin.source_ref.clone(),
                    target_source_ref: github_source_ref(repo, to_tag, asset),
                    asset: (*asset).to_string(),
                });
                break;
            }
        }
    }
    out.sort_by(|a, b| a.plugin_key.cmp(&b.plugin_key));
    out
}

/// A plugin refresh failure (kept as a warning in `plugin_error`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRefreshError {
    pub plugin_key: String,
    pub message: String,
}

/// Implemented by the composition root with the existing plugin install path.
pub trait PluginRefresher: Send + Sync {
    /// Reinstalls installed default plugins pinned to `from_tag` from `to_tag`; returns
    /// one error per plugin that failed (empty = all succeeded or nothing to do).
    fn reinstall_default_plugins(&self, from_tag: &str, to_tag: &str) -> Vec<PluginRefreshError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::surface::{PluginSource, PluginStatus};

    fn row(plugin_key: &str, source: PluginSource, source_ref: &str) -> PluginRow {
        PluginRow {
            id: source_ref.to_string(),
            plugin_key: plugin_key.to_string(),
            slug: plugin_key.replace(':', "_"),
            source,
            source_ref: source_ref.to_string(),
            version: Some("v0.3.1".into()),
            sha256: String::new(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "0.2.0".into(),
            hosts: Vec::new(),
            installed_at: 0,
            updated_at: 0,
            described_at: 0,
            dependencies: Vec::new(),
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
        }
    }

    #[test]
    fn selects_only_untouched_default_plugins_on_the_old_tag() {
        let plugins = vec![
            row(
                "github:aimlapi/atomic-router:atomic_router_provider_aimlapi.wasm",
                PluginSource::Github,
                "github:aimlapi/atomic-router:v0.3.1:atomic_router_provider_aimlapi.wasm",
            ),
            row(
                "github:aimlapi/atomic-router:atomic_router_provider_fal.wasm",
                PluginSource::Github,
                "github:aimlapi/atomic-router:v0.3.1:atomic_router_provider_fal.wasm",
            ),
            // Pinned to another tag: left alone.
            row(
                "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm",
                PluginSource::Github,
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_jev.wasm",
            ),
            // Custom third-party plugin: left alone.
            row(
                "github:someone/else:plugin.wasm",
                PluginSource::Github,
                "github:someone/else:v0.3.1:plugin.wasm",
            ),
            // Local plugin: left alone.
            row("local:mine", PluginSource::Local, "local:mine"),
        ];
        let candidates = refresh_candidates(&plugins, "aimlapi/atomic-router", "v0.3.1", "v0.4.0");
        assert_eq!(candidates.len(), 2);
        assert_eq!(
            candidates[0].source_ref,
            "github:aimlapi/atomic-router:v0.3.1:atomic_router_provider_aimlapi.wasm"
        );
        assert_eq!(
            candidates[0].target_source_ref,
            "github:aimlapi/atomic-router:v0.4.0:atomic_router_provider_aimlapi.wasm"
        );
        assert_eq!(candidates[0].asset, "atomic_router_provider_aimlapi.wasm");
        assert_eq!(candidates[1].asset, "atomic_router_provider_fal.wasm");
        // New tag already: nothing to do.
        assert!(
            refresh_candidates(&plugins, "aimlapi/atomic-router", "v0.4.0", "v0.5.0").is_empty()
        );
    }
}

#[cfg(test)]
mod all_assets_tests {
    use super::*;
    use atomic_router_shared::surface::{PluginSource, PluginStatus};

    #[test]
    fn refresh_candidates_covers_all_eight_shipped_assets() {
        let plugins: Vec<PluginRow> = DEFAULT_PROVIDER_ASSETS
            .iter()
            .map(|asset| {
                let source_ref = format!("github:aimlapi/atomic-router:v0.3.1:{asset}");
                PluginRow {
                    id: source_ref.clone(),
                    plugin_key: format!("github:aimlapi/atomic-router:{asset}"),
                    slug: asset.replace('.', "_"),
                    source: PluginSource::Github,
                    source_ref,
                    version: Some("v0.3.1".into()),
                    sha256: String::new(),
                    status: PluginStatus::Active,
                    status_error: None,
                    contract: "atomic-router:provider@0.3.0".into(),
                    hosts: Vec::new(),
                    installed_at: 0,
                    updated_at: 0,
                    described_at: 0,
                    dependencies: Vec::new(),
                    catalog_ttl_s: 0,
                    synced_at: 0,
                    sync_error: None,
                }
            })
            .collect();
        let candidates = refresh_candidates(&plugins, "aimlapi/atomic-router", "v0.3.1", "v0.4.0");
        assert_eq!(candidates.len(), 8);
        for asset in DEFAULT_PROVIDER_ASSETS {
            assert!(
                candidates.iter().any(|c| c.asset == *asset),
                "missing {asset}"
            );
        }
    }
}
