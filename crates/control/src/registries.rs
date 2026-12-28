//! Plugin registries (D261, data-shapes §6 ops 30–35): registry index schema-1 validation,
//! ETag sync with offline cache, default seeding, and the six registry admin ops.

use std::time::Duration;

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_provider_host::bindings::CONTRACT;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_store::registries::RegistryRow;
use atomic_router_store::rows::PluginRow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Control;
use crate::plugins::{github_base_url, github_fetch_conditional, now_ms};

/// Maximum number of entries in one `registry.json` index (D261).
pub const REGISTRY_MAX_PLUGINS: usize = 256;
/// Maximum registry index body size in bytes (1 MiB, D261).
pub const REGISTRY_INDEX_MAX_BYTES: usize = 1_048_576;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// The host provider contract version (`0.4.0` for `atomic-router:provider@0.4.0`).
pub fn host_contract_version() -> &'static str {
    CONTRACT
        .rsplit_once('@')
        .map(|(_, v)| v)
        .unwrap_or(CONTRACT)
}

/// One validated `registry.json` schema-1 index (D261).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryIndex {
    pub schema: u32,
    pub name: String,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub generated_at: Option<String>,
    pub plugins: Vec<RegistryPlugin>,
}

/// One plugin entry of a registry index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryPlugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub homepage: Option<String>,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub version: String,
    pub contract: String,
    pub min_router_version: Option<String>,
    pub asset: String,
    pub sha256: String,
    pub size_bytes: Option<u64>,
    pub dependencies: Vec<String>,
}

fn string_field(
    object: &serde_json::Map<String, Value>,
    field: &str,
    path: &str,
    max: usize,
    required: bool,
) -> Result<Option<String>, String> {
    match object.get(field) {
        None | Some(Value::Null) => {
            if required {
                Err(format!("{path} is required"))
            } else {
                Ok(None)
            }
        }
        Some(Value::String(text)) => {
            if text.chars().count() > max {
                Err(format!(
                    "{path} must be at most {max} characters, got {}",
                    text.chars().count()
                ))
            } else {
                Ok(Some(text.clone()))
            }
        }
        Some(_) => Err(format!("{path} must be a string")),
    }
}

/// Splits a registry release tag into `(plugin id prefix, version after the v)`:
/// `<id>-vX.Y.Z` has a prefix (the per-plugin releases, D344); a legacy plain `vX.Y.Z`
/// has none.
fn tag_parts(text: &str) -> Option<(Option<&str>, &str)> {
    if let Some(rest) = text.strip_prefix('v') {
        return Some((None, rest));
    }
    let (prefix, rest) = text.split_once("-v")?;
    Some((Some(prefix), rest))
}

fn is_version_tag(text: &str, id: &str) -> bool {
    let Some((prefix, rest)) = tag_parts(text) else {
        return false;
    };
    if let Some(prefix) = prefix
        && prefix != id
    {
        return false;
    }
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    match pre {
        None => true,
        Some(pre) => {
            !pre.is_empty()
                && pre
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }
    }
}

fn is_contract_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_asset(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("atomic_router_provider_") else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".wasm") else {
        return false;
    };
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_https_url(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    !host.is_empty() && !text.chars().any(char::is_whitespace)
}

