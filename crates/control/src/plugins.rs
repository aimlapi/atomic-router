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

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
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

/// Catalog row counts per plugin key: `(models, entries)`.
fn catalog_counts_by_plugin(db: &Db) -> (HashMap<String, usize>, HashMap<String, usize>) {
    let mut models: HashMap<String, usize> = HashMap::new();
    if let Ok(rows) = db.list_models() {
        for row in rows {
            *models.entry(row.plugin_key).or_insert(0) += 1;
        }
    }
    let mut entries: HashMap<String, usize> = HashMap::new();
    if let Ok(rows) = db.list_entries() {
        for row in rows {
            *entries.entry(row.plugin_key).or_insert(0) += 1;
        }
    }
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
    })
}

pub(crate) fn plugin_json_single(
    db: &Db,
    managed_dir: &std::path::Path,
    plugin: &PluginRow,
) -> Value {
    let all = db.list_plugins().unwrap_or_default();
    let missing_settings = missing_settings_by_plugin(db)
        .remove(&plugin.plugin_key)
        .unwrap_or_default();
    let (mut models, mut entries) = catalog_counts_by_plugin(db);
    plugin_json(
        managed_dir,
        plugin,
        &all,
        missing_settings,
        models.remove(&plugin.plugin_key).unwrap_or(0),
        entries.remove(&plugin.plugin_key).unwrap_or(0),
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
                let mut error = RouterError::not_found("plugin", reference);
                error.details = Some(json!({
                    "resource": "plugin",
                    "id": reference,
                    "candidates": candidates,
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
                .with_details(json!({ "candidates": candidates })))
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
}

#[derive(Clone)]
pub(crate) enum ParsedSource {
    Github {
        id: String,
        key: String,
        org: String,
        repo: String,
        tag: String,
        asset: String,
    },
    Local {
        key: String,
        path: String,
    },
}

impl ParsedSource {
    fn key(&self) -> &str {
        match self {
            ParsedSource::Github { key, .. } | ParsedSource::Local { key, .. } => key,
        }
    }

    fn id(&self) -> String {
        match self {
            ParsedSource::Github { id, .. } => id.clone(),
            ParsedSource::Local { key, .. } => key.clone(),
        }
    }
}

pub(crate) fn parse_source(source: &str) -> Result<ParsedSource, RouterError> {
    if source.starts_with("github:") {
        let (org, repo, tag, asset) = naming::parse_github_id(source).ok_or_else(|| {
            invalid_field(
                "source",
                format!(
                    "source must be github:org/repo:tag:asset or /abs/file.wasm, got {source:?}"
                ),
            )
        })?;
        Ok(ParsedSource::Github {
            id: source.to_string(),
            key: format!("github:{org}/{repo}:{asset}"),
            org: org.to_string(),
            repo: repo.to_string(),
            tag: tag.to_string(),
            asset: asset.to_string(),
        })
    } else if source.starts_with('/') && source.ends_with(".wasm") {
        let key = naming::local_plugin_key(source).ok_or_else(|| {
            invalid_field(
                "source",
                format!("source path has no file stem: {source:?}"),
            )
        })?;
        Ok(ParsedSource::Local {
            key,
            path: source.to_string(),
        })
    } else {
        Err(invalid_field(
            "source",
            format!("source must be github:org/repo:tag:asset or /abs/file.wasm, got {source:?}"),
        ))
    }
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
    let base = github_base_url();
    let token = github_token();
    let client = github_client();
    let deadline = Instant::now() + budget;
    let mut current = url.to_string();
    for _ in 0..=10 {
        let mut request = client.get(&current);
        if let Some(token) = &token
            && same_origin(&current, &base)
        {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let response = tokio::time::timeout(remaining, request.send())
            .await
            .map_err(|_| "github fetch timed out".to_string())?
            .map_err(|error| format!("GET {current}: {error}"))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = response.headers().get("location")
        {
            let location = location.to_str().map_err(|error| error.to_string())?;
            let next = reqwest::Url::parse(&current)
                .and_then(|base_url| base_url.join(location))
                .map_err(|error| format!("invalid redirect from {current}: {error}"))?;
            current = next.to_string();
            continue;
        }
        if let Some(length) = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok())
            && length > max_bytes
        {
            return Err(format!(
                "GET {current}: response body is {length} bytes, above the {max_bytes} byte cap"
            ));
        }
        let mut response = response;
        let mut body: Vec<u8> = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let chunk = tokio::time::timeout(remaining, response.chunk())
                .await
                .map_err(|_| "github fetch timed out".to_string())?
                .map_err(|error| format!("GET {current}: {error}"))?;
            let Some(chunk) = chunk else { break };
            if body.len() + chunk.len() > max_bytes {
                return Err(format!(
                    "GET {current}: response body exceeds {max_bytes} bytes"
                ));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(GithubResponse {
            status,
            final_url: current,
            body,
        });
    }
    Err(format!("GET {url}: too many redirects"))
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
pub async fn github_latest_tag(org: &str, repo: &str, budget: Duration) -> Result<String, String> {
    let url = format!("{}/{org}/{repo}/releases/latest", github_base_url());
    let response = github_fetch(&url, budget, GITHUB_METADATA_MAX_BYTES).await?;
    if !(200..300).contains(&response.status) && !(300..400).contains(&response.status) {
        return Err(github_status_message(&url, response.status));
    }
    let path = reqwest::Url::parse(&response.final_url)
        .map(|url| url.path().to_string())
        .unwrap_or_default();
    let tag = path
        .rsplit("/releases/tag/")
        .next()
        .filter(|tag| *tag != path.as_str() && !tag.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "/releases/latest did not redirect to a tag: {}",
                response.final_url
            )
        })?;
    Ok(tag)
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

fn dependency_stage_error(declared_id: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(
        ErrorKind::InstallFailed,
        format!("dependency {declared_id}: {}", message.into()),
    )
    .with_details(json!({ "stage": "dependency", "dependency": declared_id }))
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
        {
            return Ok(format!("github:{org}/{repo}:{tag}:{asset}"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let tag = github_latest_tag(org, repo, remaining.max(Duration::from_millis(1))).await?;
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
                return Err(invalid_field(
                    "dependencies",
                    format!("missing local dependency {declared:?}; install it first"),
                ));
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
            let dep_key = dep_parsed.key().to_string();
            if installed.contains(&dep_key) || by_key.contains_key(&dep_key) {
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (bytes, _source_ref, _version, _source) = self
                .fetch_plugin(&dep_parsed, remaining.max(Duration::from_millis(1)))
                .await
                .map_err(|error| dependency_stage_error(&root, error.message))?;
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
            ParsedSource::Local { .. } => {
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
    ) -> Result<(), RouterError> {
        let closure = self
            .collect_dependency_closure(parsed, descriptor, deadline)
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
                let bytes = std::fs::read(path).map_err(|error| {
                    invalid_field(
                        "source",
                        format!("cannot read local plugin {path}: {error}"),
                    )
                })?;
                if bytes.len() as u64 > self.max_plugin_bytes {
                    return Err(invalid_field(
                        "source",
                        format!(
                            "plugin is {} bytes, above max_plugin_bytes {}",
                            bytes.len(),
                            self.max_plugin_bytes
                        ),
                    ));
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
                    .map_err(|error| RouterError::install_failed("fetch", error))?;
                if !(200..300).contains(&response.status) {
                    return Err(RouterError::install_failed(
                        "fetch",
                        github_status_message(&url, response.status),
                    ));
                }
                let bytes = response.body;
                if bytes.len() as u64 > self.max_plugin_bytes {
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!(
                            "plugin is {} bytes, above max_plugin_bytes {}",
                            bytes.len(),
                            self.max_plugin_bytes
                        ),
                    ));
                }
                Ok((bytes, id.clone(), Some(tag.clone()), PluginSource::Github))
            }
        }
    }
}

impl Control {
    #[admin_op(mcp = "admin_plugins_list", method = "GET", path = "/plugins")]
    /// Lists installed plugins ordered by plugin_key ascending.
    async fn plugins_list(&self, _args: PluginsListArgs) -> Result<Value, RouterError> {
        let plugins = self.db.list_plugins().map_err(store_internal)?;
        let mut missing = missing_settings_by_plugin(&self.db);
        let (mut models, mut entries) = catalog_counts_by_plugin(&self.db);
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
    async fn plugins_get(&self, args: PluginIdArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let descriptor = if plugin.status == PluginStatus::Incompatible {
            Value::Null
        } else {
            catalog::descriptor_json(&self.db, &plugin).map_err(store_internal)?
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
    /// Installs a plugin from a local .wasm path or a GitHub release asset.
    async fn plugins_install(&self, args: PluginsInstallArgs) -> Result<Value, RouterError> {
        self.install_source(&args.source, args.settings).await
    }

    /// Installs a plugin by source id (`github:org/repo:tag:asset` or `/abs/file.wasm`);
    /// the shared implementation of `admin_plugins_install` and boot default plugins.
    pub async fn install_source(
        &self,
        source: &str,
        settings: Option<BTreeMap<String, String>>,
    ) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        self.install_source_locked(source, settings).await
    }

    /// [`Self::install_source`] body for callers that already hold the lifecycle lock.
    async fn install_source_locked(
        &self,
        source: &str,
        settings: Option<BTreeMap<String, String>>,
    ) -> Result<Value, RouterError> {
        let now = now_ms();
        let parsed = parse_source(source)?;
        let key = parsed.key().to_string();
        let slug = naming::slug(&key);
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
        let deadline = Instant::now() + Duration::from_millis(self.host.config().install_ms);
        let (bytes, source_ref, version, source) = self
            .fetch_plugin(
                &parsed,
                Duration::from_millis(self.host.config().install_ms),
            )
            .await?;
        let sha256 = naming::sha256_hex(&bytes);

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
                if matches!(&parsed, ParsedSource::Local { .. }) {
                    return Err(invalid_field(
                        "source",
                        format!("invalid local plugin: {error}"),
                    ));
                }
                let stage = if matches!(error, HostError::NotComponent(_)) {
                    "fetch"
                } else {
                    "describe"
                };
                Err(RouterError::install_failed(stage, error.to_string()))
            }
            Ok(DescribeResult::Incompatible { contract, message }) => {
                if let Some(parent) = module_path.parent() {
                    let _ = crate::create_private_dir(parent);
                }
                crate::write_private_file(&module_path, &bytes).map_err(|error| {
                    RouterError::install_failed("fetch", format!("write module: {error}"))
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
                };
                self.db
                    .apply_plugin_incompatible(&plugin)
                    .map_err(store_internal)?;
                Ok(plugin_json_single(&self.db, &self.managed_dir, &plugin))
            }
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
                if let Err(error) = self
                    .ensure_dependencies_locked(&parsed, &descriptor_json, deadline)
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
                let mut values = BTreeMap::new();
                for (name, value) in settings.unwrap_or_default() {
                    let Some(descriptor) = prepared.descriptors.iter().find(|d| d.name == name)
                    else {
                        cleanup_new_data(data_existed);
                        return Err(invalid_field(&name, format!("unknown setting `{name}`")));
                    };
                    if !validate_setting_value(descriptor.kind, &value) {
                        cleanup_new_data(data_existed);
                        return Err(invalid_field(
                            &name,
                            format!("invalid value for setting `{name}`"),
                        ));
                    }
                    values.insert(name, value);
                }
                let hosts = hosts_from(&descriptor_json);
                let contract = descriptor_json
                    .get("contract")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let plugin = PluginRow {
                    id: parsed.id(),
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
                };
                let previous_module = if previous.is_some() {
                    std::fs::read(&module_path).ok()
                } else {
                    None
                };
                if let Some(parent) = module_path.parent() {
                    crate::create_private_dir(parent).map_err(|error| {
                        RouterError::install_failed("fetch", format!("create plugin dir: {error}"))
                    })?;
                }
                if let Err(error) = crate::write_private_file(&module_path, &bytes) {
                    cleanup_new_data(data_existed);
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!("write module: {error}"),
                    ));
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
                        // M-5: don't block install on `sync()`; mark the dynamic plugin due
                        // (`synced_at = 0`) and wake the background catalog sync loop.
                        if plugin.catalog_ttl_s > 0 {
                            let _ = self.db.set_plugin_synced(&key, 0);
                            self.wake_catalog_sync();
                        }
                        let current = self
                            .db
                            .get_plugin(&key)
                            .map_err(store_internal)?
                            .unwrap_or(plugin);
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
                        Err(RouterError::install_failed("install", message))
                    }
                }
            }
        }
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
                return Err(RouterError::new(
                    ErrorKind::Conflict,
                    format!(
                        "plugin {} is required by installed dependents: {}",
                        plugin.id,
                        dependents.join(", ")
                    ),
                )
                .with_details(json!({ "dependents": dependents })));
            }
        }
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

    async fn refresh_plugin_inner(
        &self,
        plugin_id: &str,
        sync_dynamic: bool,
    ) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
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
                    &wasm.bytes,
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
