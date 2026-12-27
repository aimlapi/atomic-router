//! Admin REST plane under `/api/v1/admin` (D63, D79): the `Control` state, all 40 admin
//! operations as annotated functions, the bearer token check and the axum router.

pub mod aliases;
pub mod analytics;
pub mod auth;
pub mod connect;
pub mod models;
pub mod oauth;
pub mod ops;
pub mod plugin_updates;
pub mod plugins;
pub mod records;
pub mod registries;
pub mod router;
pub mod settings;
pub mod tools;
pub mod update;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use atomic_router_provider_host::{DescribeResult, HostError, ProviderHost};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::surface::{PluginSource, PluginStatus};
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;
use axum::Router;
use serde_json::{Value, json};

pub use router::router;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// D199: creates a private directory (`0700`, Unix; `create_dir_all` elsewhere) so plugin
/// module and `/data` directories are never group/world accessible.
pub(crate) fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

/// D199/M-2: writes a file with mode `0600` atomically: a unique temp file in the same
/// directory is written, chmodded and renamed over `path` (no torn reads of `module.wasm`).
pub(crate) fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp = path.with_file_name(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, bytes)?;
        }
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// D199: tightens a directory tree (`0700` dirs, `0600` files), skipping symlinks.
pub(crate) fn tighten_dir_tree(dir: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fn chmod(path: &std::path::Path, mode: u32) {
            let Ok(meta) = std::fs::symlink_metadata(path) else {
                return;
            };
            if meta.file_type().is_symlink() {
                return;
            }
            if meta.permissions().mode() & 0o777 != mode {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
            }
        }
        fn walk(dir: &std::path::Path, depth: usize) {
            if depth > 4 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    chmod(&path, 0o700);
                    walk(&path, depth + 1);
                } else if meta.is_file() {
                    chmod(&path, 0o600);
                }
            }
        }
        chmod(dir, 0o700);
        walk(dir, 0);
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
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

/// Shared admin state: the store, the provider host and the boot-time limits.
pub struct Control {
    pub db: Arc<Db>,
    pub host: Arc<ProviderHost>,
    pub managed_dir: PathBuf,
    pub admin_token: String,
    pub max_plugin_bytes: u64,
    pub refresh_min_interval_ms: u64,
    /// Request body cap for admin REST POST/PUT (`limits.body_limit_bytes`, D115).
    pub body_limit_bytes: usize,
    /// Spend cap in USD for `budget_period` (`0.0` = unlimited, D141).
    pub budget_usd: f64,
    /// Budget window: `day`, `month` or `total` (D141).
    pub budget_period: String,
    /// Micro-USD spend queued in the telemetry writer, not yet persisted (D142).
    pub pending_spend_micros: Arc<AtomicU64>,
    /// Serializes plugin lifecycle mutations (install / update / remove / refresh).
    pub lifecycle: Arc<tokio::sync::Mutex<()>>,
    /// The listener addresses actually bound at boot (`admin_connect_info`, D190).
    pub listen: connect::ListenAddrs,
    /// Number of configured `[auth] data_tokens` entries (never the values; D136, D190).
    pub data_tokens_count: usize,
    /// `[mcp] require_token` (D211): the MCP plane requires a configured data token.
    pub mcp_requires_token: bool,
    /// Wake handle of the background `catalog_sync_loop` (D185); set by the composition root.
    catalog_wake: std::sync::OnceLock<Arc<tokio::sync::Notify>>,
    /// Self-update service (D247); `None` in tests / when not wired.
    pub update: Option<Arc<atomic_router_update::UpdateService>>,
    /// `[registries] default` (D261); `[0]` is the default registry.
    pub(crate) registry_defaults: Vec<String>,
    /// `[registries] sync_interval_s` (0 = manual only, D261).
    pub(crate) registry_sync_interval_s: i64,
    /// `[timeouts] registry_sync_ms` (D261).
    pub(crate) registry_sync_ms: i64,
    /// Single-flight locks per registry id (D261).
    registry_locks:
        std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Host-managed OAuth manager (D271); `None` in tests / when not wired.
    pub oauth: Option<Arc<atomic_router_oauth::OauthManager>>,
    /// Plugin update service (D265); `None` when not wired (ops report disabled).
    pub plugin_updates: Option<Arc<plugin_updates::PluginUpdates>>,
}