fn is_category(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_tag(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 24
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl RegistryIndex {
    /// Parses and validates a `registry.json` body against the schema-1 rules (D261).
    /// The error string is the detail after `invalid registry index: `.
    pub fn parse(text: &str, repo_name: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text)
            .map_err(|error| format!("index is not valid JSON: {error}"))?;
        let Some(object) = value.as_object() else {
            return Err("index must be a JSON object".to_string());
        };
        let schema = match object.get("schema") {
            Some(Value::Number(number)) => number.as_u64(),
            _ => None,
        };
        let schema = match schema {
            Some(1) => 1u32,
            Some(n) if n > 1 => {
                return Err(format!(
                    "schema {n} is newer than this router supports (schema 1) — update atomic-router"
                ));
            }
            Some(n) => return Err(format!("schema must be the integer 1, got {n}")),
            None => return Err("schema must be the integer 1, got a non-integer".to_string()),
        };
        let name = string_field(object, "name", "name", 256, false)?
            .unwrap_or_else(|| repo_name.to_string());
        if name.chars().count() > 256 {
            return Err(format!(
                "name must be at most 256 characters, got {}",
                name.chars().count()
            ));
        }
        let description = string_field(object, "description", "description", 256, false)?;
        let homepage = string_field(object, "homepage", "homepage", 256, false)?;
        if let Some(homepage) = &homepage
            && !is_https_url(homepage)
        {
            return Err("homepage must be an https:// URL of at most 256 characters".to_string());
        }
        let generated_at = string_field(object, "generated_at", "generated_at", 256, false)?;
        let plugins_value = match object.get("plugins") {
            Some(Value::Array(plugins)) => plugins,
            Some(_) => return Err("plugins must be an array".to_string()),
            None => return Err("plugins is required".to_string()),
        };
        if plugins_value.len() > REGISTRY_MAX_PLUGINS {
            return Err(format!(
                "plugins must have at most {REGISTRY_MAX_PLUGINS} entries, got {}",
                plugins_value.len()
            ));
        }
        let mut plugins: Vec<RegistryPlugin> = Vec::with_capacity(plugins_value.len());
        let mut seen_ids: Vec<String> = Vec::new();
        for (i, entry) in plugins_value.iter().enumerate() {
            let path = format!("plugins[{i}]");
            let Some(obj) = entry.as_object() else {
                return Err(format!("{path} must be an object"));
            };
            let id = required_string(obj, "id", &format!("{path}.id"))?;
            if !naming::valid_registry_plugin_id(&id) {
                return Err(format!(
                    "{path}.id must match ^[a-z0-9][a-z0-9_]{{0,31}}$, got {id:?}"
                ));
            }
            if seen_ids.contains(&id) {
                return Err(format!("{path}.id {id:?} is duplicated"));
            }
            let asset = required_string(obj, "asset", &format!("{path}.asset"))?;
            if !is_asset(&asset) {
                return Err(format!(
                    "{path}.asset must match ^atomic_router_provider_[a-z0-9_]+\\.wasm$, got {asset:?}"
                ));
            }
            let expected_id =
                naming::short_plugin_name(&format!("github:x/y:{asset}")).unwrap_or_default();
            if id != expected_id {
                return Err(format!(
                    "{path}.id must equal the asset short name {expected_id:?}, got {id:?}"
                ));
            }
            let name = required_string(obj, "name", &format!("{path}.name"))?;
            if name.is_empty() {
                return Err(format!("{path}.name is required"));
            }
            if name.chars().count() > 64 {
                return Err(format!("{path}.name must be at most 64 characters"));
            }
            let description = required_string(obj, "description", &format!("{path}.description"))?;
            if description.is_empty() {
                return Err(format!("{path}.description is required"));
            }
            if description.chars().count() > 200 {
                return Err(format!("{path}.description must be at most 200 characters"));
            }
            let author = required_string(obj, "author", &format!("{path}.author"))?;
            if author.is_empty() {
                return Err(format!("{path}.author is required"));
            }
            if author.chars().count() > 64 {
                return Err(format!("{path}.author must be at most 64 characters"));
            }
            let homepage = optional_string(obj, "homepage", &format!("{path}.homepage"))?;
            if let Some(homepage) = &homepage
                && (!is_https_url(homepage) || homepage.chars().count() > 256)
            {
                return Err(format!(
                    "{path}.homepage must be an https:// URL of at most 256 characters"
                ));
            }
            let category = optional_string(obj, "category", &format!("{path}.category"))?;
            if let Some(category) = &category
                && !is_category(category)
            {
                return Err(format!(
                    "{path}.category must match ^[a-z0-9-]{{1,32}}$, got {category:?}"
                ));
            }
            let tags: Vec<String> = match obj.get("tags") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(tags)) => {
                    if tags.len() > 8 {
                        return Err(format!("{path}.tags must have at most 8 entries"));
                    }
                    let mut out = Vec::with_capacity(tags.len());
                    for tag in tags {
                        let Some(tag) = tag.as_str() else {
                            return Err(format!("{path}.tags entries must be strings"));
                        };
                        if !is_tag(tag) {
                            return Err(format!(
                                "{path}.tags entries must match ^[a-z0-9-]{{1,24}}$, got {tag:?}"
                            ));
                        }
                        out.push(tag.to_string());
                    }
                    out
                }
                Some(_) => return Err(format!("{path}.tags must be an array")),
            };
            let version = required_string(obj, "version", &format!("{path}.version"))?;
            if !is_version_tag(&version, &id) {
                return Err(format!(
                    "{path}.version must be a release tag {id}-v1.2.3 (or a legacy v1.2.3), got {version:?}"
                ));
            }
            let contract = required_string(obj, "contract", &format!("{path}.contract"))?;
            if !is_contract_version(&contract) {
                return Err(format!(
                    "{path}.contract must be a version like 0.3.0, got {contract:?}"
                ));
            }
            let min_router_version = optional_string(
                obj,
                "min_router_version",
                &format!("{path}.min_router_version"),
            )?;
            if let Some(min) = &min_router_version
                && semver::Version::parse(min).is_err()
            {
                return Err(format!(
                    "{path}.min_router_version must be SemVer 2.0.0, got {min:?}"
                ));
            }
            let sha256 = required_string(obj, "sha256", &format!("{path}.sha256"))?;
            if !is_sha256(&sha256) {
                return Err(format!(
                    "{path}.sha256 must be 64 lowercase hex characters, got {sha256:?}"
                ));
            }
            let size_bytes = match obj.get("size_bytes") {
                None | Some(Value::Null) => None,
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(size) => Some(size),
                    None => {
                        return Err(format!("{path}.size_bytes must be a non-negative integer"));
                    }
                },
                Some(_) => return Err(format!("{path}.size_bytes must be an integer")),
            };
            let dependencies: Vec<String> = match obj.get("dependencies") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(dependencies)) => {
                    if dependencies.len() > 16 {
                        return Err(format!("{path}.dependencies must have at most 16 entries"));
                    }
                    let mut out = Vec::with_capacity(dependencies.len());
                    for dependency in dependencies {
                        let Some(dependency) = dependency.as_str() else {
                            return Err(format!("{path}.dependencies entries must be strings"));
                        };
                        out.push(dependency.to_string());
                    }
                    out
                }
                Some(_) => return Err(format!("{path}.dependencies must be an array")),
            };
            seen_ids.push(id.clone());
            plugins.push(RegistryPlugin {
                id,
                name,
                description,
                author,
                homepage,
                category,
                tags,
                version,
                contract,
                min_router_version,
                asset,
                sha256,
                size_bytes,
                dependencies,
            });
        }
        for (i, plugin) in plugins.iter().enumerate() {
            for dependency in &plugin.dependencies {
                if !plugins.iter().any(|other| &other.id == dependency) {
                    return Err(format!(
                        "plugins[{i}].dependencies: unknown plugin id {dependency:?}"
                    ));
                }
            }
        }
        Ok(RegistryIndex {
            schema,
            name,
            description,
            homepage,
            generated_at,
            plugins,
        })
    }
}

