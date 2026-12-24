//! Plugin admin operations: list, install, get, remove, refresh (data-shapes §6 ops 1–5;
//! D77, D84, D99, D105, D107, D109).

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_catalog as catalog;
use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_provider_host::{DescribeResult, HostError};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::surface::{PluginSource, PluginStatus};
use atomic_router_shared::validate::validate_setting_value;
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

pub(crate) fn plugin_json(plugin: &PluginRow) -> Value {
    json!({
        "id": plugin.id,
        "plugin_key": plugin.plugin_key,
        "slug": plugin.slug,
        "source": plugin.source.as_str(),
        "source_ref": plugin.source_ref,
        "version": plugin.version,
        "sha256": plugin.sha256,
        "status": plugin.status.as_str(),
        "status_error": plugin.status_error,
        "contract": plugin.contract,
        "hosts": plugin.hosts,
        "installed_at": plugin.installed_at,
        "updated_at": plugin.updated_at,
        "described_at": plugin.described_at,
    })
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

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginIdArgs {
    #[arg(path)]
    pub plugin_id: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsInstallArgs {
    #[arg(body)]
    pub source: String,
    #[arg(body)]
    pub settings: Option<BTreeMap<String, String>>,
}

enum ParsedSource {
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

fn parse_source(source: &str) -> Result<ParsedSource, RouterError> {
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

fn github_base_url() -> String {
    std::env::var("ATOMIC_ROUTER_GITHUB_BASE_URL")
        .unwrap_or_else(|_| "https://github.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

impl Control {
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
                let client = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::limited(10))
                    .build()
                    .map_err(|error| RouterError::install_failed("fetch", error.to_string()))?;
                let remaining = deadline.saturating_duration_since(Instant::now());
                let response = tokio::time::timeout(remaining, client.get(&url).send())
                    .await
                    .map_err(|_| RouterError::install_failed("fetch", "github fetch timed out"))?
                    .map_err(|error| {
                        RouterError::install_failed("fetch", format!("GET {url}: {error}"))
                    })?;
                if !response.status().is_success() {
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!("GET {url} returned {}", response.status()),
                    ));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                let bytes = tokio::time::timeout(remaining, response.bytes())
                    .await
                    .map_err(|_| RouterError::install_failed("fetch", "github fetch timed out"))?
                    .map_err(|error| {
                        RouterError::install_failed("fetch", format!("GET {url}: {error}"))
                    })?
                    .to_vec();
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
        Ok(json!({
            "items": plugins.iter().map(plugin_json).collect::<Vec<_>>(),
        }))
    }

    #[admin_op(
        mcp = "admin_plugins_get",
        method = "GET",
        path = "/plugins/{plugin_id}"
    )]
    /// Returns one plugin with its descriptor view and setting descriptors.
    async fn plugins_get(&self, args: PluginIdArgs) -> Result<Value, RouterError> {
        let plugin = self
            .db
            .get_plugin(&args.plugin_id)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("plugin", &args.plugin_id))?;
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
            "plugin": plugin_json(&plugin),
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
        let now = now_ms();
        let parsed = parse_source(source)?;
        let key = parsed.key().to_string();
        let slug = naming::slug(&key);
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
        if let Err(error) = std::fs::create_dir_all(&data_dir) {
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
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&module_path, &bytes).map_err(|error| {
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
                };
                self.db
                    .apply_plugin_incompatible(&plugin)
                    .map_err(store_internal)?;
                Ok(plugin_json(&plugin))
            }
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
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
                };
                let previous_module = if previous.is_some() {
                    std::fs::read(&module_path).ok()
                } else {
                    None
                };
                if let Some(parent) = module_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| {
                        RouterError::install_failed("fetch", format!("create plugin dir: {error}"))
                    })?;
                }
                if let Err(error) = std::fs::write(&module_path, &bytes) {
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
                            let _ = std::fs::write(&module_path, bytes);
                        }
                        None => {
                            let _ = std::fs::remove_file(&module_path);
                        }
                    }
                    return Err(store_internal(error));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                match self
                    .host
                    .install(&key, &bytes, &data_dir, &hosts, remaining)
                    .await
                {
                    Ok(()) => Ok(plugin_json(&plugin)),
                    Err(error) => {
                        let message = error.to_string();
                        if let Some(state) = &previous_state {
                            let _ = self.db.restore_plugin(state);
                            match &previous_module {
                                Some(bytes) => {
                                    let _ = std::fs::write(&module_path, bytes);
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
    /// Removes a plugin: record, catalog rows, module and data directory.
    async fn plugins_remove(&self, args: PluginIdArgs) -> Result<Value, RouterError> {
        self.remove_plugin(&args.plugin_id).await
    }

    /// Removes one plugin by `plugins.id` or `plugins.plugin_key`.
    pub async fn remove_plugin(&self, plugin_id: &str) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        let plugin = self
            .db
            .get_plugin(plugin_id)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("plugin", plugin_id))?;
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
    /// Re-describes a plugin and rebuilds its catalog.
    async fn plugins_refresh(&self, args: PluginIdArgs) -> Result<Value, RouterError> {
        self.refresh_plugin(&args.plugin_id).await
    }

    /// Re-describes one plugin by `plugins.id` or `plugins.plugin_key` (admin refresh and
    /// the boot describe of active plugins).
    pub async fn refresh_plugin(&self, plugin_id: &str) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        let now = now_ms();
        let plugin = self
            .db
            .get_plugin(plugin_id)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("plugin", plugin_id))?;
        if plugin.status == PluginStatus::Incompatible {
            return Ok(plugin_json(&plugin));
        }
        let module_path = self
            .managed_dir
            .join("plugins")
            .join(&plugin.slug)
            .join("module.wasm");
        let wasm = std::fs::read(&module_path).map_err(|error| {
            RouterError::new(
                ErrorKind::Internal,
                format!("read {}: {error}", module_path.display()),
            )
        })?;
        let data_dir = atomic_router_provider_host::data_dir(&self.managed_dir, &plugin.slug);
        let _ = std::fs::create_dir_all(&data_dir);
        match self
            .host
            .describe(&plugin.plugin_key, &wasm, &data_dir, &plugin.hosts)
            .await
        {
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
                match catalog::prepare(&self.db, &plugin.plugin_key, &descriptor_json, now) {
                    Ok(prepared) => {
                        let mut updated = plugin.clone();
                        updated.status = PluginStatus::Active;
                        updated.status_error = None;
                        updated.updated_at = now;
                        updated.described_at = now;
                        updated.hosts = hosts_from(&descriptor_json);
                        if let Some(contract) =
                            descriptor_json.get("contract").and_then(Value::as_str)
                        {
                            updated.contract = contract.to_string();
                        }
                        updated.sha256 = naming::sha256_hex(&wasm);
                        catalog::write_catalog(&self.db, &updated, &prepared)?;
                        Ok(plugin_json(&updated))
                    }
                    Err(error) => {
                        self.mark_plugin_error(&plugin, &error.to_string(), now)?;
                        Err(error)
                    }
                }
            }
            Ok(DescribeResult::Incompatible { message, .. }) => {
                self.mark_plugin_error(&plugin, &format!("contract mismatch: {message}"), now)?;
                Ok(plugin_json(
                    &self
                        .db
                        .get_plugin(&plugin.plugin_key)
                        .map_err(store_internal)?
                        .unwrap_or(plugin),
                ))
            }
            Err(error) => {
                self.mark_plugin_error(&plugin, &error.to_string(), now)?;
                Ok(plugin_json(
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
}