impl Control {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Db>,
        host: Arc<ProviderHost>,
        managed_dir: PathBuf,
        admin_token: String,
        max_plugin_bytes: u64,
        refresh_min_interval_ms: u64,
        body_limit_bytes: usize,
        budget_usd: f64,
        budget_period: String,
        pending_spend_micros: Arc<AtomicU64>,
    ) -> Self {
        Self {
            db,
            host,
            managed_dir,
            admin_token,
            max_plugin_bytes,
            refresh_min_interval_ms,
            body_limit_bytes,
            budget_usd,
            budget_period,
            pending_spend_micros,
            lifecycle: Arc::new(tokio::sync::Mutex::new(())),
            listen: connect::ListenAddrs::default(),
            data_tokens_count: 0,
            mcp_requires_token: false,
            catalog_wake: std::sync::OnceLock::new(),
            update: None,
            registry_defaults: vec!["github:aimlapi/atomic-router-plugins".to_string()],
            registry_sync_interval_s: 21600,
            registry_sync_ms: 15000,
            registry_locks: std::sync::Mutex::new(std::collections::HashMap::new()),
            oauth: None,
            plugin_updates: None,
        }
    }

    /// Sets the `[registries]` config and `[timeouts] registry_sync_ms` (D261).
    pub fn with_registries(
        mut self,
        default: Vec<String>,
        sync_interval_s: i64,
        registry_sync_ms: i64,
    ) -> Self {
        self.registry_defaults = default;
        self.registry_sync_interval_s = sync_interval_s;
        self.registry_sync_ms = registry_sync_ms;
        self
    }

    /// Attaches the self-update service (D247); called once at boot by the composition root.
    pub fn with_update(mut self, update: Arc<atomic_router_update::UpdateService>) -> Self {
        self.update = Some(update);
        self
    }

    /// Attaches the host-managed OAuth manager (D271); called once at boot.
    pub fn with_oauth(mut self, oauth: Arc<atomic_router_oauth::OauthManager>) -> Self {
        self.oauth = Some(oauth);
        self
    }

    /// Attaches the plugin update service (D265); called once at boot.
    pub fn with_plugin_updates(mut self, updates: Arc<plugin_updates::PluginUpdates>) -> Self {
        self.plugin_updates = Some(updates);
        self
    }

    /// Sets the bound listener addresses and the `[auth] data_tokens` count used by
    /// `admin_connect_info` (D190). Called once at boot; a test-built `Control` keeps the
    /// default loopback addresses and any-key mode.
    pub fn with_connect(
        mut self,
        listen: connect::ListenAddrs,
        data_tokens_count: usize,
        mcp_requires_token: bool,
    ) -> Self {
        self.listen = listen;
        self.data_tokens_count = data_tokens_count;
        self.mcp_requires_token = mcp_requires_token;
        self
    }

    /// The lifecycle mutex shared with the background `catalog_sync_loop` (D147).
    pub fn lifecycle_handle(&self) -> Arc<tokio::sync::Mutex<()>> {
        self.lifecycle.clone()
    }

    /// Registers the background `catalog_sync_loop` wake handle (D185).
    pub fn set_catalog_wake(&self, wake: Arc<tokio::sync::Notify>) {
        let _ = self.catalog_wake.set(wake);
    }

    /// Wakes the background `catalog_sync_loop` for an immediate due-check (D185).
    pub(crate) fn wake_catalog_sync(&self) {
        if let Some(wake) = self.catalog_wake.get() {
            wake.notify_one();
        }
    }

    /// Installs a plugin from already-fetched wasm bytes — the fresh-install path used by
    /// boot default plugins (`[plugins] default`, D43, D77, D99). `hook_budget` is the
    /// remaining part of `install_ms` for the `install()` hook (the caller spent the rest
    /// on the fetch). Admin installs go through `install_source` (`plugins.rs`).
    pub async fn install_bytes(
        &self,
        source: &str,
        bytes: Vec<u8>,
        hook_budget: Duration,
    ) -> Result<Value, RouterError> {
        self.install_bytes_with_expected(source, bytes, hook_budget, &Default::default())
            .await
    }

    /// [`Self::install_bytes`] with registry `expected_sha256` values for the dependency
    /// closure (D261 boot registry expansion).
    pub async fn install_bytes_with_expected(
        &self,
        source: &str,
        bytes: Vec<u8>,
        hook_budget: Duration,
        expected_sha256: &std::collections::HashMap<String, String>,
    ) -> Result<Value, RouterError> {
        let _lifecycle = self.lifecycle.lock().await;
        let now = plugins::now_ms();
        let deadline = std::time::Instant::now() + hook_budget;
        let source = source.trim();
        let parsed = plugins::parse_source(source)?;
        let parsed = plugins::resolve_latest_source(parsed, deadline).await?;
        let (id, key, source_ref, version, plugin_source) = match &parsed {
            plugins::ParsedSource::Github { id, key, tag, .. } => (
                id.clone(),
                key.clone(),
                id.clone(),
                Some(tag.clone()),
                PluginSource::Github,
            ),
            plugins::ParsedSource::Local { key, path } => (
                key.clone(),
                key.clone(),
                path.clone(),
                None,
                PluginSource::Local,
            ),
            _ => {
                return Err(RouterError::invalid_field(
                    "source",
                    format!("source {source:?} must resolve to a GitHub id or local path here"),
                )
                .with_hint("use admin_plugins_install for registry: sources")
                .with_docs(RouterError::DOCS_INSTALL));
            }
        };
        let slug = naming::slug(&key);
        let all = self.db.list_plugins().map_err(store_internal)?;
        if let Some(other) = all
            .iter()
            .find(|plugin| plugin.slug == slug && plugin.plugin_key != key)
        {
            return Err(RouterError::conflict_slug(other.slug.clone()));
        }
        // L-6: mirror `install_source_locked`'s snapshot so an update through this path
        // rolls back to the previous record/catalog/module on a hook failure.
        let previous = all.iter().find(|plugin| plugin.plugin_key == key).cloned();
        let previous_state = if previous.is_some() {
            self.db.snapshot_plugin(&key).map_err(store_internal)?
        } else {
            None
        };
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
                "bytes": bytes.len() as u64,
                "limit": self.max_plugin_bytes,
            }))
            .with_docs(RouterError::DOCS_INSTALL));
        }
        let sha256 = naming::sha256_hex(&bytes);
        let plugin_dir = self.managed_dir.join("plugins").join(&slug);
        let data_dir = plugin_dir.join("data");
        let module_path = plugin_dir.join("module.wasm");
        let plugin_dir_existed = plugin_dir.exists();
        let data_existed = data_dir.exists();
        if let Err(error) = create_private_dir(&data_dir) {
            return Err(RouterError::install_failed(
                "fetch",
                format!("create {}: {error}", data_dir.display()),
            ));
        }
        let cleanup_new_data = || {
            if !plugin_dir_existed {
                let _ = std::fs::remove_dir_all(&plugin_dir);
            } else if !data_existed {
                let _ = std::fs::remove_dir_all(&data_dir);
            }
        };
        let describe = self.host.describe(&key, &bytes, &data_dir, &[]).await;
        match describe {
            Err(error) => {
                cleanup_new_data();
                if let plugins::ParsedSource::Local { path, .. } = &parsed {
                    return Err(RouterError::invalid_field_with(
                        "source",
                        format!("local plugin {path} is not a valid wasm component: {error}"),
                        "make sure it is a wasm32-wasip2 component built for the provider contract (cargo build --release --target wasm32-wasip2)",
                        Some("file:/abs/atomic_router_provider_aimlapi.wasm"),
                    )
                    .with_docs(RouterError::DOCS_INSTALL));
                }
                let stage = if matches!(error, HostError::NotComponent(_)) {
                    "fetch"
                } else {
                    "describe"
                };
                let contract = plugins::host_contract_version();
                let tag = match &parsed {
                    plugins::ParsedSource::Github { tag, .. } => tag.clone(),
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
                if previous.is_some() {
                    // Update mode (report §6.4): never clobber the working plugin's
                    // settings, operator prices, catalog rows or module via
                    // `apply_plugin_incompatible`; keep the previous version and reject
                    // the incompatible candidate.
                    cleanup_new_data();
                    return Err(RouterError::new(
                        ErrorKind::Conflict,
                        format!(
                            "downloaded {} is built for {contract}, expected {}; the previous version was kept",
                            version.as_deref().unwrap_or("update"),
                            atomic_router_provider_host::bindings::CONTRACT
                        ),
                    )
                    .with_details(serde_json::json!({
                        "reason": "incompatible",
                        "requires_contract": contract,
                    })));
                }
                if let Some(parent) = module_path.parent()
                    && let Err(error) = create_private_dir(parent)
                {
                    cleanup_new_data();
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!("create plugin dir: {error}"),
                    ));
                }
                if let Err(error) = write_private_file(&module_path, &bytes) {
                    cleanup_new_data();
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!("write module: {error}"),
                    ));
                }
                // The incompatible record keeps module.wasm; drop the data dir only when this
                // install created it (an update keeps the existing data dir, D80).
                if !data_existed {
                    let _ = std::fs::remove_dir_all(&data_dir);
                }
                let plugin = PluginRow {
                    id,
                    plugin_key: key.clone(),
                    slug,
                    source: plugin_source,
                    source_ref,
                    version,
                    sha256,
                    status: PluginStatus::Incompatible,
                    status_error: Some(message),
                    contract,
                    hosts: vec![],
                    installed_at: now,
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
                self.host.unload(&key);
                Ok(plugins::plugin_json_single(
                    &self.db,
                    &self.managed_dir,
                    &plugin,
                ))
            }
            Ok(DescribeResult::Descriptor(descriptor_json)) => {
                if let Err(error) = self
                    .ensure_dependencies_locked(
                        &parsed,
                        &descriptor_json,
                        deadline,
                        expected_sha256,
                    )
                    .await
                {
                    cleanup_new_data();
                    return Err(error);
                }
                let prepared =
                    match atomic_router_catalog::prepare(&self.db, &key, &descriptor_json, now) {
                        Ok(prepared) => prepared,
                        Err(error) => {
                            cleanup_new_data();
                            return Err(error);
                        }
                    };
                let hosts = hosts_from(&descriptor_json);
                let contract = descriptor_json
                    .get("contract")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let (descriptor_hash, descriptor_json_text) =
                    atomic_router_catalog::descriptor_snapshot(&descriptor_json);
                let plugin = PluginRow {
                    id,
                    plugin_key: key.clone(),
                    slug,
                    source: plugin_source,
                    source_ref,
                    version,
                    sha256,
                    status: PluginStatus::Active,
                    status_error: None,
                    contract,
                    hosts: hosts.clone(),
                    installed_at: previous
                        .as_ref()
                        .map(|plugin| plugin.installed_at)
                        .unwrap_or(now),
                    updated_at: now,
                    described_at: now,
                    dependencies: atomic_router_catalog::dependencies_from(&descriptor_json),
                    catalog_ttl_s: atomic_router_catalog::catalog_ttl_s_from(&descriptor_json),
                    synced_at: 0,
                    sync_error: None,
                    descriptor_hash,
                    descriptor_json: Some(descriptor_json_text),
                };
                let previous_module = if previous.is_some() {
                    std::fs::read(&module_path).ok()
                } else {
                    None
                };
                if let Some(parent) = module_path.parent()
                    && let Err(error) = create_private_dir(parent)
                {
                    cleanup_new_data();
                    return Err(RouterError::install_failed(
                        "fetch",
                        format!("create plugin dir: {error}"),
                    ));
                }
                if let Err(error) = write_private_file(&module_path, &bytes) {
                    cleanup_new_data();
                    return Err(RouterError::install_failed(
                        "fetch",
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
                    match &previous_module {
                        Some(bytes) => {
                            let _ = write_private_file(&module_path, bytes);
                        }
                        None => {
                            let _ = std::fs::remove_file(&module_path);
                        }
                    }
                    if let Some(state) = &previous_state {
                        let _ = self.db.restore_plugin(state);
                    } else {
                        let _ = self.db.delete_plugin(&key);
                        cleanup_new_data();
                    }
                    self.host.unload(&key);
                    return Err(store_internal(error));
                }
                self.host.unload(&key);
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                match self
                    .host
                    .install(&key, &bytes, &data_dir, &hosts, remaining)
                    .await
                {
                    Ok(()) => {
                        tighten_dir_tree(&data_dir);
                        self.remember_install_oauth(&key, &descriptor_json)?;
                        // M-5: a dynamic plugin no longer blocks install on `sync()`; it is
                        // marked due (`synced_at = 0`) and the background sync loop is woken.
                        if plugin.catalog_ttl_s > 0 {
                            self.db.set_plugin_synced(&key, 0).map_err(store_internal)?;
                            self.wake_catalog_sync();
                        }
                        Ok(plugins::plugin_json_single(
                            &self.db,
                            &self.managed_dir,
                            &plugin,
                        ))
                    }
                    Err(error) => {
                        if let Some(state) = &previous_state {
                            let _ = self.db.restore_plugin(state);
                            match &previous_module {
                                Some(bytes) => {
                                    let _ = write_private_file(&module_path, bytes);
                                }
                                None => {
                                    let _ = std::fs::remove_file(&module_path);
                                }
                            }
                        } else {
                            let _ = self.db.delete_plugin(&key);
                            let _ = std::fs::remove_file(&module_path);
                            cleanup_new_data();
                        }
                        self.host.unload(&key);
                        Err(RouterError::install_failed_hint(
                            "install",
                            format!("install hook failed for {key}: {error}"),
                            "check the plugin's settings/upstream and retry",
                        )
                        .with_docs(RouterError::DOCS_INSTALL))
                    }
                }
            }
        }
    }

    /// The admin token file path (`<managed_dir>/admin.token`).
    pub fn admin_token_path(&self) -> PathBuf {
        self.managed_dir.join("admin.token")
    }

    /// The current admin token: re-read from `<managed_dir>/admin.token` on every call
    /// (rotation is live, D136). Fails closed (S-03): a missing, unreadable or invalid
    /// file yields `None`, so admin requests are 401 until `atomic-router
    /// rotate-admin-token` writes a valid token — never the stale boot token.
    pub fn current_admin_token(&self) -> Option<String> {
        let path = self.admin_token_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let token = text.trim();
                if crate::auth::valid_token(token) {
                    Some(token.to_string())
                } else {
                    tracing::warn!(
                        path = %path.display(),
                        "admin token file is invalid; admin auth fails closed until `atomic-router rotate-admin-token` writes a valid token"
                    );
                    None
                }
            }
            Err(error) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %error,
                    "cannot read admin token file; admin auth fails closed until `atomic-router rotate-admin-token` writes a valid token"
                );
                None
            }
        }
    }

    /// Constant-time match of a presented admin token against [`Self::current_admin_token`];
    /// `false` when the token file is missing/unreadable/invalid (S-03).
    pub fn admin_token_matches(&self, presented: &str) -> bool {
        match self.current_admin_token() {
            Some(token) => crate::auth::tokens_equal(&token, presented),
            None => false,
        }
    }

    /// Registers every admin op route on `router` (state `Arc<Control>`).
    pub(crate) fn routes(router: Router<Arc<Control>>) -> Router<Arc<Control>> {
        let router = Self::__admin_op_plugins_list_route(router);
        let router = Self::__admin_op_plugins_install_route(router);
        let router = Self::__admin_op_plugins_get_route(router);
        let router = Self::__admin_op_plugins_remove_route(router);
        let router = Self::__admin_op_plugins_refresh_route(router);
        let router = Self::__admin_op_settings_list_route(router);
        let router = Self::__admin_op_settings_set_route(router);
        let router = Self::__admin_op_aliases_list_route(router);
        let router = Self::__admin_op_aliases_set_route(router);
        let router = Self::__admin_op_aliases_remove_route(router);
        let router = Self::__admin_op_models_list_route(router);
        let router = Self::__admin_op_models_set_price_route(router);
        let router = Self::__admin_op_models_reset_price_route(router);
        let router = Self::__admin_op_tools_list_route(router);
        let router = Self::__admin_op_tools_search_route(router);
        let router = Self::__admin_op_tools_set_price_route(router);
        let router = Self::__admin_op_tools_reset_price_route(router);
        let router = Self::__admin_op_records_list_route(router);
        let router = Self::__admin_op_records_get_route(router);
        let router = Self::__admin_op_connect_info_route(router);
        let router = Self::__admin_op_update_info_route(router);
        let router = Self::__admin_op_update_check_route(router);
        let router = Self::__admin_op_update_apply_route(router);
        let router = Self::__admin_op_update_ignore_route(router);
        let router = Self::__admin_op_analytics_query_route(router);
        let router = Self::__admin_op_plugins_updates_route(router);
        let router = Self::__admin_op_plugins_updates_check_route(router);
        let router = Self::__admin_op_plugins_update_route(router);
        let router = Self::__admin_op_plugins_update_all_route(router);
        let router = Self::__admin_op_registries_list_route(router);
        let router = Self::__admin_op_registries_get_route(router);
        let router = Self::__admin_op_registries_add_route(router);
        let router = Self::__admin_op_registries_remove_route(router);
        let router = Self::__admin_op_registries_sync_route(router);
        let router = Self::__admin_op_registries_plugins_route(router);
        let router = Self::__admin_op_plugin_oauth_start_route(router);
        let router = Self::__admin_op_plugin_oauth_status_route(router);
        let router = Self::__admin_op_plugin_oauth_complete_route(router);
        let router = Self::__admin_op_plugin_oauth_disconnect_route(router);
        Self::__admin_op_plugin_oauth_cancel_route(router)
    }

    /// Metadata of all 40 admin operations (data-shapes §6), in table order: the MCP
    /// admin tool name, REST method/path, description (doc comment) and flat input schema.
    pub fn admin_ops() -> Vec<router::AdminOpMeta> {
        vec![
            Self::__admin_op_plugins_list_meta(),
            Self::__admin_op_plugins_get_meta(),
            Self::__admin_op_plugins_install_meta(),
            Self::__admin_op_plugins_remove_meta(),
            Self::__admin_op_plugins_refresh_meta(),
            Self::__admin_op_settings_list_meta(),
            Self::__admin_op_settings_set_meta(),
            Self::__admin_op_aliases_list_meta(),
            Self::__admin_op_aliases_set_meta(),
            Self::__admin_op_aliases_remove_meta(),
            Self::__admin_op_models_list_meta(),
            Self::__admin_op_models_set_price_meta(),
            Self::__admin_op_models_reset_price_meta(),
            Self::__admin_op_tools_list_meta(),
            Self::__admin_op_tools_search_meta(),
            Self::__admin_op_tools_set_price_meta(),
            Self::__admin_op_tools_reset_price_meta(),
            Self::__admin_op_records_list_meta(),
            Self::__admin_op_records_get_meta(),
            Self::__admin_op_connect_info_meta(),
            Self::__admin_op_update_info_meta(),
            Self::__admin_op_update_check_meta(),
            Self::__admin_op_update_apply_meta(),
            Self::__admin_op_update_ignore_meta(),
            Self::__admin_op_analytics_query_meta(),
            Self::__admin_op_plugins_updates_meta(),
            Self::__admin_op_plugins_updates_check_meta(),
            Self::__admin_op_plugins_update_meta(),
            Self::__admin_op_plugins_update_all_meta(),
            Self::__admin_op_registries_list_meta(),
            Self::__admin_op_registries_get_meta(),
            Self::__admin_op_registries_add_meta(),
            Self::__admin_op_registries_remove_meta(),
            Self::__admin_op_registries_sync_meta(),
            Self::__admin_op_registries_plugins_meta(),
            Self::__admin_op_plugin_oauth_start_meta(),
            Self::__admin_op_plugin_oauth_status_meta(),
            Self::__admin_op_plugin_oauth_complete_meta(),
            Self::__admin_op_plugin_oauth_disconnect_meta(),
            Self::__admin_op_plugin_oauth_cancel_meta(),
        ]
    }

    /// Calls one admin op from its MCP tool name with the flat JSON argument object;
    /// `None` when no admin op has that name (data-shapes §6, D93).
    pub async fn call_admin_op(
        &self,
        mcp: &str,
        args: serde_json::Value,
    ) -> Option<Result<serde_json::Value, atomic_router_shared::error::RouterError>> {
        match mcp {
            "admin_plugins_list" => Some(Self::__admin_op_plugins_list_call(self, args).await),
            "admin_plugins_get" => Some(Self::__admin_op_plugins_get_call(self, args).await),
            "admin_plugins_install" => {
                Some(Self::__admin_op_plugins_install_call(self, args).await)
            }
            "admin_plugins_remove" => Some(Self::__admin_op_plugins_remove_call(self, args).await),
            "admin_plugins_refresh" => {
                Some(Self::__admin_op_plugins_refresh_call(self, args).await)
            }
            "admin_settings_list" => Some(Self::__admin_op_settings_list_call(self, args).await),
            "admin_settings_set" => Some(Self::__admin_op_settings_set_call(self, args).await),
            "admin_aliases_list" => Some(Self::__admin_op_aliases_list_call(self, args).await),
            "admin_aliases_set" => Some(Self::__admin_op_aliases_set_call(self, args).await),
            "admin_aliases_remove" => Some(Self::__admin_op_aliases_remove_call(self, args).await),
            "admin_models_list" => Some(Self::__admin_op_models_list_call(self, args).await),
            "admin_models_set_price" => {
                Some(Self::__admin_op_models_set_price_call(self, args).await)
            }
            "admin_models_reset_price" => {
                Some(Self::__admin_op_models_reset_price_call(self, args).await)
            }
            "admin_tools_list" => Some(Self::__admin_op_tools_list_call(self, args).await),
            "admin_tools_search" => Some(Self::__admin_op_tools_search_call(self, args).await),
            "admin_tools_set_price" => {
                Some(Self::__admin_op_tools_set_price_call(self, args).await)
            }
            "admin_tools_reset_price" => {
                Some(Self::__admin_op_tools_reset_price_call(self, args).await)
            }
            "admin_records_list" => Some(Self::__admin_op_records_list_call(self, args).await),
            "admin_records_get" => Some(Self::__admin_op_records_get_call(self, args).await),
            "admin_connect_info" => Some(Self::__admin_op_connect_info_call(self, args).await),
            "admin_update_info" => Some(Self::__admin_op_update_info_call(self, args).await),
            "admin_update_check" => Some(Self::__admin_op_update_check_call(self, args).await),
            "admin_update_apply" => Some(Self::__admin_op_update_apply_call(self, args).await),
            "admin_update_ignore" => Some(Self::__admin_op_update_ignore_call(self, args).await),
            "admin_analytics_query" => {
                Some(Self::__admin_op_analytics_query_call(self, args).await)
            }
            "admin_plugins_updates" => {
                Some(Self::__admin_op_plugins_updates_call(self, args).await)
            }
            "admin_plugins_updates_check" => {
                Some(Self::__admin_op_plugins_updates_check_call(self, args).await)
            }
            "admin_plugins_update" => Some(Self::__admin_op_plugins_update_call(self, args).await),
            "admin_plugins_update_all" => {
                Some(Self::__admin_op_plugins_update_all_call(self, args).await)
            }
            "admin_registries_list" => {
                Some(Self::__admin_op_registries_list_call(self, args).await)
            }
            "admin_registries_get" => Some(Self::__admin_op_registries_get_call(self, args).await),
            "admin_registries_add" => Some(Self::__admin_op_registries_add_call(self, args).await),
            "admin_registries_remove" => {
                Some(Self::__admin_op_registries_remove_call(self, args).await)
            }
            "admin_registries_sync" => {
                Some(Self::__admin_op_registries_sync_call(self, args).await)
            }
            "admin_registries_plugins" => {
                Some(Self::__admin_op_registries_plugins_call(self, args).await)
            }
            "admin_plugin_oauth_start" => {
                Some(Self::__admin_op_plugin_oauth_start_call(self, args).await)
            }
            "admin_plugin_oauth_status" => {
                Some(Self::__admin_op_plugin_oauth_status_call(self, args).await)
            }
            "admin_plugin_oauth_complete" => {
                Some(Self::__admin_op_plugin_oauth_complete_call(self, args).await)
            }
            "admin_plugin_oauth_disconnect" => {
                Some(Self::__admin_op_plugin_oauth_disconnect_call(self, args).await)
            }
            "admin_plugin_oauth_cancel" => {
                Some(Self::__admin_op_plugin_oauth_cancel_call(self, args).await)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_private_file_is_atomic_for_concurrent_readers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("module.wasm");
        let a = vec![b'a'; 64 * 1024];
        let b = vec![b'b'; 64 * 1024];
        write_private_file(&path, &a).expect("initial write");
        let reader_path = path.clone();
        let a_reader = a.clone();
        let b_reader = b.clone();
        let reader = std::thread::spawn(move || {
            for _ in 0..2000 {
                let bytes = std::fs::read(&reader_path).expect("read");
                assert!(
                    bytes == a_reader || bytes == b_reader,
                    "torn read of {} bytes",
                    bytes.len()
                );
            }
        });
        for i in 0..300 {
            let bytes = if i % 2 == 0 { &b } else { &a };
            write_private_file(&path, bytes).expect("atomic write");
        }
        reader.join().expect("reader");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[tokio::test]
    async fn github_fetch_caps_the_body_early() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let body = vec![b'x'; 1000];
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        });
        let url = format!("http://{addr}/asset.wasm");
        let error = crate::plugins::github_fetch(&url, Duration::from_secs(5), 16)
            .await
            .expect_err("over cap");
        assert!(error.contains("exceeds 16 bytes"), "{error}");
        let _ = server.await;

        // A body without Content-Length is cut off while streaming.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                .await;
            for _ in 0..100 {
                if socket.write_all(&[b'y'; 64]).await.is_err() {
                    break;
                }
            }
            let _ = socket.shutdown().await;
        });
        let url = format!("http://{addr}/asset.wasm");
        let error = crate::plugins::github_fetch(&url, Duration::from_secs(5), 16)
            .await
            .expect_err("over cap");
        assert!(error.contains("exceeds 16 bytes"), "{error}");
        let _ = server.await;
    }
}