fn required_string(
    object: &serde_json::Map<String, Value>,
    field: &str,
    path: &str,
) -> Result<String, String> {
    match object.get(field) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{path} must be a string")),
        None => Err(format!("{path} is required")),
    }
}

fn optional_string(
    object: &serde_json::Map<String, Value>,
    field: &str,
    path: &str,
) -> Result<Option<String>, String> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{path} must be a string")),
    }
}

/// The admin `registry_json` shape (never `index_json`/`etag`, D261).
pub fn registry_json(row: &RegistryRow) -> Value {
    json!({
        "id": row.id,
        "kind": row.kind,
        "state": row.state,
        "repo": row.repo,
        "synced_at": row.synced_at,
        "last_checked_at": row.last_checked_at,
        "plugin_count": row.plugin_count,
        "index_sha256": row.index_sha256,
        "sync_error": row.sync_error,
        "added_at": row.added_at,
        "updated_at": row.updated_at,
    })
}

fn registry_not_found(id: &str) -> RouterError {
    RouterError::new(
        ErrorKind::NotFound,
        format!("registry {id} is not added — add it with admin_registries_add"),
    )
    .with_details(json!({ "resource": "registry", "id": id }))
    .with_hint("add it with admin_registries_add (POST /api/v1/admin/registries)")
}

fn installed_key(row: &RegistryRow, entry: &RegistryPlugin) -> String {
    format!("github:{}:{}", row.repo, entry.asset)
}

fn parse_installed_version(version: Option<&str>) -> Option<semver::Version> {
    let version = version?.trim();
    // `<id>-vX.Y.Z` (per-plugin release tag, D344) or a legacy `vX.Y.Z` / `X.Y.Z` version.
    let stripped = match version.strip_prefix('v') {
        Some(rest) => rest,
        None => match version.split_once("-v") {
            Some((prefix, rest))
                if !prefix.is_empty()
                    && prefix
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') =>
            {
                rest
            }
            _ => version,
        },
    };
    semver::Version::parse(stripped).ok()
}

