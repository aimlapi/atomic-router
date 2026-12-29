//! Plugin admin operations: list, install, get, remove, refresh (data-shapes §6 ops 1–5;
//! D77, D84, D99, D105, D107, D109).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_catalog as catalog;
use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_provider_host::{
    DependencyProvider, DescribeResult, HostError, InstalledDependency,
};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, PluginSource, PluginStatus, Surface};
use atomic_router_shared::validate::{dependency_plugin_key, validate_setting_value};
use atomic_router_store::Db;
use atomic_router_store::rows::{PluginRow, SettingDesc};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// True when a describe error is the wasmtime function-type/instantiation trap produced
/// by a module built against an older provider contract (D248 record-shape change).
pub(crate) fn plugin_incompatible_error(error: &HostError) -> bool {
    matches!(error, HostError::Trap(message)
        if message.to_ascii_lowercase().contains("failed to convert function to given type")
            || message.to_ascii_lowercase().contains("type mismatch"))
}

/// Declared dependency ids not satisfied by an installed (non-incompatible) plugin key
/// (D148), computed on read.
fn missing_dependencies(plugin: &PluginRow, all: &[PluginRow]) -> Vec<String> {
    plugin
        .dependencies
        .iter()
        .filter(|dependency| {
            let Some(key) = atomic_router_shared::validate::dependency_plugin_key(dependency)
            else {
                return true;
            };
            !all.iter()
                .any(|other| other.plugin_key == key && other.status != PluginStatus::Incompatible)
        })
        .cloned()
        .collect()
}

/// Required setting names with neither an operator value nor a default, per plugin key
/// (D184); computed on read so the UI can show "Needs api_key".
fn missing_settings_by_plugin(db: &Db) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(rows) = db.list_settings(None) {
        for row in rows {
            if row.required && row.value.is_none() && row.default.is_none() {
                out.entry(row.plugin_key).or_default().push(row.name);
            }
        }
    }
    out
}

/// Catalog row counts per plugin key: `(models, entries)`, one `GROUP BY` query each
/// (D268) instead of loading every catalog row.
fn catalog_counts_by_plugin(db: &Db) -> (HashMap<String, usize>, HashMap<String, usize>) {
    let models = db.model_counts_by_plugin().unwrap_or_default();
    let entries = db.entry_counts_by_plugin().unwrap_or_default();
    (models, entries)
}