fn registry_plugin_json(
    row: &RegistryRow,
    entry: &RegistryPlugin,
    installed_plugins: &[PluginRow],
) -> Value {
    let key = installed_key(row, entry);
    let installed = installed_plugins
        .iter()
        .find(|plugin| plugin.plugin_key == key);
    let elsewhere = installed_plugins.iter().find(|plugin| {
        plugin.plugin_key != key
            && naming::short_plugin_name(&plugin.plugin_key).as_deref() == Some(entry.id.as_str())
    });
    let update_available = match installed {
        Some(plugin) => match (
            parse_installed_version(plugin.version.as_deref()),
            parse_installed_version(Some(entry.version.as_str())),
        ) {
            (Some(current), Some(available)) => current < available,
            _ => false,
        },
        None => false,
    };
    let current_router = semver::Version::parse(env!("CARGO_PKG_VERSION"));
    let router_version_ok = match &entry.min_router_version {
        Some(min) => match (semver::Version::parse(min), current_router) {
            (Ok(required), Ok(current)) => current >= required,
            _ => false,
        },
        None => true,
    };
    let mut value = serde_json::to_value(entry).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.insert("installed".to_string(), json!(installed.is_some()));
        object.insert(
            "installed_plugin_id".to_string(),
            json!(installed.map(|plugin| plugin.id.clone())),
        );
        object.insert(
            "installed_version".to_string(),
            json!(installed.and_then(|plugin| plugin.version.clone())),
        );
        object.insert("update_available".to_string(), json!(update_available));
        object.insert(
            "compatible".to_string(),
            json!(entry.contract == host_contract_version()),
        );
        object.insert("router_version_ok".to_string(), json!(router_version_ok));
        object.insert(
            "installed_elsewhere".to_string(),
            json!(elsewhere.is_some()),
        );
        object.insert(
            "installed_elsewhere_plugin_id".to_string(),
            json!(elsewhere.map(|plugin| plugin.id.clone())),
        );
    }
    value
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RegistriesListArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RegistryIdArgs {
    #[arg(path)]
    pub registry_id: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RegistryAddArgs {
    #[arg(body)]
    pub source: String,
}

impl Control {
    /// Seeds `[registries] default` rows at boot when absent (a `removed` row stays
    /// removed, D261).
    pub fn seed_default_registries(&self) {
        let now = now_ms();
        for raw in &self.registry_defaults {
            let Some((owner, repo)) = naming::parse_registry_id(raw) else {
                tracing::warn!(registry = %raw, "default registry id is not valid");
                continue;
            };
            let id = naming::registry_id(&owner, &repo);
            let repo_name = format!("{owner}/{repo}");
            if let Err(error) = self
                .db
                .seed_registry_if_absent(&id, &repo_name, "default", now)
            {
                tracing::warn!(registry = %id, error = %error, "seed default registry failed");
            }
        }
    }

    /// Resolves a registry reference (canonical id or accepted source form) to its row.
    pub(crate) fn registry_row(&self, registry_ref: &str) -> Result<RegistryRow, RouterError> {
        if let Some(row) = self.db.get_registry(registry_ref).map_err(store_internal)? {
            return Ok(row);
        }
        if let Some((owner, repo)) = naming::parse_registry_id(registry_ref) {
            let id = naming::registry_id(&owner, &repo);
            if let Some(row) = self.db.get_registry(&id).map_err(store_internal)? {
                return Ok(row);
            }
            return Err(registry_not_found(&id));
        }
        Err(registry_not_found(registry_ref))
    }

    fn registry_lock(&self, id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .registry_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks
            .entry(id.to_string())
            .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Syncs one registry's index (single-flight per id), honouring `If-None-Match`.
    /// Returns the row with `sync_error` set when the fetch or validation failed (the
    /// cached index is kept).
    pub async fn sync_registry(&self, registry_ref: &str) -> Result<RegistryRow, RouterError> {
        let row = self.registry_row(registry_ref)?;
        let lock = self.registry_lock(&row.id);
        let _guard = lock.lock().await;
        self.sync_registry_locked(&row).await
    }

    async fn sync_registry_locked(&self, row: &RegistryRow) -> Result<RegistryRow, RouterError> {
        let now = now_ms();
        let url = format!("{}/{}/raw/HEAD/registry.json", github_base_url(), row.repo);
        let budget = Duration::from_millis(self.registry_sync_ms.max(1) as u64);
        match github_fetch_conditional(&url, budget, REGISTRY_INDEX_MAX_BYTES, row.etag.as_deref())
            .await
        {
            Ok(response) if response.status == 304 => {
                self.db
                    .set_registry_not_modified(&row.id, now)
                    .map_err(store_internal)?;
            }
            Ok(response) if (200..300).contains(&response.status) => {
                let body = String::from_utf8_lossy(&response.body);
                match RegistryIndex::parse(&body, &row.repo) {
                    Ok(index) => {
                        let sha256 = naming::sha256_hex(&response.body);
                        self.db
                            .set_registry_sync_success(
                                &row.id,
                                &body,
                                response.etag.as_deref(),
                                &sha256,
                                index.plugins.len() as i64,
                                now,
                            )
                            .map_err(store_internal)?;
                    }
                    Err(detail) => {
                        self.db
                            .set_registry_sync_error(
                                &row.id,
                                &format!("invalid registry index: {detail}"),
                                now,
                            )
                            .map_err(store_internal)?;
                    }
                }
            }
            Ok(response) => {
                let mut message = crate::plugins::github_status_message(&url, response.status);
                if response.status == 404 {
                    message.push_str(" — push registry.json to the default branch");
                }
                self.db
                    .set_registry_sync_error(&row.id, &message, now)
                    .map_err(store_internal)?;
            }
            Err(error) => {
                let message = format!("could not download {url}: {error}");
                self.db
                    .set_registry_sync_error(&row.id, &message, now)
                    .map_err(store_internal)?;
            }
        }
        self.db
            .get_registry(&row.id)
            .map_err(store_internal)?
            .ok_or_else(|| registry_not_found(&row.id))
    }

    /// Whether a registry row is due for a background sync.
    pub fn registry_sync_due(&self, row: &RegistryRow, now: i64) -> bool {
        self.registry_sync_interval_s > 0
            && (row.synced_at == 0
                || now - row.synced_at >= self.registry_sync_interval_s.saturating_mul(1000))
    }

    /// One background pass: syncs every active registry whose `sync_interval_s` is due.
    pub async fn sync_due_registries(&self) {
        let now = now_ms();
        let rows = match self.db.list_registries() {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(error = %error, "registry sync loop: list registries failed");
                return;
            }
        };
        for row in rows {
            if !row.is_active() || !self.registry_sync_due(&row, now) {
                continue;
            }
            let lock = self.registry_lock(&row.id);
            let _guard = lock.lock().await;
            if let Err(error) = self.sync_registry_locked(&row).await {
                tracing::warn!(registry = %row.id, error = %error, "registry sync failed");
            }
        }
    }

    /// The default registry id (`[registries] default[0]`), if configured.
    pub(crate) fn default_registry_id(&self) -> Option<String> {
        let (owner, repo) = naming::parse_registry_id(self.registry_defaults.first()?)?;
        Some(naming::registry_id(&owner, &repo))
    }

    /// Resolves a registry install target (`registry:<id>` or
    /// `registry:<owner>/<repo>:<id>`) to its synced index entry: looks up the active
    /// registry row, syncs when never synced/stale (falling back to the cached index), and
    /// returns `(row, index, entry)`.
    pub async fn resolve_registry_plugin(
        &self,
        registry: Option<(String, String)>,
        plugin_id: &str,
    ) -> Result<(RegistryRow, RegistryIndex, RegistryPlugin), RouterError> {
        let registry_id = match registry {
            Some((owner, repo)) => naming::registry_id(&owner, &repo),
            None => self
                .default_registry_id()
                .ok_or_else(|| registry_not_found("(default)"))?,
        };
        let row = self
            .db
            .get_registry(&registry_id)
            .map_err(store_internal)?
            .filter(RegistryRow::is_active)
            .ok_or_else(|| registry_not_found(&registry_id))?;
        let now = now_ms();
        let stale = self.registry_sync_due(&row, now);
        let mut row = row;
        if row.synced_at == 0 || stale {
            row = self.sync_registry(&registry_id).await?;
        }
        let index = match &row.index_json {
            Some(text) => match RegistryIndex::parse(text, &row.repo) {
                Ok(index) => index,
                Err(detail) => {
                    return Err(RouterError::install_failed_hint(
                        "registry",
                        format!("registry {registry_id} has an invalid cached index: {detail}"),
                        "sync the registry with admin_registries_sync and retry",
                    )
                    .with_docs(RouterError::DOCS_INSTALL));
                }
            },
            None => {
                return Err(RouterError::install_failed_hint(
                    "registry",
                    format!(
                        "registry {registry_id} has no cached index and sync failed: {}",
                        row.sync_error.as_deref().unwrap_or("unknown error")
                    ),
                    "check network access to github.com or retry admin_registries_sync",
                )
                .with_docs(RouterError::DOCS_INSTALL));
            }
        };
        let entry = match index.plugins.iter().find(|entry| entry.id == plugin_id) {
            Some(entry) => entry.clone(),
            None => {
                let available: Vec<String> =
                    index.plugins.iter().map(|entry| entry.id.clone()).collect();
                return Err(RouterError::new(
                    ErrorKind::NotFound,
                    format!(
                        "plugin {plugin_id:?} is not in registry {registry_id} (available: {})",
                        if available.is_empty() {
                            "none".to_string()
                        } else {
                            available.join(", ")
                        }
                    ),
                )
                .with_details(json!({
                    "resource": "registry_plugin",
                    "id": plugin_id,
                    "registry": registry_id,
                }))
                .with_hint(format!(
                    "list the registry's plugins with admin_registries_plugins {registry_id}"
                )));
            }
        };
        Ok((row, index, entry))
    }

    #[admin_op(mcp = "admin_registries_list", method = "GET", path = "/registries")]
    /// Lists every plugin registry (default first), including removed rows.
    async fn registries_list(&self, _args: RegistriesListArgs) -> Result<Value, RouterError> {
        let rows = self.db.list_registries().map_err(store_internal)?;
        Ok(json!({
            "items": rows.iter().map(registry_json).collect::<Vec<_>>(),
        }))
    }

    #[admin_op(
        mcp = "admin_registries_get",
        method = "GET",
        path = "/registries/{registry_id}"
    )]
    /// Returns one registry by its canonical id.
    async fn registries_get(&self, args: RegistryIdArgs) -> Result<Value, RouterError> {
        let row = self.registry_row(&args.registry_id)?;
        Ok(registry_json(&row))
    }

    #[admin_op(mcp = "admin_registries_add", method = "POST", path = "/registries")]
    /// Adds a custom registry (`owner/repo` or `https://github.com/owner/repo`) and runs a
    /// first sync; re-activates a removed row.
    async fn registries_add(&self, args: RegistryAddArgs) -> Result<Value, RouterError> {
        let Some((owner, repo)) = naming::parse_registry_id(&args.source) else {
            return Err(RouterError::invalid_field_with(
                "source",
                format!(
                    "registry source must be owner/repo or https://github.com/owner/repo, got {:?}",
                    args.source
                ),
                "pass owner/repo (e.g. aimlapi/atomic-router-plugins)",
                Some("aimlapi/atomic-router-plugins"),
            )
            .with_docs(RouterError::DOCS_INSTALL));
        };
        let id = naming::registry_id(&owner, &repo);
        let repo_name = format!("{owner}/{repo}");
        let now = now_ms();
        match self.db.get_registry(&id).map_err(store_internal)? {
            Some(existing) if existing.is_active() => {
                return Err(RouterError::new(
                    ErrorKind::Conflict,
                    format!("registry {id} is already added"),
                )
                .with_details(json!({ "id": id }))
                .with_hint(
                    "sync it with admin_registries_sync or remove it with admin_registries_remove",
                ));
            }
            Some(_existing) => {
                self.db
                    .reactivate_registry(&id, now)
                    .map_err(store_internal)?;
            }
            None => {
                let row = RegistryRow {
                    id: id.clone(),
                    kind: "custom".to_string(),
                    state: "active".to_string(),
                    repo: repo_name,
                    index_json: None,
                    etag: None,
                    index_sha256: None,
                    plugin_count: 0,
                    synced_at: 0,
                    last_checked_at: 0,
                    sync_error: None,
                    added_at: now,
                    updated_at: now,
                };
                self.db.insert_registry(&row).map_err(store_internal)?;
            }
        }
        let row = self.sync_registry(&id).await?;
        Ok(registry_json(&row))
    }

    #[admin_op(
        mcp = "admin_registries_remove",
        method = "DELETE",
        path = "/registries/{registry_id}"
    )]
    /// Removes a registry: custom rows are deleted, default rows become `removed` (boot
    /// never re-seeds them).
    async fn registries_remove(&self, args: RegistryIdArgs) -> Result<Value, RouterError> {
        let row = self.registry_row(&args.registry_id)?;
        let now = now_ms();
        if row.is_default() {
            self.db
                .set_registry_removed(&row.id, now)
                .map_err(store_internal)?;
        } else {
            self.db.delete_registry(&row.id).map_err(store_internal)?;
        }
        Ok(json!({ "id": row.id, "state": "removed" }))
    }

    #[admin_op(
        mcp = "admin_registries_sync",
        method = "POST",
        path = "/registries/{registry_id}/sync"
    )]
    /// Fetches the registry index now (ETag conditional); returns the registry JSON with
    /// `sync_error` when the fetch or validation failed.
    async fn registries_sync(&self, args: RegistryIdArgs) -> Result<Value, RouterError> {
        let row = self.sync_registry(&args.registry_id).await?;
        Ok(registry_json(&row))
    }

    #[admin_op(
        mcp = "admin_registries_plugins",
        method = "GET",
        path = "/registries/{registry_id}/plugins"
    )]
    /// Lists the cached index entries of one registry with install/compatibility state.
    async fn registries_plugins(&self, args: RegistryIdArgs) -> Result<Value, RouterError> {
        let row = self.registry_row(&args.registry_id)?;
        let installed = self.db.list_plugins().map_err(store_internal)?;
        let items: Vec<Value> = match row.index_json.as_deref() {
            Some(text) => match RegistryIndex::parse(text, &row.repo) {
                Ok(index) => index
                    .plugins
                    .iter()
                    .map(|entry| registry_plugin_json(&row, entry, &installed))
                    .collect(),
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };
        Ok(json!({
            "registry": registry_json(&row),
            "items": items,
        }))
    }
}

/// The real `RegistryIndex` implementation consumed by the plugin update service
/// (D265, plan §2.6): for every active registry row, refresh when never synced or stale
/// (`[registries] sync_interval_s`) with one ETag conditional GET (304 reuses the cached
/// index), then expose the cached index entries as update candidates. A failing refresh
/// surfaces as a per-registry [`crate::plugin_updates::RegistryError`].
pub struct StoreRegistryIndex {
    control: std::sync::Weak<Control>,
}

impl StoreRegistryIndex {
    pub fn new(control: std::sync::Weak<Control>) -> Self {
        Self { control }
    }
}

impl crate::plugin_updates::RegistryIndex for StoreRegistryIndex {
    fn candidates<'a>(
        &'a self,
        refresh: bool,
    ) -> crate::plugin_updates::RegistryCandidatesFuture<'a> {
        Box::pin(async move {
            use crate::plugin_updates::{RegistryCandidate, RegistryError};
            let Some(control) = self.control.upgrade() else {
                return Vec::new();
            };
            let now = now_ms();
            let rows = match control.db.list_registries() {
                Ok(rows) => rows,
                Err(error) => {
                    return vec![Err(RegistryError::new(
                        "other",
                        None,
                        format!("store: {error}"),
                    ))];
                }
            };
            let mut out = Vec::new();
            for mut row in rows {
                if !row.is_active() {
                    continue;
                }
                if refresh && (row.synced_at == 0 || control.registry_sync_due(&row, now)) {
                    match control.sync_registry(&row.id).await {
                        Ok(updated) => row = updated,
                        Err(error) => {
                            out.push(Err(RegistryError::new(
                                registry_error_kind(&error.to_string()),
                                Some(row.id.clone()),
                                error.to_string(),
                            )));
                            continue;
                        }
                    }
                }
                if let Some(message) = row.sync_error.as_deref() {
                    out.push(Err(RegistryError::new(
                        registry_error_kind(message),
                        Some(row.id.clone()),
                        message.to_string(),
                    )));
                    continue;
                }
                let Some(text) = row.index_json.as_deref() else {
                    continue;
                };
                let index = match RegistryIndex::parse(text, &row.repo) {
                    Ok(index) => index,
                    Err(detail) => {
                        out.push(Err(RegistryError::new(
                            "invalid_index",
                            Some(row.id.clone()),
                            format!("invalid registry index: {detail}"),
                        )));
                        continue;
                    }
                };
                let candidates = index
                    .plugins
                    .iter()
                    .map(|entry| RegistryCandidate {
                        plugin_key: Some(format!("github:{}:{}", row.repo, entry.asset)),
                        asset: entry.asset.clone(),
                        version: entry.version.clone(),
                        source: format!("github:{}:{}:{}", row.repo, entry.version, entry.asset),
                        contract: Some(entry.contract.clone()),
                        sha256: Some(entry.sha256.clone()),
                        min_router_version: entry.min_router_version.clone(),
                        registry: row.id.clone(),
                    })
                    .collect();
                out.push(Ok(candidates));
            }
            out
        })
    }
}