/// D199: the status both `admin_plugins_list` and `admin_plugins_get` report. An active
/// plugin whose `module.wasm` is missing on disk is `error` (never `active` for an
/// undescribable plugin) with the read error as `status_error`; stored non-active states
/// keep their stored `status_error`.
pub(crate) fn effective_status(
    managed_dir: &std::path::Path,
    plugin: &PluginRow,
) -> (PluginStatus, Option<String>) {
    if plugin.status == PluginStatus::Active {
        let module_path = managed_dir
            .join("plugins")
            .join(&plugin.slug)
            .join("module.wasm");
        if !module_path.is_file() {
            let message = match std::fs::metadata(&module_path) {
                Err(error) => format!("read {}: {error}", module_path.display()),
                Ok(_) => format!("read {}: not a file", module_path.display()),
            };
            return (PluginStatus::Error, Some(message));
        }
    }
    (plugin.status, plugin.status_error.clone())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plugin_json(
    managed_dir: &std::path::Path,
    plugin: &PluginRow,
    all: &[PluginRow],
    missing_settings: Vec<String>,
    models_count: usize,
    entries_count: usize,
    update: Option<Value>,
) -> Value {
    let (status, status_error) = effective_status(managed_dir, plugin);
    json!({
        "id": plugin.id,
        "plugin_key": plugin.plugin_key,
        "slug": plugin.slug,
        "source": plugin.source.as_str(),
        "source_ref": plugin.source_ref,
        "version": plugin.version,
        "sha256": plugin.sha256,
        "status": status.as_str(),
        "status_error": status_error,
        "contract": plugin.contract,
        "hosts": plugin.hosts,
        "installed_at": plugin.installed_at,
        "updated_at": plugin.updated_at,
        "described_at": plugin.described_at,
        "dependencies": plugin.dependencies,
        "missing_dependencies": missing_dependencies(plugin, all),
        "catalog_ttl_s": plugin.catalog_ttl_s,
        "synced_at": plugin.synced_at,
        "sync_error": plugin.sync_error,
        "missing_settings": missing_settings,
        "models_count": models_count,
        "entries_count": entries_count,
        "update": update,
    })
}

pub(crate) fn plugin_json_single(
    db: &Db,
    managed_dir: &std::path::Path,
    plugin: &PluginRow,
) -> Value {
    let all = db.list_plugins().unwrap_or_default();
    let missing_settings = db
        .missing_required_settings(&plugin.plugin_key)
        .unwrap_or_default();
    // Per-plugin `COUNT(*)` (D268) instead of full-catalog scans.
    let models_count = db.model_count(&plugin.plugin_key).unwrap_or(0);
    let entries_count = db.entry_count(&plugin.plugin_key).unwrap_or(0);
    let update = db
        .get_plugin_update(&plugin.plugin_key)
        .ok()
        .flatten()
        .map(|row| crate::plugin_updates::plugin_update_json(&row, plugin));
    plugin_json(
        managed_dir,
        plugin,
        &all,
        missing_settings,
        models_count,
        entries_count,
        update,
    )
}

pub(crate) fn setting_desc_json(desc: &SettingDesc) -> Value {
    json!({
        "name": desc.name,
        "kind": desc.kind.as_str(),
        "required": desc.required,
        "default": desc.default,
        "description": desc.description,
    })
}

fn hosts_from(descriptor: &Value) -> Vec<String> {
    descriptor
        .get("hosts")
        .and_then(Value::as_array)
        .map(|hosts| {
            hosts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsListArgs {}

/// The plugin's asset stem (`atomic_router_provider_fal` for a GitHub asset, the local
/// stem for `local:<stem>`) — a short-reference candidate next to the slug (D203).
fn plugin_asset_stem(plugin: &PluginRow) -> Option<String> {
    if let Some(stem) = atomic_router_shared::naming::local_stem(&plugin.plugin_key) {
        return Some(stem.to_string());
    }
    let asset = atomic_router_shared::naming::parse_github_key(&plugin.plugin_key)?.2;
    Some(asset.strip_suffix(".wasm").unwrap_or(asset).to_string())
}

/// The short reference candidates of one plugin (its unique short name, else its key).
fn plugin_candidate(plugin: &PluginRow) -> String {
    atomic_router_shared::naming::short_plugin_name(&plugin.plugin_key)
        .unwrap_or_else(|| plugin.plugin_key.clone())
}

impl Control {
    /// Resolves a plugin reference (D203): exact `plugins.id` or `plugins.plugin_key`,
    /// else a unique slug, asset stem / short provider name (`fal`,
    /// `atomic_router_provider_fal`). An unknown reference is 404 `not_found` with the
    /// accepted candidate short references in `details.candidates`; an ambiguous short
    /// reference is 409 `conflict` with `details.candidates`.
    pub(crate) fn resolve_plugin_ref(&self, reference: &str) -> Result<PluginRow, RouterError> {
        if let Some(plugin) = self.db.get_plugin(reference).map_err(store_internal)? {
            return Ok(plugin);
        }
        let plugins = self.db.list_plugins().map_err(store_internal)?;
        let wanted = reference.to_ascii_lowercase();
        let matches: Vec<&PluginRow> = plugins
            .iter()
            .filter(|plugin| {
                plugin.slug.eq_ignore_ascii_case(&wanted)
                    || plugin_asset_stem(plugin).is_some_and(|stem| {
                        stem.eq_ignore_ascii_case(&wanted)
                            || stem
                                .strip_prefix("atomic_router_provider_")
                                .is_some_and(|short| short.eq_ignore_ascii_case(&wanted))
                    })
            })
            .collect();
        match matches.as_slice() {
            [plugin] => Ok((*plugin).clone()),
            [] => {
                let mut candidates: Vec<String> = plugins.iter().map(plugin_candidate).collect();
                candidates.sort();
                candidates.dedup();
                let hint = if candidates.is_empty() {
                    "no plugins are installed — install one with admin_plugins_install".to_string()
                } else {
                    format!("installed plugins: {}", candidates.join(", "))
                };
                let mut error = RouterError::not_found("plugin", reference);
                error.details = Some(json!({
                    "resource": "plugin",
                    "id": reference,
                    "candidates": candidates,
                    "hint": hint,
                }));
                Err(error)
            }
            many => {
                let mut candidates: Vec<String> =
                    many.iter().map(|plugin| plugin_candidate(plugin)).collect();
                candidates.sort();
                Err(RouterError::new(
                    ErrorKind::Conflict,
                    format!(
                        "plugin reference {reference:?} is ambiguous: matches {}",
                        candidates.join(", ")
                    ),
                )
                .with_details(json!({ "candidates": candidates }))
                .with_hint(format!(
                    "pass one of: {} as the plugin id",
                    candidates.join(", ")
                )))
            }
        }
    }
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginIdArgs {
    #[arg(path)]
    pub plugin_id: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginGetArgs {
    #[arg(path)]
    pub plugin_id: String,
    /// Descriptor detail: `full` (default), `summary` (no entry schemas or skill file
    /// contents) or `none` (`descriptor: null`) (D299).
    #[arg(query)]
    pub descriptor: Option<String>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginRemoveArgs {
    #[arg(path)]
    pub plugin_id: String,
    /// Remove even when installed plugins declare it as a dependency (D148).
    #[arg(query)]
    pub force: Option<bool>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsInstallArgs {
    #[arg(body)]
    pub source: String,
    #[arg(body)]
    pub settings: Option<BTreeMap<String, String>>,
    /// Existing installed plugin to replace after this install succeeds (cross-key
    /// migration keeping settings and operator prices, D261).
    #[arg(body)]
    pub replace: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ParsedSource {
    Github {
        id: String,
        key: String,
        org: String,
        repo: String,
        tag: String,
        asset: String,
    },
    /// `https://github.com/<o>/<r>/releases/latest/download/<asset>`: resolved to a pinned
    /// [`ParsedSource::Github`] tag by the async caller (D263).
    GithubLatest {
        org: String,
        repo: String,
        asset: String,
    },
    /// `registry:<plugin-id>` / `registry:<owner>/<repo>:<plugin-id>`: resolved against a
    /// registry index by the installer (D261).
    Registry {
        registry: Option<(String, String)>,
        plugin_id: String,
    },
    Local {
        key: String,
        path: String,
    },
}

impl ParsedSource {
    /// The plugin key (`github:<org>/<repo>:<asset>` / `local:<stem>`) of a resolved
    /// source; `None` for `GithubLatest` and `Registry` until resolved.
    pub fn key(&self) -> Option<&str> {
        match self {
            ParsedSource::Github { key, .. } | ParsedSource::Local { key, .. } => Some(key),
            ParsedSource::GithubLatest { .. } | ParsedSource::Registry { .. } => None,
        }
    }

    /// The stored canonical `id` of a resolved source (`github:<org>/<repo>:<tag>:<asset>`
    /// or `local:<stem>`).
    pub fn id(&self) -> String {
        match self {
            ParsedSource::Github { id, .. } => id.clone(),
            ParsedSource::Local { key, .. } => key.clone(),
            ParsedSource::GithubLatest { .. } | ParsedSource::Registry { .. } => String::new(),
        }
    }
}

fn github_source(org: String, repo: String, tag: String, asset: String) -> ParsedSource {
    ParsedSource::Github {
        id: format!("github:{org}/{repo}:{tag}:{asset}"),
        key: format!("github:{org}/{repo}:{asset}"),
        org,
        repo,
        tag,
        asset,
    }
}

const SOURCE_EXAMPLE: &str = "https://github.com/aimlapi/atomic-router/releases/download/v0.5.0/atomic_router_provider_aimlapi.wasm";
const SOURCE_EXAMPLE_COMPACT: &str =
    "github:aimlapi/atomic-router:v0.5.0:atomic_router_provider_aimlapi.wasm";
const SOURCE_EXAMPLE_FILE: &str = "file:/abs/atomic_router_provider_aimlapi.wasm";

fn source_error(
    message: impl Into<String>,
    hint: impl Into<String>,
    example: Option<&str>,
) -> RouterError {
    let error = RouterError::invalid_field("source", message)
        .with_hint(hint)
        .with_docs(RouterError::DOCS_INSTALL);
    match example {
        Some(example) => error.with_example(example),
        None => error,
    }
}

fn asset_extension_error(source: &str) -> RouterError {
    source_error(
        format!("source {source:?} does not name a .wasm file (a plugin is a wasm component)"),
        "use the release asset ending in .wasm",
        Some(SOURCE_EXAMPLE),
    )
}

fn file_stem_error(path: &str) -> RouterError {
    source_error(
        format!("source path {path:?} has no file name stem; a local plugin's key is local:<stem>"),
        "rename the file to <name>.wasm",
        Some(SOURCE_EXAMPLE_FILE),
    )
}

fn parse_github_source(source: &str) -> Result<ParsedSource, RouterError> {
    if let Some((org, repo, tag, asset)) = naming::parse_github_id(source) {
        if !asset.ends_with(".wasm") {
            return Err(asset_extension_error(source));
        }
        return Ok(github_source(
            org.to_string(),
            repo.to_string(),
            tag.to_string(),
            asset.to_string(),
        ));
    }
    let rest = source.strip_prefix("github:").unwrap_or(source);
    let parts: Vec<&str> = rest.split(':').collect();
    let colon_before_slash = match (rest.find(':'), rest.find('/')) {
        (Some(colon), Some(slash)) => colon < slash,
        (Some(_), None) => true,
        _ => false,
    };
    if colon_before_slash || parts.len() > 4 {
        if parts.len() == 4 && parts.iter().all(|part| !part.is_empty()) {
            let (org, repo, tag, asset) = (parts[0], parts[1], parts[2], parts[3]);
            let compact = format!("github:{org}/{repo}:{tag}:{asset}");
            let example =
                format!("https://github.com/{org}/{repo}/releases/download/{tag}/{asset}");
            return Err(source_error(
                format!(
                    "source {source:?} is not a valid github source: use \"/\" between org and repo (expected github:<org>/<repo>:<tag>:<asset>)"
                ),
                format!(
                    "replace the \":\" after the org with \"/\": {compact} — or paste the release asset URL"
                ),
                Some(&example),
            ));
        }
        return Err(source_error(
            format!(
                "source {source:?} is not a valid github source: use \"/\" between org and repo and \":\" before tag and asset (expected github:<org>/<repo>:<tag>:<asset>)"
            ),
            "replace the \":\" after the org with \"/\" — or paste the release asset URL",
            Some(SOURCE_EXAMPLE),
        ));
    }
    let missing = match parts.len() {
        1 => Some("tag"),
        2 => Some("asset"),
        3 => {
            let repo_path = parts[0];
            let repo_ok = repo_path.split_once('/').is_some_and(|(org, repo)| {
                !org.is_empty() && !repo.is_empty() && !repo.contains('/')
            });
            if !repo_ok {
                None
            } else if parts[1].is_empty() {
                Some("tag")
            } else if parts[2].is_empty() {
                Some("asset")
            } else if !parts[2].ends_with(".wasm") {
                return Err(asset_extension_error(source));
            } else {
                None
            }
        }
        _ => None,
    };
    let message = match missing {
        Some(part) => format!(
            "source {source:?} is not a valid github source: missing {part} (expected github:<org>/<repo>:<tag>:<asset>)"
        ),
        None => format!(
            "source {source:?} is not a valid github source: expected github:<org>/<repo>:<tag>:<asset>"
        ),
    };
    Err(source_error(
        message,
        "the github: form is github:<org>/<repo>:<tag>:<asset>",
        Some(SOURCE_EXAMPLE_COMPACT),
    ))
}

fn same_registry_origin(url: &reqwest::Url, base: &str) -> bool {
    match reqwest::Url::parse(base) {
        Ok(base) => {
            url.scheme() == base.scheme()
                && url.host_str() == base.host_str()
                && url.port_or_known_default() == base.port_or_known_default()
        }
        Err(_) => false,
    }
}

fn parse_url_source(source: &str) -> Result<ParsedSource, RouterError> {
    let Ok(url) = reqwest::Url::parse(source) else {
        return Err(source_error(
            format!("source {source:?} is not a valid URL"),
            "paste the release asset URL or use file:/abs/path.wasm",
            Some(SOURCE_EXAMPLE),
        ));
    };
    let base = github_base_url();
    let is_github = url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("github.com"));
    let github_origin = url.scheme() == "https" && is_github;
    let base_origin = same_registry_origin(&url, &base);
    if !github_origin && !base_origin {
        if is_github || url.scheme() == "http" {
            let example = if let Some(rest) = source.strip_prefix("http://") {
                format!("https://{rest}")
            } else {
                source.replacen("http://", "https://", 1)
            };
            return Err(source_error(
                format!("source {source:?} uses http://; use https://"),
                "replace http:// with https://",
                Some(&example),
            ));
        }
        return Err(source_error(
            format!(
                "source {source:?} is not a GitHub release asset URL: only github.com /releases/download/<tag>/<asset> links are fetched directly"
            ),
            "download the file and install it with file:/abs/path.wasm",
            Some("file:/abs/a.wasm"),
        ));
    }
    if let Some((without_query, _query)) = source.split_once('?') {
        return Err(source_error(
            format!(
                "source {source:?} has a query string; a GitHub release asset URL is https://github.com/<org>/<repo>/releases/download/<tag>/<asset>"
            ),
            "remove the \"?…\" part",
            Some(without_query),
        ));
    }
    let path = url.path();
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let segments: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };
    let relpath = || {
        source_error(
            format!(
                "source {source:?} is not a valid GitHub release asset URL: expected https://github.com/<org>/<repo>/releases/download/<tag>/<asset>"
            ),
            "copy the .wasm asset link from the release page",
            Some(SOURCE_EXAMPLE),
        )
    };
    if segments.len() < 3 || segments[2] != "releases" {
        return Err(source_error(
            format!(
                "source {source:?} is a GitHub repository URL, not a release asset: expected https://github.com/<org>/<repo>/releases/download/<tag>/<asset>"
            ),
            "open the release, right-click the .wasm asset, and copy its link address",
            Some(SOURCE_EXAMPLE),
        ));
    }
    let (org, repo) = (segments[0], segments[1]);
    if org.is_empty() || repo.is_empty() {
        return Err(relpath());
    }
    match segments.get(3).copied() {
        Some("download") => {
            if segments.len() != 6
                || segments[4].is_empty()
                || segments[5].is_empty()
                || segments[5].contains('/')
            {
                return Err(relpath());
            }
            let asset = segments[5];
            if !asset.ends_with(".wasm") {
                return Err(asset_extension_error(source));
            }
            Ok(github_source(
                org.to_string(),
                repo.to_string(),
                segments[4].to_string(),
                asset.to_string(),
            ))
        }
        Some("latest") => {
            if segments.len() != 6 || segments[4] != "download" || segments[5].is_empty() {
                return Err(relpath());
            }
            let asset = segments[5];
            if !asset.ends_with(".wasm") {
                return Err(asset_extension_error(source));
            }
            Ok(ParsedSource::GithubLatest {
                org: org.to_string(),
                repo: repo.to_string(),
                asset: asset.to_string(),
            })
        }
        Some("tag") => Err(source_error(
            format!(
                "source {source:?} is a GitHub release page, not an asset: expected …/releases/download/<tag>/<asset>"
            ),
            "append /download/<asset> to the tag URL, or copy the .wasm asset's link address on that page",
            Some(SOURCE_EXAMPLE),
        )),
        _ => Err(relpath()),
    }
}

fn parse_file_source(source: &str) -> Result<ParsedSource, RouterError> {
    let payload = &source["file:".len()..];
    let path = if let Some(rest) = payload.strip_prefix("//localhost/") {
        format!("/{rest}")
    } else if let Some(rest) = payload.strip_prefix("///") {
        format!("/{rest}")
    } else {
        payload.to_string()
    };
    if path.starts_with('~') {
        return Err(source_error(
            format!(
                "source {source:?} uses ~, which is not expanded; file: needs an absolute path"
            ),
            "replace ~ with your home directory",
            Some("file:/Users/you/foo.wasm"),
        ));
    }
    if !path.starts_with('/') {
        return Err(source_error(
            format!(
                "source {source:?} is a relative file: path; file: needs an absolute path such as file:/abs/foo.wasm"
            ),
            "use an absolute path: the router may run as a service whose working directory is not your shell's",
            Some("file:/abs/foo.wasm"),
        ));
    }
    if !path.ends_with(".wasm") {
        return Err(asset_extension_error(source));
    }
    if path.rsplit('/').next() == Some(".wasm") {
        return Err(file_stem_error(&path));
    }
    let Some(key) = naming::local_plugin_key(&path) else {
        return Err(file_stem_error(&path));
    };
    Ok(ParsedSource::Local { key, path })
}

/// Parses a plugin install source (D263): the GitHub release asset URL, `file:/abs` (and
/// `file:///` / `file://localhost/`), and the aliases `github:<org>/<repo>:<tag>:<asset>`,
/// `/abs/path.wasm`, `registry:<plugin-id>`, `registry:<owner>/<repo>:<plugin-id>`.
/// `releases/latest/download/<asset>` returns [`ParsedSource::GithubLatest`], pinned by
/// [`resolve_latest_source`] before the fetch.
pub fn parse_source(source: &str) -> Result<ParsedSource, RouterError> {
    parse_source_with_latest(source, &mut |_, _| None)
}

/// [`parse_source`] with a synchronous latest-tag seam for unit tests.
pub(crate) fn parse_source_with_latest(
    source: &str,
    resolve_latest: &mut dyn FnMut(&str, &str) -> Option<String>,
) -> Result<ParsedSource, RouterError> {
    let s = source.trim();
    if s.is_empty() {
        return Err(source_error(
            "source is empty",
            "pass a GitHub release asset URL or a local wasm file",
            Some(SOURCE_EXAMPLE),
        ));
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return match parse_url_source(s)? {
            ParsedSource::GithubLatest { org, repo, asset } => match resolve_latest(&org, &repo) {
                Some(tag) => Ok(github_source(org, repo, tag, asset)),
                None => Ok(ParsedSource::GithubLatest { org, repo, asset }),
            },
            other => Ok(other),
        };
    }
    if s.starts_with("github:") {
        return parse_github_source(s);
    }
    if s.starts_with("file:") {
        return parse_file_source(s);
    }
    if s.starts_with('/') {
        if !s.ends_with(".wasm") {
            return Err(asset_extension_error(s));
        }
        if s.rsplit('/').next() == Some(".wasm") {
            return Err(file_stem_error(s));
        }
        let Some(key) = naming::local_plugin_key(s) else {
            return Err(file_stem_error(s));
        };
        return Ok(ParsedSource::Local {
            key,
            path: s.to_string(),
        });
    }
    if s.starts_with("registry:") {
        let Some((registry, plugin_id)) = naming::parse_registry_source(s) else {
            return Err(source_error(
                format!(
                    "source {s:?} is not a valid registry source: expected registry:<plugin-id> or registry:<owner>/<repo>:<plugin-id>"
                ),
                "use registry:<plugin-id> (e.g. registry:openrouter) or registry:<owner>/<repo>:<plugin-id>",
                Some("registry:openrouter"),
            ));
        };
        return Ok(ParsedSource::Registry {
            registry,
            plugin_id,
        });
    }
    if let Some((scheme, _rest)) = s.split_once(':') {
        let looks_like_scheme = !scheme.is_empty()
            && scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if looks_like_scheme {
            return Err(source_error(
                format!(
                    "source {s:?} uses the unsupported scheme \"{scheme}\": expected https://github.com/…/releases/download/<tag>/<asset> or file:/abs/path.wasm"
                ),
                "use a GitHub release asset URL or file:<absolute path>",
                Some(SOURCE_EXAMPLE),
            ));
        }
    }
    Err(source_error(
        format!(
            "source {s:?} has no scheme: expected a GitHub release asset URL (https://github.com/<org>/<repo>/releases/download/<tag>/<asset>) or file:/abs/path.wasm"
        ),
        "prefix a local path with file: and make it absolute",
        Some(SOURCE_EXAMPLE_FILE),
    ))
}

/// Pins a `releases/latest/download/<asset>` source to its resolved tag (D263); other
/// parsed sources pass through unchanged.
pub async fn resolve_latest_source(
    parsed: ParsedSource,
    deadline: Instant,
) -> Result<ParsedSource, RouterError> {
    match parsed {
        ParsedSource::GithubLatest { org, repo, asset } => {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match github_latest_tag(&org, &repo, &asset, remaining.max(Duration::from_millis(1)))
                .await
            {
                Ok(tag) => Ok(github_source(org, repo, tag, asset)),
                Err(reason) => Err(RouterError::install_failed_hint(
                    "fetch",
                    format!("could not resolve the latest release of {org}/{repo}: {reason}"),
                    format!(
                        "pin a tag explicitly: https://github.com/{org}/{repo}/releases/download/<tag>/{asset}"
                    ),
                )
                .with_example(format!(
                    "{}/{org}/{repo}/releases/download/v1/{asset}",
                    github_base_url()
                ))
                .with_docs(RouterError::DOCS_INSTALL)),
            }
        }
        other => Ok(other),
    }
}

/// The host provider contract version (`0.4.0` for `atomic-router:provider@0.4.0`).
pub(crate) fn host_contract_version() -> &'static str {
    atomic_router_provider_host::bindings::CONTRACT
        .rsplit_once('@')
        .map(|(_, version)| version)
        .unwrap_or(atomic_router_provider_host::bindings::CONTRACT)
}

/// GitHub base URL (`ATOMIC_ROUTER_GITHUB_BASE_URL` keeps the loopback test override, D152).
pub fn github_base_url() -> String {
    std::env::var("ATOMIC_ROUTER_GITHUB_BASE_URL")
        .unwrap_or_else(|_| "https://github.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// `ATOMIC_ROUTER_GITHUB_TOKEN` when set and non-empty (D152).
pub fn github_token() -> Option<String> {
    std::env::var("ATOMIC_ROUTER_GITHUB_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

fn same_origin(left: &str, right: &str) -> bool {
    match (reqwest::Url::parse(left), reqwest::Url::parse(right)) {
        (Ok(left), Ok(right)) => {
            left.scheme() == right.scheme()
                && left.host_str() == right.host_str()
                && left.port_or_known_default() == right.port_or_known_default()
        }
        _ => false,
    }
}

/// One GitHub GET response after following redirects (up to 10), with the final URL and
/// only the body of the final response read.
#[derive(Debug, Clone)]
pub struct GithubResponse {
    pub status: u16,
    pub final_url: String,
    pub body: Vec<u8>,
    /// The `ETag` header of the final response, when present (registry index sync, D261).
    pub etag: Option<String>,
}

/// Hard cap on `/releases/latest` metadata bodies (S-09): the redirect response is tiny;
/// 8 MiB is generous while still bounding host memory.
pub const GITHUB_METADATA_MAX_BYTES: usize = 8 * 1024 * 1024;

fn github_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

/// GETs a GitHub URL within `budget`, reading the response body incrementally and failing
/// as soon as it exceeds `max_bytes` (S-09/M-4). `Authorization: Bearer
/// <ATOMIC_ROUTER_GITHUB_TOKEN>` is attached only to requests whose origin is the GitHub
/// base origin (the token is never sent to the cross-host signed asset redirect, D152);
/// redirects are followed manually so that rule holds at every hop. The reqwest client is
/// process-wide (connection/TLS reuse).
pub async fn github_fetch(
    url: &str,
    budget: Duration,
    max_bytes: usize,
) -> Result<GithubResponse, String> {
    github_fetch_with(url, budget, max_bytes, None).await
}

/// [`github_fetch`] with an optional `If-None-Match` header (registry index sync, D261).
pub async fn github_fetch_conditional(
    url: &str,
    budget: Duration,
    max_bytes: usize,
    if_none_match: Option<&str>,
) -> Result<GithubResponse, String> {
    github_fetch_with(url, budget, max_bytes, if_none_match).await
}

async fn github_fetch_with(
    url: &str,
    budget: Duration,
    max_bytes: usize,
    if_none_match: Option<&str>,
) -> Result<GithubResponse, String> {
    let base = github_base_url();
    let token = github_token();
    let client = github_client();
    let deadline = Instant::now() + budget;
    let mut current = url.to_string();
    for _ in 0..=10 {
        let mut request = client.get(&current);
        if let Some(token) = &token
            && github_token_origin(&current, &base)
        {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(etag) = if_none_match {
            request = request.header("If-None-Match", etag);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let response = tokio::time::timeout(remaining, request.send())
            .await
            .map_err(|_| "timed out".to_string())?
            .map_err(|_| "network error".to_string())?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = response.headers().get("location")
        {
            let location = location.to_str().map_err(|_| "network error".to_string())?;
            let next = reqwest::Url::parse(&current)
                .and_then(|base_url| base_url.join(location))
                .map_err(|_| "network error".to_string())?;
            current = next.to_string();
            continue;
        }
        let etag = response
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if let Some(length) = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok())
            && length > max_bytes
        {
            return Err(format!("response body exceeds {max_bytes} bytes"));
        }
        let mut response = response;
        let mut body: Vec<u8> = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let chunk = tokio::time::timeout(remaining, response.chunk())
                .await
                .map_err(|_| "timed out".to_string())?
                .map_err(|_| "network error".to_string())?;
            let Some(chunk) = chunk else { break };
            if body.len() + chunk.len() > max_bytes {
                return Err(format!("response body exceeds {max_bytes} bytes"));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(GithubResponse {
            status,
            final_url: current,
            body,
            etag,
        });
    }
    Err("too many redirects".to_string())
}

/// The token is attached on the GitHub base origin (github.com or the loopback test
/// override) and on `raw.githubusercontent.com` (private registry indexes redirect there,
/// D261); never to a foreign redirect host.
fn github_token_origin(url: &str, base: &str) -> bool {
    if same_origin(url, base) {
        return true;
    }
    match reqwest::Url::parse(url) {
        Ok(parsed) => {
            parsed.scheme() == "https"
                && parsed
                    .host_str()
                    .is_some_and(|host| host.eq_ignore_ascii_case("raw.githubusercontent.com"))
        }
        Err(_) => false,
    }
}

/// A GitHub fetch failure message: keeps the URL and status and hints the token env var on
/// 404/401/403 (private repositories, D152).
pub fn github_status_message(url: &str, status: u16) -> String {
    if matches!(status, 401 | 403 | 404) {
        format!(
            "GET {url} returned {status}; repository may be private — set ATOMIC_ROUTER_GITHUB_TOKEN"
        )
    } else {
        format!("GET {url} returned {status}")
    }
}

/// Resolves `/releases/latest` to its release tag by following the redirect to
/// `/releases/tag/<tag>` (no API rate limit, D148). The caller maps the error to its
/// install stage.
pub async fn github_latest_tag(
    org: &str,
    repo: &str,
    asset: &str,
    budget: Duration,
) -> Result<String, String> {
    let tags = github_release_tags(org, repo, budget).await?;
    latest_tag_for_asset(asset, &tags)
        .ok_or_else(|| format!("no release for {asset} in {org}/{repo}"))
}

/// The release tags in a repo's `releases.atom` feed, newest first (D344): one feed read
/// lists every plugin's per-plugin `<id>-v<X.Y.Z>` tags (plus legacy repo-wide `vX.Y.Z`
/// tags).
pub async fn github_release_tags(
    org: &str,
    repo: &str,
    budget: Duration,
) -> Result<Vec<String>, String> {
    let url = format!("{}/{org}/{repo}/releases.atom", github_base_url());
    let response = github_fetch(&url, budget, GITHUB_METADATA_MAX_BYTES).await?;
    if !(200..300).contains(&response.status) {
        return Err(github_status_message(&url, response.status));
    }
    let body = String::from_utf8_lossy(&response.body);
    Ok(atom_release_tags(&body))
}

/// The release tags in a GitHub `releases.atom` feed (`/releases/tag/<tag>` links), in
/// feed order (newest first).
fn atom_release_tags(body: &str) -> Vec<String> {
    const NEEDLE: &str = "/releases/tag/";
    let mut tags = Vec::new();
    let mut rest = body;
    while let Some(index) = rest.find(NEEDLE) {
        rest = &rest[index + NEEDLE.len()..];
        let end = rest
            .find(|c: char| c == '"' || c == '<' || c == '&' || c.is_whitespace())
            .unwrap_or(rest.len());
        let tag = &rest[..end];
        if !tag.is_empty() && !tags.iter().any(|seen| seen == tag) {
            tags.push(tag.to_string());
        }
        rest = &rest[end..];
    }
    tags
}

/// Picks the release tag for one plugin asset from a release feed (newest first):
/// per-plugin tags `<id>-v<X.Y.Z>` (D344) win; a legacy repo-wide `v<X.Y.Z>` tag (the old
/// releases carried every plugin's asset) is the fallback when the plugin has no tag of
/// its own or the asset name is not a `atomic_router_provider_<id>.wasm` name.
pub(crate) fn latest_tag_for_asset(asset: &str, tags: &[String]) -> Option<String> {
    if let Some(id) = asset
        .strip_prefix("atomic_router_provider_")
        .and_then(|rest| rest.strip_suffix(".wasm"))
    {
        let prefix = format!("{id}-v");
        for tag in tags {
            if let Some(version) = tag.strip_prefix(&prefix)
                && version.starts_with(|c: char| c.is_ascii_digit())
            {
                return Some(tag.clone());
            }
        }
    }
    tags.iter().find(|tag| tag.starts_with('v')).cloned()
}

/// Store-backed [`DependencyProvider`] for `call-plugin` (D148): reads the calling
/// plugin's declared dependencies, installed rows, catalog entries/models and modules.
pub struct StoreDependencyProvider {
    db: Arc<Db>,
    managed_dir: PathBuf,
    /// Set after the host is built (the host's dependency map points back here).
    host: std::sync::OnceLock<std::sync::Weak<crate::ProviderHost>>,
}

impl StoreDependencyProvider {
    pub fn new(db: Arc<Db>, managed_dir: PathBuf) -> Self {
        Self {
            db,
            managed_dir,
            host: std::sync::OnceLock::new(),
        }
    }

    /// Wires the provider host so dependency wasm reads share the in-memory module cache
    /// (M-3).
    pub fn set_host(&self, host: std::sync::Weak<crate::ProviderHost>) {
        let _ = self.host.set(host);
    }

    fn slug(&self, plugin_key: &str) -> Result<String, String> {
        self.db
            .get_plugin(plugin_key)
            .map_err(|error| error.to_string())?
            .map(|plugin| plugin.slug)
            .ok_or_else(|| format!("plugin {plugin_key} is not installed"))
    }
}

impl DependencyProvider for StoreDependencyProvider {
    fn declared(&self, plugin_key: &str) -> Result<Vec<String>, String> {
        Ok(self
            .db
            .get_plugin(plugin_key)
            .map_err(|error| error.to_string())?
            .map(|plugin| plugin.dependencies)
            .unwrap_or_default())
    }

    fn installed(&self, id_or_key: &str) -> Result<Option<InstalledDependency>, String> {
        Ok(self
            .db
            .get_plugin(id_or_key)
            .map_err(|error| error.to_string())?
            .map(|plugin| InstalledDependency {
                id: plugin.id,
                plugin_key: plugin.plugin_key,
                slug: plugin.slug,
                status: plugin.status,
                hosts: plugin.hosts,
            }))
    }

    fn entry(
        &self,
        plugin_key: &str,
        local_name: &str,
        kind: EntryKind,
    ) -> Result<Option<Price>, String> {
        Ok(self
            .db
            .get_entry(plugin_key, kind, local_name)
            .map_err(|error| error.to_string())?
            .map(|entry| entry.price))
    }

    fn model(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
    ) -> Result<Option<Price>, String> {
        Ok(self
            .db
            .get_model(plugin_key, surface, declared_name)
            .map_err(|error| error.to_string())?
            .map(|model| model.price))
    }

    fn wasm(&self, plugin_key: &str) -> Result<Vec<u8>, String> {
        let slug = self.slug(plugin_key)?;
        let path = self
            .managed_dir
            .join("plugins")
            .join(slug)
            .join("module.wasm");
        if let Some(host) = self.host.get().and_then(std::sync::Weak::upgrade)
            && let Ok(module) = host.load_module(plugin_key, &path)
        {
            return Ok(module.bytes.clone());
        }
        std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))
    }

    fn data_dir(&self, plugin_key: &str) -> Result<PathBuf, String> {
        let slug = self.slug(plugin_key)?;
        Ok(atomic_router_provider_host::data_dir(
            &self.managed_dir,
            &slug,
        ))
    }
}

/// One resolved-but-not-yet-installed dependency (D148 install closure).
struct PendingDependency {
    /// The declared id of the top-level dependent that pulled this node (for
    /// `details.dependency` on failure).
    root: String,
    parsed: ParsedSource,
    bytes: Vec<u8>,
    descriptor: Value,
    key: String,
    slug: String,
    declared_deps: Vec<String>,
}

/// Registry verification targets for one install (D261): top-level sha256 + size.
struct RegistryVerify {
    plugin_id: String,
    version: String,
    sha256: String,
    size_bytes: Option<u64>,
}

/// Moves every file/directory under `from` into `to` (creating subdirectories, replacing
/// files with the same name; falls back to copy+remove across devices).
fn move_dir_contents(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            crate::create_private_dir(&target)?;
            move_dir_contents(&source, &target)?;
        } else if std::fs::rename(&source, &target).is_err() {
            std::fs::copy(&source, &target)?;
            std::fs::remove_file(&source)?;
        }
    }
    Ok(())
}

fn dependency_stage_error(declared_id: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(
        ErrorKind::InstallFailed,
        format!("dependency {declared_id}: {}", message.into()),
    )
    .with_details(json!({ "stage": "dependency", "dependency": declared_id }))
    .with_hint(format!(
        "install the dependency first or fix the dependent's release tag (admin_plugins_install \"{declared_id}\")"
    ))
    .with_docs(RouterError::DOCS_INSTALL)
}

impl Control {
    async fn resolve_dependency_source(
        &self,
        declared: &str,
        dependent: &ParsedSource,
        deadline: Instant,
    ) -> Result<String, String> {
        if naming::parse_github_id(declared).is_some() {
            return Ok(declared.to_string());
        }
        let (org, repo, asset) = naming::parse_github_key(declared)
            .ok_or_else(|| format!("invalid dependency id {declared:?}"))?;
        if let ParsedSource::Github {
            org: dep_org,
            repo: dep_repo,
            tag,
            ..
        } = dependent
            && dep_org == org
            && dep_repo == repo
            // D344: only a legacy repo-wide `vX.Y.Z` release carries every plugin's
            // asset. A per-plugin tag (`<id>-vX.Y.Z`) carries one plugin's asset, so a
            // dependency in the same repository resolves its own tag from the feed
            // instead of reusing the dependent's tag.
            && tag.starts_with('v')
        {
            return Ok(format!("github:{org}/{repo}:{tag}:{asset}"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let tag = github_latest_tag(org, repo, asset, remaining.max(Duration::from_millis(1)))
            .await
            .map_err(|error| {
                format!("could not resolve the latest release of {org}/{repo}: {error}")
            })?;
        Ok(format!("github:{org}/{repo}:{tag}:{asset}"))
    }

    /// Computes the dependency closure of a descriptor before anything is written (D148):
    /// fetches and describes every missing dependency recursively, checks the graph for
    /// cycles and returns the missing nodes in topological order (dependencies first).
    async fn collect_dependency_closure(
        &self,
        parsed: &ParsedSource,
        descriptor: &Value,
        deadline: Instant,
        expected_sha256: &HashMap<String, String>,
    ) -> Result<Vec<PendingDependency>, RouterError> {
        let installed: HashSet<String> = self
            .db
            .list_plugins()
            .map_err(store_internal)?
            .into_iter()
            .map(|plugin| plugin.plugin_key)
            .collect();
        let mut pending: Vec<PendingDependency> = Vec::new();
        let mut by_key: HashMap<String, usize> = HashMap::new();
        let mut queue: VecDeque<(String, String, ParsedSource)> = VecDeque::new();
        for declared in catalog::dependencies_from(descriptor) {
            queue.push_back((declared.clone(), declared, parsed.clone()));
        }
        while let Some((declared, root, dependent)) = queue.pop_front() {
            let Some(key) = dependency_plugin_key(&declared) else {
                continue;
            };
            if installed.contains(&key) || by_key.contains_key(&key) {
                continue;
            }
            if key.starts_with("local:") {
                let stem = key.strip_prefix("local:").unwrap_or(&key);
                return Err(RouterError::invalid_field(
                    "dependencies",
                    format!("missing local dependency {declared:?}; install it first"),
                )
                .with_hint(format!(
                    "install a .wasm whose file stem is \"{stem}\" (key local:{stem}) first"
                ))
                .with_example(format!("file:/abs/{stem}.wasm"))
                .with_docs(RouterError::DOCS_INSTALL));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(dependency_stage_error(
                    &root,
                    format!("install deadline passed before resolving {declared}"),
                ));
            }
            let source_id = self
                .resolve_dependency_source(&declared, &dependent, deadline)
                .await
                .map_err(|error| dependency_stage_error(&root, error))?;
            let dep_parsed = parse_source(&source_id)
                .map_err(|error| dependency_stage_error(&root, error.message))?;
            if !matches!(dep_parsed, ParsedSource::Github { .. }) {
                return Err(dependency_stage_error(
                    &root,
                    format!("dependency {declared} is not a GitHub plugin"),
                ));
            }
            let dep_key = dep_parsed.key().unwrap_or_default().to_string();
            if installed.contains(&dep_key) || by_key.contains_key(&dep_key) {
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (bytes, _source_ref, _version, _source) = self
                .fetch_plugin(&dep_parsed, remaining.max(Duration::from_millis(1)))
                .await
                .map_err(|error| dependency_stage_error(&root, error.message))?;
            if let Some(expected) = expected_sha256.get(&dep_key) {
                let got = naming::sha256_hex(&bytes);
                if &got != expected {
                    let tag = match &dep_parsed {
                        ParsedSource::Github { tag, .. } => tag.clone(),
                        _ => String::new(),
                    };
                    return Err(RouterError::install_failed_hint(
                        "verify",
                        format!(
                            "{dep_key} {tag} sha256 mismatch: expected {expected}, got {got} — the release asset changed after registry.json was published"
                        ),
                        "re-sync the registry with admin_registries_sync and reinstall",
                    )
                    .with_docs(RouterError::DOCS_INSTALL));
                }
            }
            let scratch = std::env::temp_dir().join(format!(
                "atomic-router-dep-{}-{}-{}",
                std::process::id(),
                now_ms(),
                by_key.len()
            ));
            std::fs::create_dir_all(&scratch)
                .map_err(|error| dependency_stage_error(&root, format!("scratch dir: {error}")))?;
            let described = self.host.describe(&dep_key, &bytes, &scratch, &[]).await;
            let _ = std::fs::remove_dir_all(&scratch);
            let descriptor_json = match described {
                Ok(DescribeResult::Descriptor(descriptor_json)) => descriptor_json,
                Ok(DescribeResult::Incompatible { contract, message }) => {
                    return Err(dependency_stage_error(
                        &root,
                        format!("incompatible dependency {dep_key}: {message} ({contract:?})"),
                    ));
                }
                Err(error) => {
                    return Err(dependency_stage_error(
                        &root,
                        format!("describe {dep_key}: {error}"),
                    ));
                }
            };
            if let Err(errors) =
                atomic_router_shared::validate::validate(&dep_key, &descriptor_json)
            {
                return Err(dependency_stage_error(
                    &root,
                    format!(
                        "invalid dependency descriptor {dep_key}: {}",
                        errors.messages().join("; ")
                    ),
                ));
            }
            let declared_deps = catalog::dependencies_from(&descriptor_json);
            let index = pending.len();
            by_key.insert(dep_key.clone(), index);
            for child in &declared_deps {
                queue.push_back((child.clone(), root.clone(), dep_parsed.clone()));
            }
            let slug = naming::slug(&dep_key);
            pending.push(PendingDependency {
                root,
                parsed: dep_parsed,
                bytes,
                descriptor: descriptor_json,
                key: dep_key,
                slug,
                declared_deps,
            });
        }
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let mut edges: Vec<(String, Vec<String>)> = self
            .db
            .list_plugins()
            .map_err(store_internal)?
            .into_iter()
            .map(|plugin| {
                (
                    plugin.plugin_key,
                    plugin
                        .dependencies
                        .iter()
                        .filter_map(|dependency| dependency_plugin_key(dependency))
                        .collect(),
                )
            })
            .collect();
        for node in &pending {
            let deps: Vec<String> = node
                .declared_deps
                .iter()
                .filter_map(|dependency| dependency_plugin_key(dependency))
                .collect();
            if let Some(entry) = edges.iter_mut().find(|(key, _)| key == &node.key) {
                entry.1 = deps;
            } else {
                edges.push((node.key.clone(), deps));
            }
        }
        if let Some(cycle) = atomic_router_shared::validate::dependency_cycle(&edges) {
            return Err(RouterError::invalid_descriptor(vec![format!(
                "dependency cycle: {}",
                cycle.join(" -> ")
            )]));
        }
        fn visit(
            key: &str,
            pending: &[PendingDependency],
            by_key: &HashMap<String, usize>,
            visited: &mut HashSet<String>,
            order: &mut Vec<usize>,
        ) {
            if !visited.insert(key.to_string()) {
                return;
            }
            let Some(&index) = by_key.get(key) else {
                return;
            };
            for dependency in &pending[index].declared_deps {
                if let Some(dep_key) = dependency_plugin_key(dependency) {
                    visit(&dep_key, pending, by_key, visited, order);
                }
            }
            order.push(index);
        }
        let mut order = Vec::new();
        let mut visited = HashSet::new();
        for node in &pending {
            visit(&node.key, &pending, &by_key, &mut visited, &mut order);
        }
        let mut slots: Vec<Option<PendingDependency>> = pending.into_iter().map(Some).collect();
        Ok(order
            .into_iter()
            .map(|index| slots[index].take().expect("each pending node once"))
            .collect())
    }

    /// Installs one resolved dependency as its own atomic install (fresh key, D148).
    async fn install_pending_locked(
        &self,
        node: PendingDependency,
        deadline: Instant,
    ) -> Result<(), RouterError> {
        let all = self.db.list_plugins().map_err(store_internal)?;
        if let Some(other) = all
            .iter()
            .find(|plugin| plugin.slug == node.slug && plugin.plugin_key != node.key)
        {
            return Err(RouterError::conflict_slug(other.slug.clone()));
        }
        let _plugin_guard = catalog::refresh::lock_plugin(&node.key).await;
        let now = now_ms();
        let (id, source_ref, version, source) = match &node.parsed {
            ParsedSource::Github { id, tag, .. } => (
                id.clone(),
                id.clone(),
                Some(tag.clone()),
                PluginSource::Github,
            ),
            ParsedSource::Local { .. }
            | ParsedSource::GithubLatest { .. }
            | ParsedSource::Registry { .. } => {
                return Err(dependency_stage_error(
                    &node.root,
                    "dependency source is not a GitHub plugin",
                ));
            }
        };
        let prepared = catalog::prepare(&self.db, &node.key, &node.descriptor, now)?;
        let hosts = hosts_from(&node.descriptor);
        let contract = node
            .descriptor
            .get("contract")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (descriptor_hash, descriptor_json_text) =
            catalog::descriptor_snapshot(&node.descriptor);
        let plugin = PluginRow {
            id,
            plugin_key: node.key.clone(),
            slug: node.slug.clone(),
            source,
            source_ref,
            version,
            sha256: naming::sha256_hex(&node.bytes),
            status: PluginStatus::Active,
            status_error: None,
            contract,
            hosts: hosts.clone(),
            installed_at: now,
            updated_at: now,
            described_at: now,
            dependencies: catalog::dependencies_from(&node.descriptor),
            catalog_ttl_s: catalog::catalog_ttl_s_from(&node.descriptor),
            synced_at: 0,
            sync_error: None,
            descriptor_hash,
            descriptor_json: Some(descriptor_json_text),
        };
        let plugin_dir = self.managed_dir.join("plugins").join(&node.slug);
        let data_dir = plugin_dir.join("data");
        let module_path = plugin_dir.join("module.wasm");
        let plugin_dir_existed = plugin_dir.exists();
        let cleanup = || {
            if !plugin_dir_existed {
                let _ = std::fs::remove_dir_all(&plugin_dir);
            }
        };
        if let Err(error) = crate::create_private_dir(&data_dir) {
            return Err(RouterError::install_failed(
                "dependency",
                format!("create {}: {error}", data_dir.display()),
            ));
        }
        if let Some(parent) = module_path.parent()
            && let Err(error) = crate::create_private_dir(parent)
        {
            cleanup();
            return Err(RouterError::install_failed(
                "dependency",
                format!("create plugin dir: {error}"),
            ));
        }
        if let Err(error) = crate::write_private_file(&module_path, &node.bytes) {
            cleanup();
            return Err(RouterError::install_failed(
                "dependency",
                format!("write module: {error}"),
            ));
        }
        let values = BTreeMap::new();
        if let Err(error) = self.db.apply_plugin_install(
            &plugin,
            &prepared.descriptors,
            &values,
            &prepared.models,
            &prepared.entries,
            &prepared.skills,
            now,
        ) {
            cleanup();
            let _ = std::fs::remove_file(&module_path);
            return Err(store_internal(error));
        }
        self.host.unload(&node.key);
        let remaining = deadline.saturating_duration_since(Instant::now());
        match self
            .host
            .install(&node.key, &node.bytes, &data_dir, &hosts, remaining)
            .await
        {
            Ok(()) => {
                crate::tighten_dir_tree(&data_dir);
                self.remember_install_oauth(&node.key, &node.descriptor)?;
                // M-5: dynamic dependency syncs in the background, not during install.
                if plugin.catalog_ttl_s > 0 {
                    let _ = self.db.set_plugin_synced(&node.key, 0);
                    self.wake_catalog_sync();
                }
                Ok(())
            }
            Err(error) => {
                let _ = self.db.delete_plugin(&node.key);
                let _ = std::fs::remove_file(&module_path);
                cleanup();
                self.host.unload(&node.key);
                Err(RouterError::install_failed("install", error.to_string()))
            }
        }
    }

    /// Resolves and installs every missing declared dependency of a descriptor before the
    /// dependent is written (caller holds the lifecycle lock; D148).
    pub(crate) async fn ensure_dependencies_locked(
        &self,
        parsed: &ParsedSource,
        descriptor: &Value,
        deadline: Instant,
        expected_sha256: &HashMap<String, String>,
    ) -> Result<(), RouterError> {
        let closure = self
            .collect_dependency_closure(parsed, descriptor, deadline, expected_sha256)
            .await?;
        for node in closure {
            let root = node.root.clone();
            if let Err(error) = self.install_pending_locked(node, deadline).await {
                if matches!(
                    error.kind,
                    ErrorKind::InvalidRequest | ErrorKind::InvalidDescriptor | ErrorKind::Conflict
                ) {
                    return Err(error);
                }
                return Err(dependency_stage_error(&root, error.message));
            }
        }
        Ok(())
    }

    /// Boot dependency repair (D148, data-shapes §2): ensures every active plugin's
    /// declared dependencies are installed; failures warn and leave the plugin active
    /// with the dependency listed as missing.
    pub async fn repair_dependencies(&self) {
        let plugins = match self.db.list_plugins() {
            Ok(plugins) => plugins,
            Err(error) => {
                tracing::warn!(error = %error, "boot dependency repair: list plugins failed");
                return;
            }
        };
        for plugin in plugins
            .iter()
            .filter(|plugin| plugin.status == PluginStatus::Active)
        {
            for declared in &plugin.dependencies {
                let Some(key) = dependency_plugin_key(declared) else {
                    continue;
                };
                if let Ok(Some(_)) = self.db.get_plugin(&key) {
                    continue;
                }
                if key.starts_with("local:") {
                    tracing::warn!(
                        plugin = %plugin.id,
                        dependency = %declared,
                        "boot dependency repair: missing local dependency"
                    );
                    continue;
                }
                let dependent = match parse_source(&plugin.source_ref) {
                    Ok(parsed) => parsed,
                    Err(_) => ParsedSource::Local {
                        key: plugin.plugin_key.clone(),
                        path: plugin.source_ref.clone(),
                    },
                };
                let deadline =
                    Instant::now() + Duration::from_millis(self.host.config().install_ms.max(1));
                let source_id = match self
                    .resolve_dependency_source(declared, &dependent, deadline)
                    .await
                {
                    Ok(source_id) => source_id,
                    Err(error) => {
                        tracing::warn!(
                            plugin = %plugin.id,
                            dependency = %declared,
                            error = %error,
                            "boot dependency repair: resolve failed"
                        );
                        continue;
                    }
                };
                if let Err(error) = self.install_source(&source_id, None).await {
                    tracing::warn!(
                        plugin = %plugin.id,
                        dependency = %declared,
                        error = %error,
                        "boot dependency repair: install failed"
                    );
                }
            }
        }
    }

    /// Boot self-heal (D199): for every active plugin whose `module.wasm` is missing
    /// (e.g. a database restored without `plugins/`), re-fetch the wasm from its recorded
    /// source id and reinstall it, keeping settings and operator prices. A failed
    /// fetch/reinstall marks the plugin `status = "error"` with `status_error` and logs a
    /// WARN; boot continues. Silent when every module is present.
    pub async fn heal_missing_modules(&self) {
        let plugins = match self.db.list_plugins() {
            Ok(plugins) => plugins,
            Err(error) => {
                tracing::warn!(error = %error, "boot module self-heal: list plugins failed");
                return;
            }
        };
        for plugin in plugins
            .into_iter()
            .filter(|plugin| plugin.status == PluginStatus::Active)
        {
            let module_path = self
                .managed_dir
                .join("plugins")
                .join(&plugin.slug)
                .join("module.wasm");
            if module_path.is_file() {
                continue;
            }
            let source = if plugin.source_ref.starts_with("github:") {
                plugin.source_ref.clone()
            } else if plugin.id.starts_with("github:") {
                plugin.id.clone()
            } else {
                plugin.source_ref.clone()
            };
            match self.install_source(&source, None).await {
                Ok(_) => {
                    tracing::info!(
                        plugin = %plugin.id,
                        source = %source,
                        "boot restored missing plugin module"
                    );
                }
                Err(error) => {
                    let message = format!(
                        "module.wasm is missing and reinstalling from {source} failed: {}",
                        error.message
                    );
                    let now = now_ms();
                    let mut updated = plugin.clone();
                    updated.status = PluginStatus::Error;
                    updated.status_error = Some(message.clone());
                    updated.updated_at = now;
                    if let Err(store_error) = self.db.upsert_plugin(&updated) {
                        tracing::warn!(
                            plugin = %plugin.id,
                            error = %store_error,
                            "boot module self-heal: store error"
                        );
                    }
                    tracing::warn!(
                        plugin = %plugin.id,
                        source = %source,
                        status_error = %message,
                        "boot plugin module is missing and reinstall failed; marked plugin error"
                    );
                }
            }
        }
    }

    async fn fetch_plugin(
        &self,
        parsed: &ParsedSource,
        budget: Duration,
    ) -> Result<(Vec<u8>, String, Option<String>, PluginSource), RouterError> {
        let deadline = Instant::now() + budget;
        match parsed {
            ParsedSource::Local { path, .. } => {
                // Local files are the client's own input: unreadable / oversized is a 400
                // (invalid_request, details.field = "source"), not an upstream 502 (D136).
                let bytes = match std::fs::read(path) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        let example_name = std::path::Path::new(path)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "plugin.wasm".to_string());
                        let error = match error.kind() {
                            std::io::ErrorKind::NotFound => {
                                let mut hint = "check the path exists on the machine running the router (in service mode that is not necessarily your shell's directory)".to_string();
                                if path.contains('%') {
                                    hint.push_str("; paths are literal, not percent-decoded — write spaces as spaces: `file:/abs/my plugin.wasm`");
                                }
                                source_error(
                                    format!("local plugin file not found: {path}"),
                                    hint,
                                    Some(&format!("file:/abs/{example_name}")),
                                )
                            }
                            std::io::ErrorKind::IsADirectory => {
                                let stem = std::path::Path::new(path)
                                    .file_stem()
                                    .map(|stem| stem.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "plugin".to_string());
                                source_error(
                                    format!(
                                        "local plugin path is a directory, not a .wasm file: {path}"
                                    ),
                                    "pass the .wasm file inside it",
                                    Some(&format!("file:{path}/{stem}.wasm")),
                                )
                            }
                            std::io::ErrorKind::PermissionDenied => source_error(
                                format!("cannot read local plugin file {path}: permission denied"),
                                "make the file readable by the user running atomic-router",
                                Some(&format!("file:/abs/{example_name}")),
                            ),
                            kind => source_error(
                                format!("cannot read local plugin file {path}: {kind:?}"),
                                "check the path and permissions",
                                Some(&format!("file:/abs/{example_name}")),
                            ),
                        };
                        return Err(error);
                    }
                };
                if bytes.len() as u64 > self.max_plugin_bytes {
                    return Err(RouterError::invalid_field_with(
                        "source",
                        format!(
                            "plugin is {} bytes, above max_plugin_bytes {}",
                            bytes.len(),
                            self.max_plugin_bytes
                        ),
                        "raise [limits] max_plugin_bytes in config.toml (default 67108864) or install a smaller module",
                        None,
                    )
                    .with_details(json!({
                        "bytes": bytes.len() as u64,
                        "limit": self.max_plugin_bytes,
                    }))
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                Ok((bytes, path.clone(), None, PluginSource::Local))
            }
            ParsedSource::Github {
                id,
                org,
                repo,
                tag,
                asset,
                ..
            } => {
                let url = format!(
                    "{}/{org}/{repo}/releases/download/{tag}/{asset}",
                    github_base_url()
                );
                let remaining = deadline.saturating_duration_since(Instant::now());
                let response = github_fetch(&url, remaining, self.max_plugin_bytes as usize)
                    .await
                    .map_err(|error| {
                        RouterError::install_failed_hint(
                            "fetch",
                            format!("could not download {url}: {error}"),
                            "check the router's network connection to github.com, or raise [timeouts] install_ms",
                        )
                        .with_details(json!({ "url": url }))
                        .with_docs(RouterError::DOCS_INSTALL)
                    })?;
                if !(200..300).contains(&response.status) {
                    return Err(self
                        .github_fetch_status_error(
                            &url,
                            response.status,
                            org,
                            repo,
                            tag,
                            asset,
                            deadline,
                        )
                        .await);
                }
                let bytes = response.body;
                if bytes.len() as u64 > self.max_plugin_bytes {
                    return Err(RouterError::install_failed_hint(
                        "fetch",
                        format!(
                            "plugin is {} bytes, above max_plugin_bytes {}",
                            bytes.len(),
                            self.max_plugin_bytes
                        ),
                        "raise [limits] max_plugin_bytes in config.toml (default 67108864) or install a smaller module",
                    )
                    .with_details(json!({
                        "url": url,
                        "bytes": bytes.len() as u64,
                        "limit": self.max_plugin_bytes,
                    }))
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                Ok((bytes, id.clone(), Some(tag.clone()), PluginSource::Github))
            }
            ParsedSource::GithubLatest { .. } => Err(RouterError::new(
                ErrorKind::Internal,
                "latest source must be pinned before fetch",
            )),
            ParsedSource::Registry { .. } => Err(RouterError::new(
                ErrorKind::Internal,
                "registry source must be resolved before fetch",
            )),
        }
    }

    /// Actionable `install_failed {stage:"fetch"}` for a non-2xx GitHub asset response
    /// (D264): 404 names the tag/asset and hints the latest release + token; 401/403 hints
    /// the token; other statuses say GitHub may be unavailable.
    #[allow(clippy::too_many_arguments)]
    async fn github_fetch_status_error(
        &self,
        url: &str,
        status: u16,
        org: &str,
        repo: &str,
        tag: &str,
        asset: &str,
        deadline: Instant,
    ) -> RouterError {
        if status == 404 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let latest = if remaining.is_zero() {
                None
            } else {
                github_latest_tag(org, repo, asset, remaining).await.ok()
            };
            let (clause, example) = match latest {
                Some(latest) if latest != tag => {
                    let clause = if format!("v{tag}") == latest {
                        format!(" (the latest release is {latest} — did you mean {latest}?)")
                    } else {
                        format!(
                            " (the latest release is {latest}; tag names are exact — e.g. {latest})"
                        )
                    };
                    let example = format!(
                        "{}/{org}/{repo}/releases/download/{latest}/{asset}",
                        github_base_url()
                    );
                    (clause, Some(example))
                }
                _ => (String::new(), None),
            };
            let hint = format!(
                "check the tag and asset name{clause}; for a private repository set ATOMIC_ROUTER_GITHUB_TOKEN on the router process"
            );
            let error = RouterError::install_failed_hint(
                "fetch",
                format!(
                    "GitHub returned 404 for {url}: no release asset at tag \"{tag}\" named \"{asset}\""
                ),
                hint,
            )
            .with_details(json!({
                "status": 404,
                "url": url,
                "tag": tag,
                "asset": asset,
            }))
            .with_docs(RouterError::DOCS_INSTALL);
            return match example {
                Some(example) => error.with_example(example),
                None => error,
            };
        }
        let hint = if matches!(status, 401 | 403) {
            if github_token().is_some() {
                "token rejected or rate-limited — check ATOMIC_ROUTER_GITHUB_TOKEN".to_string()
            } else {
                "set ATOMIC_ROUTER_GITHUB_TOKEN for private repositories".to_string()
            }
        } else {
            "GitHub may be unavailable — retry in a moment".to_string()
        };
        RouterError::install_failed_hint(
            "fetch",
            format!("GitHub returned {status} for {url}"),
            hint,
        )
        .with_details(json!({ "status": status, "url": url }))
        .with_docs(RouterError::DOCS_INSTALL)
    }
}

impl Control {
    #[admin_op(mcp = "admin_plugins_list", method = "GET", path = "/plugins")]
    /// Lists installed plugins ordered by plugin_key ascending.
    async fn plugins_list(&self, _args: PluginsListArgs) -> Result<Value, RouterError> {
        let plugins = self.db.list_plugins().map_err(store_internal)?;
        let mut missing = missing_settings_by_plugin(&self.db);
        let (mut models, mut entries) = catalog_counts_by_plugin(&self.db);
        let updates: HashMap<String, atomic_router_store::plugin_updates::PluginUpdateRow> = self
            .db
            .all_plugin_updates()
            .map_err(store_internal)?
            .into_iter()
            .map(|row| (row.plugin_key.clone(), row))
            .collect();
        Ok(json!({
            "items": plugins
                .iter()
                .map(|plugin| plugin_json(
                    &self.managed_dir,
                    plugin,
                    &plugins,
                    missing.remove(&plugin.plugin_key).unwrap_or_default(),
                    models.remove(&plugin.plugin_key).unwrap_or(0),
                    entries.remove(&plugin.plugin_key).unwrap_or(0),
                    updates
                        .get(&plugin.plugin_key)
                        .map(|row| crate::plugin_updates::plugin_update_json(row, plugin)),
                ))
                .collect::<Vec<_>>(),
        }))
    }

    #[admin_op(
        mcp = "admin_plugins_get",
        method = "GET",
        path = "/plugins/{plugin_id}"
    )]
    /// Returns one plugin with its descriptor view and setting descriptors.
    async fn plugins_get(&self, args: PluginGetArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let mode = match args.descriptor.as_deref() {
            None | Some("full") => catalog::DescriptorMode::Full,
            Some("summary") => catalog::DescriptorMode::Summary,
            Some("none") => catalog::DescriptorMode::None,
            Some(other) => {
                return Err(RouterError::invalid_field(
                    "descriptor",
                    format!("must be full, summary or none, got {other:?}"),
                ));
            }
        };
        let descriptor = if plugin.status == PluginStatus::Incompatible {
            Value::Null
        } else {
            catalog::descriptor_json(&self.db, &plugin, mode)
                .map_err(store_internal)?
                .unwrap_or(Value::Null)
        };
        let settings: Vec<Value> = self
            .db
            .list_setting_descriptors(&plugin.plugin_key)
            .map_err(store_internal)?
            .iter()
            .map(setting_desc_json)
            .collect();
        Ok(json!({
            "plugin": plugin_json_single(&self.db, &self.managed_dir, &plugin),
            "descriptor": descriptor,
            "settings": settings,
        }))
    }

    #[admin_op(mcp = "admin_plugins_install", method = "POST", path = "/plugins")]
    /// Installs a plugin from a GitHub release asset URL, `file:/abs/path.wasm`,
    /// `registry:<plugin-id>`, or the `github:` / absolute-path aliases; optional body
    /// `replace` migrates an existing install (keeping settings and operator prices).
    async fn plugins_install(&self, args: PluginsInstallArgs) -> Result<Value, RouterError> {
        self.install_source_with_replace(&args.source, args.settings, args.replace)
            .await
    }

    /// Installs a plugin by source (see [`Self::install_source_with_replace`]); the shared
    /// implementation of `admin_plugins_install` and boot/update installs.
    pub async fn install_source(
        &self,
        source: &str,
        settings: Option<BTreeMap<String, String>>,
    ) -> Result<Value, RouterError> {
        self.install_source_with_replace(source, settings, None)
            .await
    }

    /// [`Self::install_source`] with the optional cross-key `replace` target.
    pub async fn install_source_with_replace(
        &self,
        source: &str,
        settings: Option<BTreeMap<String, String>>,
        replace: Option<String>,
    ) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        self.install_source_locked(source, settings, replace).await
    }

    /// [`Self::install_source`] body for callers that already hold the lifecycle lock.
    async fn install_source_locked(
        &self,
        source: &str,
        settings: Option<BTreeMap<String, String>>,
        replace: Option<String>,
    ) -> Result<Value, RouterError> {
        let now = now_ms();
        let deadline = Instant::now() + Duration::from_millis(self.host.config().install_ms);
        let parsed = parse_source(source)?;
        let parsed = resolve_latest_source(parsed, deadline).await?;
        let mut registry_id: Option<String> = None;
        let mut registry_index_keys: Option<HashSet<String>> = None;
        let mut expected_sha256: HashMap<String, String> = HashMap::new();
        let mut verify: Option<RegistryVerify> = None;
        let mut idempotent: Option<PluginRow> = None;
        let parsed = match parsed {
            ParsedSource::Registry {
                registry,
                plugin_id,
            } => {
                let (row, index, entry) =
                    self.resolve_registry_plugin(registry, &plugin_id).await?;
                // Gate 1: exact provider contract.
                let host_contract = crate::registries::host_contract_version();
                if entry.contract != host_contract {
                    return Err(RouterError::new(
                        ErrorKind::Conflict,
                        format!(
                            "plugin {} {} targets provider contract {}; this router supports {} — update atomic-router",
                            entry.id, entry.version, entry.contract, host_contract
                        ),
                    )
                    .with_details(json!({
                        "reason": "contract_incompatible",
                        "plugin": entry.id,
                        "registry": row.id,
                        "contract": entry.contract,
                        "host_contract": host_contract,
                    }))
                    .with_hint(format!(
                        "install a plugin release built for contract {host_contract} or update atomic-router"
                    ))
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                // Gate 2: minimum router version.
                if let Some(min) = &entry.min_router_version
                    && let (Ok(required), Ok(current)) = (
                        semver::Version::parse(min),
                        semver::Version::parse(env!("CARGO_PKG_VERSION")),
                    )
                    && current < required
                {
                    return Err(RouterError::new(
                        ErrorKind::Conflict,
                        format!(
                            "plugin {} {} requires atomic-router >= {min} (running {})",
                            entry.id,
                            entry.version,
                            env!("CARGO_PKG_VERSION")
                        ),
                    )
                    .with_details(json!({
                        "reason": "router_version_too_old",
                        "plugin": entry.id,
                        "registry": row.id,
                        "required": min,
                        "current": env!("CARGO_PKG_VERSION"),
                    }))
                    .with_hint(format!("update atomic-router to {min} or newer and retry"))
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                let (owner, repo) = row
                    .repo
                    .split_once('/')
                    .map(|(owner, repo)| (owner.to_string(), repo.to_string()))
                    .ok_or_else(|| {
                        RouterError::new(
                            ErrorKind::Internal,
                            format!("registry {} has an invalid repo", row.id),
                        )
                    })?;
                let derived =
                    github_source(owner, repo, entry.version.clone(), entry.asset.clone());
                let derived_key = derived.key().unwrap_or_default().to_string();
                // Same key + same sha256: idempotent, nothing to download (validated
                // after the `replace` target checks).
                if let Some(existing) = self.db.get_plugin(&derived_key).map_err(store_internal)?
                    && existing.sha256 == entry.sha256
                {
                    idempotent = Some(existing);
                }
                // S3: pin every index entry (any version) by dependency key, and keep
                // the index id set so the installed descriptor's dependencies must all
                // resolve from it.
                let mut index_keys = HashSet::new();
                for candidate in &index.plugins {
                    let dep_key = format!("github:{}:{}", row.repo, candidate.asset);
                    index_keys.insert(dep_key.clone());
                    expected_sha256.insert(dep_key, candidate.sha256.clone());
                }
                registry_index_keys = Some(index_keys);
                verify = Some(RegistryVerify {
                    plugin_id: entry.id.clone(),
                    version: entry.version.clone(),
                    sha256: entry.sha256.clone(),
                    size_bytes: entry.size_bytes,
                });
                registry_id = Some(row.id.clone());
                derived
            }
            other => other,
        };
        let key = parsed
            .key()
            .ok_or_else(|| RouterError::new(ErrorKind::Internal, "unresolved plugin source"))?
            .to_string();
        let slug = naming::slug(&key);
        let replace_target: Option<PluginRow> = match &replace {
            Some(reference) => {
                let target = self.resolve_plugin_ref(reference)?;
                if target.plugin_key == key {
                    return Err(RouterError::invalid_field(
                        "replace",
                        format!("replace target {} is the plugin being installed", target.id),
                    )
                    .with_hint("pass the plugin being replaced, not the one being installed")
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                if naming::short_plugin_name(&target.plugin_key) != naming::short_plugin_name(&key)
                {
                    return Err(RouterError::invalid_field(
                        "replace",
                        format!(
                            "replace target {} is incompatible — remove it instead",
                            target.id
                        ),
                    )
                    .with_hint(
                        "pass a plugin with the same short name, or remove the target separately",
                    )
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                Some(target)
            }
            None => None,
        };
        if let Some(mut existing) = idempotent {
            if let Some(old) = &replace_target {
                self.replace_plugin_locked(old, &existing, now)?;
                existing = self
                    .db
                    .get_plugin(&key)
                    .map_err(store_internal)?
                    .unwrap_or(existing);
            }
            return Ok(plugin_json_single(&self.db, &self.managed_dir, &existing));
        }
        // M-2: serialize with lazy refresh / background sync for this plugin key.
        let _plugin_guard = catalog::refresh::lock_plugin(&key).await;
        let all = self.db.list_plugins().map_err(store_internal)?;
        if let Some(other) = all
            .iter()
            .find(|plugin| plugin.slug == slug && plugin.plugin_key != key)
        {
            return Err(RouterError::conflict_slug(other.slug.clone()));
        }
        let previous = all.iter().find(|plugin| plugin.plugin_key == key).cloned();
        let previous_state = if previous.is_some() {
            self.db.snapshot_plugin(&key).map_err(store_internal)?
        } else {
            None
        };
        let (bytes, source_ref, version, source) = self
            .fetch_plugin(
                &parsed,
                Duration::from_millis(self.host.config().install_ms),
            )
            .await?;
        let sha256 = naming::sha256_hex(&bytes);
        if let Some(verify) = &verify {
            if sha256 != verify.sha256 {
                return Err(RouterError::install_failed_hint(
                    "verify",
                    format!(
                        "{} {} sha256 mismatch: expected {}, got {} — the release asset changed after registry.json was published",
                        verify.plugin_id, verify.version, verify.sha256, sha256
                    ),
                    "re-sync the registry with admin_registries_sync and reinstall; publish a new version tag if the asset was replaced",
                )
                .with_docs(RouterError::DOCS_INSTALL));
            }
            if let Some(size) = verify.size_bytes
                && bytes.len() as u64 != size
            {
                return Err(RouterError::install_failed_hint(
                    "verify",
                    format!(
                        "{} {} is {} bytes, registry.json says {size}",
                        verify.plugin_id,
                        verify.version,
                        bytes.len()
                    ),
                    "re-sync the registry with admin_registries_sync and retry",
                )
                .with_docs(RouterError::DOCS_INSTALL));
            }
        }

        let plugin_dir = self.managed_dir.join("plugins").join(&slug);
        let data_dir = plugin_dir.join("data");
        let module_path = plugin_dir.join("module.wasm");
        let plugin_dir_existed = plugin_dir.exists();
        let data_existed = data_dir.exists();
        if let Err(error) = crate::create_private_dir(&data_dir) {
            return Err(RouterError::install_failed(
                "fetch",
                format!("create {}: {error}", data_dir.display()),
            ));
        }
        // A failed fresh install removes everything it created: the whole
        // `plugins/<slug>/` directory, not just `data/` (D136).
        let cleanup_new_data = |_: bool| {
            if !plugin_dir_existed {
                let _ = std::fs::remove_dir_all(&plugin_dir);
            } else if !data_existed {
                let _ = std::fs::remove_dir_all(&data_dir);
            }
        };

        let prev_hosts = previous
            .as_ref()
            .map(|plugin| plugin.hosts.clone())
            .unwrap_or_default();
        let describe = self
            .host
            .describe(&key, &bytes, &data_dir, &prev_hosts)
            .await;
        match describe {
            Err(error) => {
                cleanup_new_data(data_existed);
                if let ParsedSource::Local { path, .. } = &parsed {
                    return Err(source_error(
                        format!("local plugin {path} is not a valid wasm component: {error}"),
                        "make sure it is a wasm32-wasip2 component built for the provider contract (cargo build --release --target wasm32-wasip2)",
                        Some(SOURCE_EXAMPLE_FILE),
                    ));
                }
                let stage = if matches!(error, HostError::NotComponent(_)) {
                    "fetch"
                } else {
                    "describe"
                };
                let contract = crate::registries::host_contract_version();
                let tag = match &parsed {
                    ParsedSource::Github { tag, .. } => tag.clone(),
                    _ => "unknown".to_string(),
                };
                Err(RouterError::install_failed_hint(
                    stage,
                    format!("describe failed for {key}: {error}"),
                    format!(
                        "the asset may not be a wasm32-wasip2 provider component built for contract {contract}; check the release notes of {tag}"
                    ),
                )
                .with_docs(RouterError::DOCS_INSTALL))
            }
            Ok(DescribeResult::Incompatible { contract, message }) => {
                if let Some(parent) = module_path.parent() {
                    let _ = crate::create_private_dir(parent);
                }
                crate::write_private_file(&module_path, &bytes).map_err(|error| {
                    RouterError::install_failed_hint(
                        "fetch",
                        format!("write module: {error}"),
                        "check free space and permissions on <managed_dir>/plugins",
                    )
                    .with_docs(RouterError::DOCS_INSTALL)
                })?;
                if !data_existed {
                    let _ = std::fs::remove_dir_all(&data_dir);
                }
                let plugin = PluginRow {
                    id: parsed.id(),
                    plugin_key: key.clone(),
                    slug: slug.clone(),
                    source,
                    source_ref,
                    version,
                    sha256,
                    status: PluginStatus::Incompatible,
                    status_error: Some(message),
                    contract,
                    hosts: vec![],
                    installed_at: previous.as_ref().map(|p| p.installed_at).unwrap_or(now),
                    updated_at: now,
                    described_at: 0,
                    dependencies: vec![],
                    catalog_ttl_s: 0,
                    synced_at: 0,
                    sync_error: None,
                    descriptor_hash: String::new(),
                    descriptor_json: None,
                };
                self.db
                    .apply_plugin_incompatible(&plugin)
                    .map_err(store_internal)?;
                if let Some(registry_id) = &registry_id {
                    let _ = self.db.set_plugin_registry_id(&key, Some(registry_id));
                }
                Ok(plugin_json_single(&self.db, &self.managed_dir, &plugin))
            }
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
                if let Some(index_keys) = &registry_index_keys {
                    for declared in catalog::dependencies_from(&descriptor_json) {
                        let Some(dep_key) =
                            atomic_router_shared::validate::dependency_plugin_key(&declared)
                        else {
                            continue;
                        };
                        if !index_keys.contains(&dep_key) {
                            cleanup_new_data(data_existed);
                            return Err(RouterError::install_failed_hint(
                                "dependency",
                                format!(
                                    "dependency {declared} is not in registry.json — every dependency must be an index entry with its sha256"
                                ),
                                "publish the dependency in the same registry index (registry-gen) and re-sync",
                            )
                            .with_details(json!({
                                "stage": "dependency",
                                "dependency": declared,
                            }))
                            .with_docs(RouterError::DOCS_INSTALL));
                        }
                    }
                }
                if let Err(error) = self
                    .ensure_dependencies_locked(
                        &parsed,
                        &descriptor_json,
                        deadline,
                        &expected_sha256,
                    )
                    .await
                {
                    cleanup_new_data(data_existed);
                    return Err(error);
                }
                let prepared = match catalog::prepare(&self.db, &key, &descriptor_json, now) {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        cleanup_new_data(data_existed);
                        return Err(error);
                    }
                };
                let plugin_id = parsed.id();
                let declared: Vec<String> = prepared
                    .descriptors
                    .iter()
                    .map(|descriptor| descriptor.name.clone())
                    .collect();
                let mut values = BTreeMap::new();
                for (name, value) in settings.unwrap_or_default() {
                    let Some(descriptor) = prepared.descriptors.iter().find(|d| d.name == name)
                    else {
                        cleanup_new_data(data_existed);
                        let hint = if declared.is_empty() {
                            "this plugin declares no settings".to_string()
                        } else {
                            format!("declared settings: {}", declared.join(", "))
                        };
                        return Err(RouterError::invalid_field(
                            &name,
                            format!("plugin {plugin_id} has no setting named \"{name}\""),
                        )
                        .with_hint(hint)
                        .with_docs(RouterError::DOCS_USAGE));
                    };
                    if let Err(expectation) = validate_setting_value(descriptor.kind, &value) {
                        cleanup_new_data(data_existed);
                        return Err(RouterError::invalid_field(
                            &name,
                            format!("setting \"{name}\" expects {expectation}, got {value:?}"),
                        )
                        .with_hint(format!("fix the value or omit \"{name}\" from settings"))
                        .with_docs(RouterError::DOCS_USAGE));
                    }
                    values.insert(name, value);
                }
                let hosts = hosts_from(&descriptor_json);
                let contract = descriptor_json
                    .get("contract")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let (descriptor_hash, descriptor_json_text) =
                    catalog::descriptor_snapshot(&descriptor_json);
                let plugin = PluginRow {
                    id: plugin_id,
                    plugin_key: key.clone(),
                    slug: slug.clone(),
                    source,
                    source_ref,
                    version,
                    sha256: sha256.clone(),
                    status: PluginStatus::Active,
                    status_error: None,
                    contract,
                    hosts: hosts.clone(),
                    installed_at: previous.as_ref().map(|p| p.installed_at).unwrap_or(now),
                    updated_at: now,
                    described_at: now,
                    dependencies: catalog::dependencies_from(&descriptor_json),
                    catalog_ttl_s: catalog::catalog_ttl_s_from(&descriptor_json),
                    synced_at: previous.as_ref().map(|p| p.synced_at).unwrap_or(0),
                    sync_error: None,
                    descriptor_hash,
                    descriptor_json: Some(descriptor_json_text),
                };
                let previous_module = if previous.is_some() {
                    std::fs::read(&module_path).ok()
                } else {
                    None
                };
                if let Some(parent) = module_path.parent() {
                    crate::create_private_dir(parent).map_err(|error| {
                        RouterError::install_failed_hint(
                            "fetch",
                            format!("create plugin dir: {error}"),
                            "check permissions and free space on <managed_dir>/plugins",
                        )
                        .with_docs(RouterError::DOCS_INSTALL)
                    })?;
                }
                if let Err(error) = crate::write_private_file(&module_path, &bytes) {
                    cleanup_new_data(data_existed);
                    return Err(RouterError::install_failed_hint(
                        "fetch",
                        format!("write module: {error}"),
                        "check free space and permissions on <managed_dir>/plugins",
                    )
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                if let Err(error) = self.db.apply_plugin_install(
                    &plugin,
                    &prepared.descriptors,
                    &values,
                    &prepared.models,
                    &prepared.entries,
                    &prepared.skills,
                    now,
                ) {
                    cleanup_new_data(data_existed);
                    match &previous_module {
                        Some(bytes) => {
                            let _ = crate::write_private_file(&module_path, bytes);
                        }
                        None => {
                            let _ = std::fs::remove_file(&module_path);
                        }
                    }
                    self.host.unload(&key);
                    return Err(store_internal(error));
                }
                self.host.unload(&key);
                let remaining = deadline.saturating_duration_since(Instant::now());
                match self
                    .host
                    .install(&key, &bytes, &data_dir, &hosts, remaining)
                    .await
                {
                    Ok(()) => {
                        crate::tighten_dir_tree(&data_dir);
                        if let Some(registry_id) = &registry_id {
                            let _ = self.db.set_plugin_registry_id(&key, Some(registry_id));
                        }
                        // M-5: don't block install on `sync()`; mark the dynamic plugin due
                        // (`synced_at = 0`) and wake the background catalog sync loop.
                        if plugin.catalog_ttl_s > 0 {
                            let _ = self.db.set_plugin_synced(&key, 0);
                            self.wake_catalog_sync();
                        }
                        self.remember_install_oauth(&key, &descriptor_json)?;
                        let current = self
                            .db
                            .get_plugin(&key)
                            .map_err(store_internal)?
                            .unwrap_or(plugin);
                        if let Some(old) = &replace_target {
                            if let Err(error) = self.replace_plugin_locked(old, &current, now) {
                                let _ = self.remove_plugin_rows(&current);
                                return Err(error);
                            }
                            let current = self
                                .db
                                .get_plugin(&key)
                                .map_err(store_internal)?
                                .unwrap_or(current);
                            return Ok(plugin_json_single(&self.db, &self.managed_dir, &current));
                        }
                        Ok(plugin_json_single(&self.db, &self.managed_dir, &current))
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if let Some(state) = &previous_state {
                            let _ = self.db.restore_plugin(state);
                            match &previous_module {
                                Some(bytes) => {
                                    let _ = crate::write_private_file(&module_path, bytes);
                                }
                                None => {
                                    let _ = std::fs::remove_file(&module_path);
                                }
                            }
                        } else {
                            let _ = self.db.delete_plugin(&key);
                            let _ = std::fs::remove_file(&module_path);
                            cleanup_new_data(data_existed);
                        }
                        self.host.unload(&key);
                        Err(RouterError::install_failed_hint(
                            "install",
                            format!("install hook failed for {key}: {message}"),
                            "check the plugin's settings/upstream (reinstall with the settings map, e.g. {\"upstream_url\": \"…\"}) and retry",
                        )
                        .with_docs(RouterError::DOCS_INSTALL))
                    }
                }
            }
        }
    }

    /// Cross-key `replace` (D261): copies operator settings and prices from `old` to `new`,
    /// moves the `/data` directory and removes the old row and module directory.
    fn replace_plugin_locked(
        &self,
        old: &PluginRow,
        new: &PluginRow,
        now: i64,
    ) -> Result<(), RouterError> {
        self.db
            .migrate_plugin_operator_state(&old.plugin_key, &new.plugin_key, now)
            .map_err(store_internal)?;
        let old_dir = self.managed_dir.join("plugins").join(&old.slug);
        let new_dir = self.managed_dir.join("plugins").join(&new.slug);
        let old_data = old_dir.join("data");
        let new_data = new_dir.join("data");
        if old_data.is_dir() {
            crate::create_private_dir(&new_data).map_err(|error| {
                RouterError::new(ErrorKind::Internal, format!("create data dir: {error}"))
            })?;
            move_dir_contents(&old_data, &new_data).map_err(|error| {
                RouterError::new(
                    ErrorKind::Internal,
                    format!(
                        "move {} to {}: {error}",
                        old_data.display(),
                        new_data.display()
                    ),
                )
            })?;
        }
        self.remove_plugin_rows(old)?;
        Ok(())
    }

    /// Deletes one plugin row, unloads its host module and removes its directory.
    fn remove_plugin_rows(&self, plugin: &PluginRow) -> Result<(), RouterError> {
        self.db
            .delete_plugin(&plugin.plugin_key)
            .map_err(store_internal)?;
        self.host.unload(&plugin.plugin_key);
        let dir = self.managed_dir.join("plugins").join(&plugin.slug);
        if let Err(error) = std::fs::remove_dir_all(&dir)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(RouterError::new(
                ErrorKind::Internal,
                format!("remove {}: {error}", dir.display()),
            ));
        }
        Ok(())
    }

    #[admin_op(
        mcp = "admin_plugins_remove",
        method = "DELETE",
        path = "/plugins/{plugin_id}"
    )]
    /// Removes a plugin: record, catalog rows, module and data directory; installed
    /// dependents require force=true (D148).
    async fn plugins_remove(&self, args: PluginRemoveArgs) -> Result<Value, RouterError> {
        self.remove_plugin(&args.plugin_id, args.force.unwrap_or(false))
            .await
    }

    /// Removes one plugin by exact `plugins.id`/`plugins.plugin_key` or a unique short
    /// reference (D203, D245); 409 `conflict` with `details.dependents` unless `force` is
    /// true (D148).
    pub async fn remove_plugin(&self, plugin_id: &str, force: bool) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        let plugin = self.resolve_plugin_ref(plugin_id)?;
        let _plugin_guard = catalog::refresh::lock_plugin(&plugin.plugin_key).await;
        if !force {
            let dependents: Vec<String> = self
                .db
                .list_plugins()
                .map_err(store_internal)?
                .into_iter()
                .filter(|other| {
                    other.plugin_key != plugin.plugin_key
                        && other.dependencies.iter().any(|dependency| {
                            dependency_plugin_key(dependency).as_deref()
                                == Some(plugin.plugin_key.as_str())
                        })
                })
                .map(|other| other.id)
                .collect();
            if !dependents.is_empty() {
                let list = dependents.join(", ");
                return Err(RouterError::new(
                    ErrorKind::Conflict,
                    format!(
                        "plugin {} is required by installed dependents: {list}",
                        plugin.id
                    ),
                )
                .with_details(json!({ "dependents": dependents }))
                .with_hint(format!(
                    "remove {list} first, or re-run with force=true (admin_plugins_remove ?force=true, MCP force: true)"
                )));
            }
        }
        self.remove_plugin_rows(&plugin)?;
        Ok(json!({ "removed": true }))
    }

    #[admin_op(
        mcp = "admin_plugins_refresh",
        method = "POST",
        path = "/plugins/{plugin_id}/refresh"
    )]
    /// Re-describes a plugin and rebuilds its catalog (dynamic plugins sync first).
    async fn plugins_refresh(&self, args: PluginIdArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        self.refresh_plugin(&plugin.plugin_key).await
    }

    /// Re-describes one plugin by `plugins.id` or `plugins.plugin_key`: admin refresh
    /// (`describe` → for `catalog_ttl_s > 0` `sync()` → `describe`, D147).
    pub async fn refresh_plugin(&self, plugin_id: &str) -> Result<Value, RouterError> {
        self.refresh_plugin_inner(plugin_id, true).await
    }

    /// Describes one plugin from its snapshot only (boot path, no `sync()`, D147).
    pub async fn describe_plugin(&self, plugin_id: &str) -> Result<Value, RouterError> {
        self.refresh_plugin_inner(plugin_id, false).await
    }
    /// True when the persisted descriptor snapshot is trusted for this plugin: active,
    /// contract equals the host contract, `descriptor_json` parses and its canonical hash
    /// matches `descriptor_hash`, and the module file bytes hash to `plugin.sha256` (D268).
    pub fn snapshot_valid(&self, plugin: &PluginRow) -> bool {
        if plugin.status != PluginStatus::Active {
            return false;
        }
        if plugin.contract != atomic_router_provider_host::bindings::CONTRACT
            || plugin.descriptor_hash.is_empty()
        {
            return false;
        }
        let Some(json) = plugin.descriptor_json.as_deref() else {
            return false;
        };
        // D298: hash-only check — `descriptor_hash` is the sha256 of the canonical JSON
        // bytes stored in `descriptor_json`, so a matching hash proves the snapshot
        // without re-parsing the (up to 64 MiB) JSON on every 300 s sweep.
        if naming::sha256_hex(json.as_bytes()) != plugin.descriptor_hash {
            return false;
        }
        let module_path = self
            .managed_dir
            .join("plugins")
            .join(&plugin.slug)
            .join("module.wasm");
        let Ok(bytes) = std::fs::read(&module_path) else {
            return false;
        };
        naming::sha256_hex(&bytes) == plugin.sha256
    }

    /// Active plugins whose persisted descriptor snapshot is missing or stale (module
    /// changed, contract bumped, corrupted snapshot): candidates for the background sweep.
    pub fn plugins_needing_describe(&self) -> Vec<PluginRow> {
        self.db
            .list_plugins()
            .unwrap_or_default()
            .into_iter()
            .filter(|plugin| plugin.status == PluginStatus::Active && !self.snapshot_valid(plugin))
            .collect()
    }

    /// Restores a plugin's catalog from its persisted descriptor snapshot without compiling
    /// wasm (boot fast path, D268); `apply_descriptor` skips the catalog write when nothing
    /// changed. Returns the updated row, or `None` when the snapshot is unusable.
    pub fn restore_from_snapshot(
        &self,
        plugin: &PluginRow,
    ) -> Option<Result<PluginRow, RouterError>> {
        let json = plugin.descriptor_json.as_deref()?;
        let descriptor: Value = serde_json::from_str(json).ok()?;
        let now = now_ms();
        Some(catalog::apply_descriptor(
            &self.db,
            plugin,
            &descriptor,
            &plugin.sha256,
            now,
            plugin.synced_at,
            plugin.sync_error.clone(),
        ))
    }

    /// One background descriptor sweep pass (D268): describe every active plugin whose
    /// snapshot is missing/stale, at most `concurrency` concurrent describes, per-plugin
    /// locks only. Failures mark `status = error` exactly as a boot describe would.
    pub async fn sweep_describe(&self, concurrency: usize) {
        let plugins = self.plugins_needing_describe();
        if plugins.is_empty() {
            return;
        }
        tracing::info!(
            plugins = plugins.len(),
            concurrency = concurrency.max(1),
            "descriptor sweep"
        );
        futures_util::stream::iter(plugins)
            .for_each_concurrent(concurrency.max(1), |plugin| async move {
                match self.describe_plugin(&plugin.id).await {
                    Err(error) => {
                        tracing::warn!(plugin = %plugin.id, error = %error, "descriptor sweep failed");
                    }
                    Ok(value) if value["status"] == "error" => {
                        tracing::warn!(
                            plugin = %plugin.id,
                            status_error = value["status_error"].as_str().unwrap_or_default(),
                            "descriptor sweep failed"
                        );
                    }
                    Ok(_) => {}
                }
            })
            .await;
    }

    async fn refresh_plugin_inner(
        &self,
        plugin_id: &str,
        sync_dynamic: bool,
    ) -> Result<Value, RouterError> {
        // D268: describe/sync run under the per-plugin lock only (no global lifecycle lock
        // held across `describe()`/`sync()`).
        let now = now_ms();
        let plugin = self
            .db
            .get_plugin(plugin_id)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("plugin", plugin_id))?;
        if plugin.status == PluginStatus::Incompatible {
            return Ok(plugin_json_single(&self.db, &self.managed_dir, &plugin));
        }
        let module_path = self
            .managed_dir
            .join("plugins")
            .join(&plugin.slug)
            .join("module.wasm");
        // M-2: hold the per-plugin lock while reading the module and writing the catalog so
        // a concurrent lazy refresh/install cannot race this describe.
        let plugin_guard = catalog::refresh::lock_plugin(&plugin.plugin_key).await;
        let wasm = match self
            .host
            .load_module_async(&plugin.plugin_key, &module_path)
            .await
        {
            Ok(wasm) => wasm,
            Err(message) => {
                let _ = self.mark_plugin_error(&plugin, &message, now);
                let current = self
                    .db
                    .get_plugin(&plugin.plugin_key)
                    .map_err(store_internal)?
                    .unwrap_or(plugin);
                return Ok(plugin_json_single(&self.db, &self.managed_dir, &current));
            }
        };
        let data_dir = atomic_router_provider_host::data_dir(&self.managed_dir, &plugin.slug);
        let _ = crate::create_private_dir(&data_dir);
        match self
            .host
            .describe(&plugin.plugin_key, &wasm.bytes, &data_dir, &plugin.hosts)
            .await
        {
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
                match catalog::apply_descriptor(
                    &self.db,
                    &plugin,
                    &descriptor_json,
                    &wasm.sha256,
                    now,
                    plugin.synced_at,
                    None,
                ) {
                    Ok(updated) => {
                        drop(plugin_guard);
                        if sync_dynamic && updated.catalog_ttl_s > 0 {
                            match catalog::refresh::sync_and_ingest(
                                &self.db,
                                &self.host,
                                &self.managed_dir,
                                &updated,
                                now,
                            )
                            .await
                            {
                                Ok(row) => {
                                    Ok(plugin_json_single(&self.db, &self.managed_dir, &row))
                                }
                                Err(error) => {
                                    tracing::warn!(
                                        plugin = %updated.id,
                                        error = %error,
                                        "refresh sync failed; keeping the catalog"
                                    );
                                    let current = self
                                        .db
                                        .get_plugin(&updated.plugin_key)
                                        .map_err(store_internal)?
                                        .unwrap_or(updated);
                                    Ok(plugin_json_single(&self.db, &self.managed_dir, &current))
                                }
                            }
                        } else {
                            Ok(plugin_json_single(&self.db, &self.managed_dir, &updated))
                        }
                    }
                    Err(error) => {
                        self.mark_plugin_error(&plugin, &error.to_string(), now)?;
                        Err(error)
                    }
                }
            }
            Ok(DescribeResult::Incompatible { message, contract }) => {
                self.mark_plugin_incompatible(&plugin, &message, &contract, now)?;
                drop(plugin_guard);
                Ok(plugin_json_single(
                    &self.db,
                    &self.managed_dir,
                    &self
                        .db
                        .get_plugin(&plugin.plugin_key)
                        .map_err(store_internal)?
                        .unwrap_or(plugin),
                ))
            }
            Err(error) => {
                let message = error.to_string();
                if plugin_incompatible_error(&error) {
                    self.mark_plugin_incompatible(&plugin, &message, "", now)?;
                } else {
                    self.mark_plugin_error(&plugin, &message, now)?;
                }
                drop(plugin_guard);
                Ok(plugin_json_single(
                    &self.db,
                    &self.managed_dir,
                    &self
                        .db
                        .get_plugin(&plugin.plugin_key)
                        .map_err(store_internal)?
                        .unwrap_or(plugin),
                ))
            }
        }
    }

    fn mark_plugin_error(
        &self,
        plugin: &PluginRow,
        message: &str,
        now: i64,
    ) -> Result<(), RouterError> {
        let mut updated = plugin.clone();
        updated.status = PluginStatus::Error;
        updated.status_error = Some(message.to_string());
        updated.updated_at = now;
        self.db.upsert_plugin(&updated).map_err(store_internal)?;
        Ok(())
    }

    /// Records the incompatible outcome: status `incompatible`, the actionable
    /// `status_error`, and no catalog/settings rows (same shape as an incompatible install).
    fn mark_plugin_incompatible(
        &self,
        plugin: &PluginRow,
        message: &str,
        contract: &str,
        now: i64,
    ) -> Result<(), RouterError> {
        let mut updated = plugin.clone();
        updated.status = PluginStatus::Incompatible;
        updated.status_error = Some(message.to_string());
        updated.contract = contract.to_string();
        updated.hosts = Vec::new();
        updated.described_at = 0;
        updated.updated_at = now;
        updated.dependencies = Vec::new();
        updated.catalog_ttl_s = 0;
        updated.synced_at = 0;
        updated.sync_error = None;
        self.db
            .apply_plugin_incompatible(&updated)
            .map_err(store_internal)?;
        Ok(())
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;

    const EXAMPLE: &str = "https://github.com/aimlapi/atomic-router/releases/download/v0.5.0/atomic_router_provider_aimlapi.wasm";

    fn error(source: &str) -> RouterError {
        parse_source_with_latest(source, &mut |_, _| None).expect_err("source should fail")
    }

    fn assert_source_error(err: &RouterError, message_contains: &str) {
        assert_eq!(err.kind, ErrorKind::InvalidRequest, "{err:?}");
        assert_eq!(err.status, 400);
        let details = err.details.as_ref().expect("details");
        assert_eq!(details["field"], "source");
        assert!(
            details["hint"]
                .as_str()
                .is_some_and(|hint| !hint.is_empty()),
            "{err:?}"
        );
        assert_eq!(details["docs"], RouterError::DOCS_INSTALL);
        assert!(
            err.message.contains(message_contains),
            "message {:?} should contain {message_contains:?}",
            err.message
        );
        assert!(!err.message.contains("source must be github:org/repo"));
    }

    fn assert_github(parsed: ParsedSource, org: &str, repo: &str, tag: &str, asset: &str) {
        match parsed {
            ParsedSource::Github {
                id,
                key,
                org: p_org,
                repo: p_repo,
                tag: p_tag,
                asset: p_asset,
            } => {
                assert_eq!(
                    (
                        id.as_str(),
                        key.as_str(),
                        p_org.as_str(),
                        p_repo.as_str(),
                        p_tag.as_str(),
                        p_asset.as_str()
                    ),
                    (
                        format!("github:{org}/{repo}:{tag}:{asset}").as_str(),
                        format!("github:{org}/{repo}:{asset}").as_str(),
                        org,
                        repo,
                        tag,
                        asset
                    )
                );
            }
            other => panic!("expected Github, got {other:?}"),
        }
    }

    fn assert_local(parsed: ParsedSource, path: &str, stem: &str) {
        match parsed {
            ParsedSource::Local { key, path: p_path } => {
                assert_eq!(p_path, path);
                assert_eq!(key, format!("local:{stem}"));
            }
            other => panic!("expected Local, got {other:?}"),
        }
    }

    #[test]
    fn github_url_and_alias_canonicalize_to_the_same_fields() {
        let url = "https://github.com/o/r/releases/download/v1/a.wasm";
        assert_github(parse_source(url).unwrap(), "o", "r", "v1", "a.wasm");
        assert_github(
            parse_source("github:o/r:v1:a.wasm").unwrap(),
            "o",
            "r",
            "v1",
            "a.wasm",
        );
        assert_github(
            parse_source(&format!("  {url}  ")).unwrap(),
            "o",
            "r",
            "v1",
            "a.wasm",
        );
        // Fragment accepted and ignored.
        assert_github(
            parse_source(&format!("{url}#readme")).unwrap(),
            "o",
            "r",
            "v1",
            "a.wasm",
        );
    }

    #[test]
    fn latest_resolves_and_pins_when_a_tag_resolver_is_available() {
        let latest = "https://github.com/o/r/releases/latest/download/a.wasm";
        let unpinned = parse_source(latest).unwrap();
        assert!(matches!(unpinned, ParsedSource::GithubLatest { .. }));
        let pinned = parse_source_with_latest(latest, &mut |org, repo| {
            assert_eq!((org, repo), ("o", "r"));
            Some("v7".to_string())
        })
        .unwrap();
        assert_github(pinned, "o", "r", "v7", "a.wasm");
    }

    #[test]
    fn file_forms_and_absolute_alias_normalize() {
        for input in [
            "file:/abs/a.wasm",
            "file:///abs/a.wasm",
            "file://localhost/abs/a.wasm",
            "/abs/a.wasm",
        ] {
            assert_local(parse_source(input).unwrap(), "/abs/a.wasm", "a");
        }
        // Literal path: spaces stay spaces, % stays literal.
        assert_local(
            parse_source("file:/abs/my plugin.wasm").unwrap(),
            "/abs/my plugin.wasm",
            "my plugin",
        );
        assert_local(
            parse_source("file:/abs/a%20b.wasm").unwrap(),
            "/abs/a%20b.wasm",
            "a%20b",
        );
    }

    #[test]
    fn registry_forms_parse() {
        match parse_source("registry:openrouter").unwrap() {
            ParsedSource::Registry {
                registry,
                plugin_id,
            } => {
                assert_eq!(registry, None);
                assert_eq!(plugin_id, "openrouter");
            }
            other => panic!("{other:?}"),
        }
        match parse_source("registry:aimlapi/atomic-router-plugins:jobs").unwrap() {
            ParsedSource::Registry {
                registry,
                plugin_id,
            } => {
                assert_eq!(
                    registry,
                    Some(("aimlapi".to_string(), "atomic-router-plugins".to_string()))
                );
                assert_eq!(plugin_id, "jobs");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn classified_source_errors_carry_hint_example_and_docs() {
        // E0
        let e = error("   ");
        assert_source_error(&e, "source is empty");
        assert_eq!(e.details.as_ref().unwrap()["example"], EXAMPLE);

        // E-colon (the reported mistake)
        let s = "github:aimlapi:atomic-router:0.4.0:atomic_router_provider_aimlapi.wasm";
        let e = error(s);
        assert_source_error(&e, "use \"/\" between org and repo");
        assert_eq!(
            e.details.as_ref().unwrap()["hint"],
            "replace the \":\" after the org with \"/\": github:aimlapi/atomic-router:0.4.0:atomic_router_provider_aimlapi.wasm — or paste the release asset URL"
        );
        assert_eq!(
            e.details.as_ref().unwrap()["example"],
            "https://github.com/aimlapi/atomic-router/releases/download/0.4.0/atomic_router_provider_aimlapi.wasm"
        );

        // E-github-shape
        assert_source_error(&error("github:o/r"), "missing tag");
        assert_source_error(&error("github:o/r:v1"), "missing asset");
        assert_source_error(&error("github:o/r:v1:a.zip"), "does not name a .wasm file");

        // E-http
        let e = error("http://github.com/o/r/releases/download/v1/a.wasm");
        assert_source_error(&e, "uses http://; use https://");
        assert_eq!(
            e.details.as_ref().unwrap()["example"],
            "https://github.com/o/r/releases/download/v1/a.wasm"
        );
        assert_eq!(
            e.details.as_ref().unwrap()["hint"],
            "replace http:// with https://"
        );

        // E-host / E-repo / E-relpage / E-relpath / E-url-query
        let e = error("https://example.com/a.wasm");
        assert_source_error(&e, "is not a GitHub release asset URL");
        assert_eq!(
            e.details.as_ref().unwrap()["hint"],
            "download the file and install it with file:/abs/path.wasm"
        );
        assert_source_error(
            &error("https://github.com/aimlapi/atomic-router"),
            "is a GitHub repository URL",
        );
        assert_source_error(
            &error("https://github.com/aimlapi/atomic-router/releases/tag/v0.5.0"),
            "is a GitHub release page",
        );
        assert_source_error(
            &error("https://github.com/o/r/releases/download/v1"),
            "is not a valid GitHub release asset URL",
        );
        let e = error("https://github.com/o/r/releases/download/v1/a.wasm?raw=1");
        assert_source_error(&e, "has a query string");
        assert_eq!(
            e.details.as_ref().unwrap()["example"],
            "https://github.com/o/r/releases/download/v1/a.wasm"
        );

        // file: errors
        assert_source_error(&error("file:rel.wasm"), "is a relative file: path");
        assert_source_error(&error("file:~/a.wasm"), "uses ~, which is not expanded");
        assert_source_error(&error("file:/tmp/.wasm"), "has no file name stem");
        assert_source_error(&error("/tmp/a.zip"), "does not name a .wasm file");

        // E-scheme / E-noscheme
        let e = error("gh:o/r:a.wasm");
        assert_source_error(&e, "uses the unsupported scheme \"gh\"");
        let e = error("git+https://github.com/o/r/a.wasm");
        assert_source_error(&e, "uses the unsupported scheme \"git+https\"");
        let e = error("foo.wasm");
        assert_source_error(&e, "has no scheme");
        assert_eq!(
            e.details.as_ref().unwrap()["hint"],
            "prefix a local path with file: and make it absolute"
        );
        assert_source_error(&error("./a.wasm"), "has no scheme");

        // registry: invalid forms
        assert_source_error(&error("registry:"), "is not a valid registry source");
        assert_source_error(&error("registry:Bad"), "is not a valid registry source");
        assert_source_error(&error("registry:a/b"), "is not a valid registry source");
    }
}

#[cfg(test)]
mod tools_descriptor_tests {
    use super::*;
    use atomic_router_provider_host::{HostConfig, ProviderHost};
    use atomic_router_shared::settings::SettingsSource;
    use atomic_router_shared::surface::{
        EntryKind, PluginSource, PluginStatus, PriceSource, Surface,
    };
    use atomic_router_store::Db;
    use atomic_router_store::rows::{EntryRow, ModelRow, SkillFile, SkillRow};
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    fn seed(dir: &tempfile::TempDir) -> (Control, PluginRow) {
        let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("open"));
        let plugin = PluginRow {
            id: "local:modes".to_string(),
            plugin_key: "local:modes".to_string(),
            slug: "local_modes".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/modes.wasm".to_string(),
            version: None,
            sha256: "00".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec![],
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        };
        let price = atomic_router_shared::price::Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let model = ModelRow {
            plugin_key: "local:modes".to_string(),
            surface: Surface::Chat,
            declared_name: "modes-chat".to_string(),
            name: "modes-chat".to_string(),
            capabilities: vec![],
            plugin_price: price.clone(),
            price: price.clone(),
            price_source: PriceSource::Plugin,
            sort_price: 0.0,
            refreshed_at: 1,
        };
        let entry = EntryRow {
            plugin_key: "local:modes".to_string(),
            kind: EntryKind::Tool,
            local_name: "echo".to_string(),
            mcp_name: atomic_router_shared::naming::mcp_name("local:modes", "echo"),
            description: "echo".to_string(),
            input_schema: serde_json::json!({"type": "object", "title": "echo schema"}),
            output_schema: Some(serde_json::json!({"type": "object", "title": "out schema"})),
            tags: vec!["echo".to_string()],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: 0.0,
            refreshed_at: 1,
        };
        let skill = SkillRow {
            plugin_key: "local:modes".to_string(),
            name: "modes-skill".to_string(),
            description: "skill".to_string(),
            files: vec![SkillFile {
                path: "SKILL.md".to_string(),
                contents: "---\nname: modes-skill\ndescription: skill\n---\n# Modes\n".to_string(),
            }],
        };
        db.apply_plugin_refresh(&plugin, &[], &[model], &[entry], &[skill], &[], &[])
            .unwrap();
        let settings_source: Arc<dyn SettingsSource> = db.clone();
        let host = Arc::new(
            ProviderHost::new(
                HostConfig {
                    cpu_budget_ms: 5_000,
                    memory_mib: 256,
                    max_instances: 4,
                    describe_ms: 5_000,
                    install_ms: 30_000,
                    sync_ms: 30_000,
                    tool_run_ms: 60_000,
                    media_ms: 300_000,
                    decision_ms: 30_000,
                    audio_ms: 300_000,
                    embedding_ms: 30_000,
                    total_ms: 0,
                },
                settings_source,
            )
            .expect("host"),
        );
        let control = Control::new(
            db,
            host,
            dir.path().to_path_buf(),
            "token".to_string(),
            64 * 1024 * 1024,
            10_000,
            1024 * 1024,
            0.0,
            "month".to_string(),
            Arc::new(AtomicU64::new(0)),
        );
        (control, plugin)
    }

    async fn get(control: &Control, args: Value) -> Result<Value, RouterError> {
        control
            .call_admin_op("admin_plugins_get", args)
            .await
            .expect("arm")
    }

    #[tokio::test]
    async fn plugins_get_descriptor_full_summary_none() {
        let dir = tempfile::tempdir().unwrap();
        let (control, _plugin) = seed(&dir);

        let full = get(&control, json!({"plugin_id": "local:modes"}))
            .await
            .expect("full");
        let manifest = &full["descriptor"]["entries"][0]["manifest"];
        assert_eq!(manifest["input_schema"]["title"], "echo schema");
        assert_eq!(manifest["output_schema"]["title"], "out schema");
        assert!(
            full["descriptor"]["skills"][0]["files"][0]["contents"]
                .as_str()
                .unwrap()
                .contains("# Modes")
        );

        let summary = get(
            &control,
            json!({"plugin_id": "local:modes", "descriptor": "summary"}),
        )
        .await
        .expect("summary");
        let manifest = &summary["descriptor"]["entries"][0]["manifest"];
        assert!(manifest.get("input_schema").is_none(), "{manifest}");
        assert!(manifest.get("output_schema").is_none(), "{manifest}");
        assert_eq!(manifest["name"], "echo");
        assert_eq!(manifest["tags"], json!(["echo"]));
        assert_eq!(summary["descriptor"]["models"].as_array().unwrap().len(), 1);
        assert_eq!(summary["descriptor"]["skills"][0]["name"], "modes-skill");
        let file = &summary["descriptor"]["skills"][0]["files"][0];
        assert_eq!(file["path"], "SKILL.md");
        assert!(file.get("contents").is_none(), "{file}");

        let none = get(
            &control,
            json!({"plugin_id": "local:modes", "descriptor": "none"}),
        )
        .await
        .expect("none");
        assert!(none["descriptor"].is_null(), "{none}");
        assert!(none["plugin"]["id"].is_string());

        let error = get(
            &control,
            json!({"plugin_id": "local:modes", "descriptor": "bogus"}),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.details.unwrap()["field"], "descriptor");
    }

    #[test]
    fn snapshot_valid_is_hash_only_without_parsing_descriptor_json() {
        let dir = tempfile::tempdir().unwrap();
        let (control, mut plugin) = seed(&dir);
        let module_dir = control.managed_dir.join("plugins").join(&plugin.slug);
        std::fs::create_dir_all(&module_dir).unwrap();
        let wasm = b"not-a-real-wasm-but-bytes";
        std::fs::write(module_dir.join("module.wasm"), wasm).unwrap();
        plugin.sha256 = naming::sha256_hex(wasm);
        plugin.contract = atomic_router_provider_host::bindings::CONTRACT.to_string();
        // Deliberately invalid JSON whose sha256 equals descriptor_hash: the hash-only
        // check accepts it without parsing (D298).
        plugin.descriptor_json = Some("not json at all".to_string());
        plugin.descriptor_hash = naming::sha256_hex(b"not json at all");
        assert!(control.snapshot_valid(&plugin));

        // Hash mismatch → invalid.
        plugin.descriptor_hash = naming::sha256_hex(b"different bytes");
        assert!(!control.snapshot_valid(&plugin));

        // Hash matches the stored JSON but the module wasm changed → invalid.
        plugin.descriptor_hash = naming::sha256_hex(b"not json at all");
        std::fs::write(module_dir.join("module.wasm"), b"changed").unwrap();
        assert!(!control.snapshot_valid(&plugin));
    }

    #[test]
    fn atom_feed_tags_and_per_plugin_latest_selection() {
        let feed = r#"<feed><entry><link rel="alternate" type="text/html" href="https://github.com/o/r/releases/tag/hirebase-v0.2.1"/></entry><entry><link rel="alternate" type="text/html" href="https://github.com/o/r/releases/tag/hirebase-v0.2.0"/></entry><entry><link href="https://github.com/o/r/releases/tag/exa-v0.1.0"/></entry><entry><link href="https://github.com/o/r/releases/tag/v0.2.0"/></entry></feed>"#;
        let tags = atom_release_tags(feed);
        assert_eq!(
            tags,
            vec!["hirebase-v0.2.1", "hirebase-v0.2.0", "exa-v0.1.0", "v0.2.0"]
        );
        // Per-plugin tags (D344) win for their own asset; a legacy repo-wide tag is the
        // fallback only when the plugin has no tag of its own.
        assert_eq!(
            latest_tag_for_asset("atomic_router_provider_hirebase.wasm", &tags).as_deref(),
            Some("hirebase-v0.2.1")
        );
        assert_eq!(
            latest_tag_for_asset("atomic_router_provider_exa.wasm", &tags).as_deref(),
            Some("exa-v0.1.0")
        );
        assert_eq!(
            latest_tag_for_asset("atomic_router_provider_jobs.wasm", &tags).as_deref(),
            Some("v0.2.0")
        );
        // Empty feed → no candidate; a non-provider asset name only gets a legacy tag.
        assert_eq!(
            latest_tag_for_asset("atomic_router_provider_exa.wasm", &[]),
            None
        );
        assert_eq!(
            latest_tag_for_asset("not-an-asset", &tags).as_deref(),
            Some("v0.2.0")
        );
        assert_eq!(
            latest_tag_for_asset(
                "atomic_router_provider_exa.wasm",
                &["exa-0.1.0".to_string()]
            ),
            None
        );
    }
}