fn registry_error_kind(message: &str) -> &'static str {
    if message.starts_with("invalid registry index:") {
        "invalid_index"
    } else if message.contains(" 404") {
        "not_found"
    } else if message.contains(" 429") {
        "rate_limited"
    } else {
        "network"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn valid_index() -> Value {
        json!({
            "schema": 1,
            "name": "test-registry",
            "plugins": [{
                "id": "openrouter",
                "name": "OpenRouter",
                "description": "Chat and embedding models",
                "author": "aimlapi",
                "homepage": "https://openrouter.ai",
                "category": "llm",
                "tags": ["chat", "embedding"],
                "version": "v0.1.0",
                "contract": "0.3.0",
                "min_router_version": "0.4.0",
                "asset": "atomic_router_provider_openrouter.wasm",
                "sha256": "3f0c1e9b2a7d4c8e5f60112233445566778899aabbccddeeff00112233445566",
                "size_bytes": 512345,
                "dependencies": []
            }]
        })
    }

    fn parse_ok(value: &Value) -> RegistryIndex {
        RegistryIndex::parse(&value.to_string(), "o/r").expect("valid index")
    }

    fn parse_err(value: &Value) -> String {
        RegistryIndex::parse(&value.to_string(), "o/r").expect_err("invalid index")
    }

    #[test]
    fn valid_index_parses_and_ignores_unknown_fields() {
        let mut value = valid_index();
        value["future_field"] = json!({ "anything": true });
        value["plugins"][0]["future"] = json!(1);
        let index = parse_ok(&value);
        assert_eq!(index.schema, 1);
        assert_eq!(index.name, "test-registry");
        assert_eq!(index.plugins.len(), 1);
        assert_eq!(index.plugins[0].id, "openrouter");
        assert_eq!(index.plugins[0].size_bytes, Some(512345));
        assert_eq!(index.plugins[0].dependencies, Vec::<String>::new());
        // name defaults to the repo name.
        let mut unnamed = valid_index();
        unnamed.as_object_mut().unwrap().remove("name");
        assert_eq!(parse_ok(&unnamed).name, "o/r");
    }

    #[test]
    fn schema_validation_errors() {
        let mut newer = valid_index();
        newer["schema"] = json!(2);
        assert_eq!(
            parse_err(&newer),
            "schema 2 is newer than this router supports (schema 1) — update atomic-router"
        );
        let mut bad = valid_index();
        bad["schema"] = json!(0);
        assert!(parse_err(&bad).contains("schema must be the integer 1"));
        let mut bad = valid_index();
        bad["schema"] = json!("1");
        assert!(parse_err(&bad).contains("schema must be the integer 1"));
        let mut missing = valid_index();
        missing.as_object_mut().unwrap().remove("plugins");
        assert!(parse_err(&missing).contains("plugins is required"));
    }

    #[test]
    fn plugin_field_validation_table() {
        let cases: Vec<(&str, Value, &str)> = vec![
            ("id regex", json!("OpenRouter"), ".id must match"),
            (
                "id mismatch",
                json!("fal"),
                ".id must equal the asset short name",
            ),
            (
                "dup id",
                json!("openrouter"),
                ".id \"openrouter\" is duplicated",
            ),
            ("name", json!(""), ".name is required"),
            (
                "name long",
                json!("x".repeat(65)),
                ".name must be at most 64 characters",
            ),
            ("description", json!(null), ".description must be a string"),
            (
                "description long",
                json!("x".repeat(201)),
                ".description must be at most 200 characters",
            ),
            (
                "author",
                json!("x".repeat(65)),
                ".author must be at most 64 characters",
            ),
            (
                "homepage",
                json!("http://x.com"),
                ".homepage must be an https:// URL",
            ),
            ("category", json!("LLM"), ".category must match"),
            ("tags", json!(["Upper"]), ".tags entries must match"),
            ("version", json!("0.1.0"), ".version must be a release tag"),
            ("contract", json!("0.3"), ".contract must be a version"),
            (
                "min_router_version",
                json!("not-semver"),
                ".min_router_version must be SemVer",
            ),
            ("asset", json!("widget.wasm"), ".asset must match"),
            ("sha256", json!("ABCD"), ".sha256 must be 64 lowercase hex"),
            (
                "size_bytes",
                json!(-1),
                ".size_bytes must be a non-negative integer",
            ),
            ("dependencies", json!([]), "unknown plugin id"),
        ];
        for (label, value, expected) in cases {
            let mut index = valid_index();
            if label == "id regex" {
                index["plugins"][0]["id"] = value.clone();
            } else if label == "id mismatch" {
                index["plugins"] = json!([{
                    "id": "fal",
                    "name": "Fal",
                    "description": "d",
                    "author": "a",
                    "version": "v0.1.0",
                    "contract": "0.3.0",
                    "asset": "atomic_router_provider_openrouter.wasm",
                    "sha256": "3f0c1e9b2a7d4c8e5f60112233445566778899aabbccddeeff00112233445566"
                }]);
            } else if label == "dup id" {
                let first = index["plugins"][0].clone();
                index["plugins"].as_array_mut().unwrap().push(first);
            } else if label == "dependencies" {
                index["plugins"][0]["dependencies"] = json!(["missing"]);
            } else {
                let field = match label {
                    "name long" => "name",
                    "description long" => "description",
                    other => other,
                };
                index["plugins"][0][field] = value.clone();
            }
            let error = match RegistryIndex::parse(&index.to_string(), "o/r") {
                Ok(index) => panic!("{label}: unexpectedly parsed: {index:?}"),
                Err(error) => error,
            };
            assert!(
                error.contains(expected),
                "{label}: {error:?} should contain {expected:?}"
            );
        }
        // Too many plugins.
        let mut many = valid_index();
        let plugins = many["plugins"].as_array().unwrap().clone();
        many["plugins"] = json!(vec![plugins[0].clone(); 257]);
        assert!(parse_err(&many).contains("at most 256 entries"));
        // Unknown dependency id in an otherwise valid shape.
        let mut dep = valid_index();
        dep["plugins"][0]["dependencies"] = json!(["jobs"]);
        assert!(parse_err(&dep).contains("unknown plugin id \"jobs\""));
    }

    #[test]
    fn per_plugin_tag_versions_parse_and_match_the_plugin_id() {
        let mut index = valid_index();
        index["plugins"][0]["version"] = json!("openrouter-v0.2.0");
        index["plugins"][0]["min_router_version"] = json!("0.7.0");
        let parsed = parse_ok(&index);
        assert_eq!(parsed.plugins[0].version, "openrouter-v0.2.0");
        assert_eq!(
            parse_installed_version(Some("openrouter-v0.2.0"))
                .unwrap()
                .to_string(),
            "0.2.0"
        );

        // The prefix must be this entry's plugin id.
        let mut mismatched = valid_index();
        mismatched["plugins"][0]["version"] = json!("fal-v0.2.0");
        let error = parse_err(&mismatched);
        assert!(
            error.contains(".version must be a release tag openrouter-v1.2.3"),
            "{error:?}"
        );

        // Legacy plain vX.Y.Z tags still parse; garbage still does not.
        assert!(parse_ok(&valid_index()).plugins[0].version == "v0.1.0");
        assert_eq!(
            parse_installed_version(Some("v0.2.0-rc.1"))
                .unwrap()
                .to_string(),
            "0.2.0-rc.1"
        );
        assert_eq!(
            parse_installed_version(Some("0.2.0")).unwrap().to_string(),
            "0.2.0"
        );
        assert!(parse_installed_version(Some("openrouter-0.2.0")).is_none());
        assert!(parse_installed_version(None).is_none());
        assert!(parse_installed_version(Some("not a version")).is_none());
    }

    #[test]
    fn valid_index_with_jobs_dependency_passes() {
        let mut index = valid_index();
        let jobs = json!({
            "id": "jobs",
            "name": "Jobs",
            "description": "Job-search workflow tools",
            "author": "aimlapi",
            "version": "v0.1.0",
            "contract": "0.3.0",
            "min_router_version": "0.4.0",
            "asset": "atomic_router_provider_jobs.wasm",
            "sha256": "9a8b7c6d5e4f30211203f4e5d6c7b8a9900a1b2c3d4e5f60718293a4b5c6d7e8",
            "dependencies": ["openrouter"]
        });
        index["plugins"].as_array_mut().unwrap().push(jobs);
        let parsed = parse_ok(&index);
        assert_eq!(parsed.plugins.len(), 2);
        assert_eq!(
            parsed.plugins[1].dependencies,
            vec!["openrouter".to_string()]
        );
    }
}
