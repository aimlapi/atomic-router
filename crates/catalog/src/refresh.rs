//! Lazy refresh on a lookup miss and the background dynamic-catalog sync (D77, D99, D109,
//! D147): single flight per plugin, `describe()` snapshot-only on lazy refresh, `sync()`
//! from the background `catalog_sync_loop`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atomic_router_provider_host::{DescribeResult, HostError, ProviderHost, WasmModule};
use atomic_router_shared::error::RouterError;
use atomic_router_shared::surface::PluginStatus;
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;

use crate::apply_descriptor;
use crate::internal as catalog_internal;

fn plugin_locks() -> &'static Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn plugin_lock(plugin_key: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = plugin_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(plugin_key.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Per-plugin catalog/lifecycle lock (M-2): held by lazy refresh, sync and by control's
/// install/update/remove paths so a stale describe cannot race a module/catalog write.
pub async fn lock_plugin(plugin_key: &str) -> tokio::sync::OwnedMutexGuard<()> {
    plugin_lock(plugin_key).lock_owned().await
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

async fn read_wasm(
    host: &ProviderHost,
    managed_dir: &Path,
    plugin: &PluginRow,
) -> Result<Arc<WasmModule>, String> {
    let module_path = managed_dir
        .join("plugins")
        .join(&plugin.slug)
        .join("module.wasm");
    host.load_module_async(&plugin.plugin_key, &module_path)
        .await
}

/// Required settings of a plugin that have neither an operator value nor a default, ordered
/// by name (D184). A dynamic plugin with a missing required setting cannot sync: `sync()` is
/// a no-op, so the host leaves `synced_at` untouched (still due) and clears `sync_error`.
pub fn missing_required_settings(db: &Db, plugin_key: &str) -> Result<Vec<String>, RouterError> {
    let rows = db
        .list_settings(Some(plugin_key))
        .map_err(catalog_internal)?;
    Ok(rows
        .into_iter()
        .filter(|row| row.required && row.value.is_none() && row.default.is_none())
        .map(|row| row.name)
        .collect())
}

/// Operator setting values of a plugin, ordered by name — an in-flight sync whose settings
/// changed must leave the plugin due (`synced_at = 0`) so the next pass re-syncs (D185).
fn settings_state(db: &Db, plugin_key: &str) -> Result<Vec<(String, Option<String>)>, RouterError> {
    let rows = db
        .list_settings(Some(plugin_key))
        .map_err(catalog_internal)?;
    Ok(rows.into_iter().map(|row| (row.name, row.value)).collect())
}

/// Re-describes every active plugin whose `described_at` is older than
/// `min_interval_ms` (at least it), single flight per plugin key. A failure keeps the
/// last good catalog and `described_at` and sets `status = 'error'` with `status_error`
/// (D99, D109). Returns true when at least one plugin was re-described.
pub async fn lazy_refresh(
    db: &Arc<Db>,
    host: &Arc<ProviderHost>,
    managed_dir: &Path,
    min_interval_ms: u64,
    now_ms: i64,
) -> Result<bool, RouterError> {
    let plugins = db.list_plugins().map_err(catalog_internal)?;
    let mut refreshed = false;
    for plugin in plugins {
        if plugin.status != PluginStatus::Active {
            continue;
        }
        if now_ms.saturating_sub(plugin.described_at) < min_interval_ms as i64 {
            continue;
        }
        let lock = plugin_lock(&plugin.plugin_key);
        let _guard = lock.lock().await;
        // Another request may have refreshed this plugin while we queued behind it.
        let Some(current) = db
            .get_plugin(&plugin.plugin_key)
            .map_err(catalog_internal)?
        else {
            continue;
        };
        if current.status != PluginStatus::Active || current.described_at != plugin.described_at {
            continue;
        }
        refreshed |= refresh_plugin(db, host, managed_dir, &current, now_ms).await?;
    }
    Ok(refreshed)
}

/// Describes one plugin (snapshot only) and rebuilds its catalog in place; failures mark
/// `status = error`.
async fn refresh_plugin(
    db: &Arc<Db>,
    host: &Arc<ProviderHost>,
    managed_dir: &Path,
    plugin: &PluginRow,
    now_ms: i64,
) -> Result<bool, RouterError> {
    let wasm = match read_wasm(host, managed_dir, plugin).await {
        Ok(wasm) => wasm,
        Err(message) => {
            mark_error(db, plugin, &message, now_ms)?;
            return Ok(false);
        }
    };
    let data_dir = atomic_router_provider_host::data_dir(managed_dir, &plugin.slug);
    let _ = std::fs::create_dir_all(&data_dir);
    match host
        .describe(&plugin.plugin_key, &wasm.bytes, &data_dir, &plugin.hosts)
        .await
    {
        Ok(DescribeResult::Descriptor(descriptor_json)) => {
            match apply_descriptor(
                db,
                plugin,
                &descriptor_json,
                &wasm.bytes,
                now_ms,
                plugin.synced_at,
                plugin.sync_error.clone(),
            ) {
                Ok(_) => Ok(true),
                Err(error) => {
                    mark_error(db, plugin, &error.to_string(), now_ms)?;
                    Ok(false)
                }
            }
        }
        Ok(DescribeResult::Incompatible { message, contract }) => {
            mark_incompatible(db, plugin, &message, &contract, now_ms)?;
            Ok(false)
        }
        Err(error) => {
            let message = error.to_string();
            if matches!(&error, HostError::Trap(text)
                if text.to_ascii_lowercase().contains("failed to convert function to given type")
                    || text.to_ascii_lowercase().contains("type mismatch"))
            {
                mark_incompatible(db, plugin, &message, "", now_ms)?;
            } else {
                mark_error(db, plugin, &message, now_ms)?;
            }
            Ok(false)
        }
    }
}

/// Runs `sync()` then `describe()` + ingest for one dynamic plugin (D147): on success the
/// row has `synced_at = now` and `sync_error = None`; any failure keeps the previous
/// catalog and `status = active`, records `sync_error`, and returns the error message.
pub async fn sync_and_ingest(
    db: &Db,
    host: &ProviderHost,
    managed_dir: &Path,
    plugin: &PluginRow,
    now_ms: i64,
) -> Result<PluginRow, String> {
    let lock = plugin_lock(&plugin.plugin_key);
    let _guard = lock.lock().await;
    // D184: a missing required setting makes sync() a no-op; do not advance `synced_at` so
    // the plugin stays due and the next tick / wake syncs once the setting arrives.
    let missing = missing_required_settings(db, &plugin.plugin_key).map_err(|e| e.to_string())?;
    if !missing.is_empty() {
        db.set_plugin_synced(&plugin.plugin_key, plugin.synced_at)
            .map_err(|error| error.to_string())?;
        let mut row = plugin.clone();
        row.sync_error = None;
        return Ok(row);
    }
    let settings_before = settings_state(db, &plugin.plugin_key).map_err(|e| e.to_string())?;
    let wasm = match read_wasm(host, managed_dir, plugin).await {
        Ok(wasm) => wasm,
        Err(message) => {
            let _ = db.set_plugin_sync_error(&plugin.plugin_key, &message);
            return Err(message);
        }
    };
    let data_dir = atomic_router_provider_host::data_dir(managed_dir, &plugin.slug);
    let _ = std::fs::create_dir_all(&data_dir);
    if let Err(error) = host
        .sync(&plugin.plugin_key, &wasm.bytes, &data_dir, &plugin.hosts)
        .await
    {
        let message = error.to_string();
        let _ = db.set_plugin_sync_error(&plugin.plugin_key, &message);
        return Err(message);
    }
    let descriptor_json = match host
        .describe(&plugin.plugin_key, &wasm.bytes, &data_dir, &plugin.hosts)
        .await
    {
        Ok(DescribeResult::Descriptor(descriptor_json)) => descriptor_json,
        Ok(DescribeResult::Incompatible { message, .. }) => {
            let message = format!("contract mismatch: {message}");
            let _ = db.set_plugin_sync_error(&plugin.plugin_key, &message);
            return Err(message);
        }
        Err(error) => {
            let message = error.to_string();
            let _ = db.set_plugin_sync_error(&plugin.plugin_key, &message);
            return Err(message);
        }
    };
    // D185: if a setting changed while sync()/describe() ran, keep the plugin due so the
    // new configuration is synced on the next pass instead of waiting for the TTL.
    let settings_after = settings_state(db, &plugin.plugin_key).map_err(|e| e.to_string())?;
    let synced_at = if settings_before != settings_after {
        0
    } else {
        now_ms
    };
    match apply_descriptor(
        db,
        plugin,
        &descriptor_json,
        &wasm.bytes,
        now_ms,
        synced_at,
        None,
    ) {
        Ok(updated) => Ok(updated),
        Err(error) => {
            let message = error.to_string();
            let _ = db.set_plugin_sync_error(&plugin.plugin_key, &message);
            Err(message)
        }
    }
}

/// The background `catalog_sync_loop` (D147, D185): runs one pass immediately, then every
/// `interval_s` seconds (`0` disables the loop), or immediately when `wake` is notified
/// (`admin_settings_set` on a dynamic plugin): for each active plugin with
/// `catalog_ttl_s > 0` and `now - synced_at >= catalog_ttl_s * 1000`, single flight,
/// `sync()` → `describe()` → ingest; failures log WARN and set `sync_error`.
pub fn spawn_catalog_sync_loop(
    db: Arc<Db>,
    host: Arc<ProviderHost>,
    managed_dir: PathBuf,
    interval_s: u64,
    lifecycle: Arc<tokio::sync::Mutex<()>>,
    wake: Arc<tokio::sync::Notify>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if interval_s == 0 {
            return;
        }
        let period = Duration::from_secs(interval_s.max(1));
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                _ = wake.notified() => {}
            }
            sync_stale_plugins(&db, &host, &managed_dir, &lifecycle).await;
        }
    })
}

/// One pass of the background sync loop (exposed for tests).
pub async fn sync_stale_plugins(
    db: &Db,
    host: &ProviderHost,
    managed_dir: &Path,
    lifecycle: &tokio::sync::Mutex<()>,
) {
    let plugins = match db.list_plugins() {
        Ok(plugins) => plugins,
        Err(error) => {
            tracing::warn!(error = %error, "catalog sync loop: list plugins failed");
            return;
        }
    };
    let now = now_ms();
    for plugin in plugins {
        if plugin.status != PluginStatus::Active || plugin.catalog_ttl_s <= 0 {
            continue;
        }
        let ttl_ms = plugin.catalog_ttl_s.saturating_mul(1000);
        if now.saturating_sub(plugin.synced_at) < ttl_ms {
            continue;
        }
        let _lifecycle = lifecycle.lock().await;
        let Some(current) = db.get_plugin(&plugin.plugin_key).ok().flatten() else {
            continue;
        };
        if current.status != PluginStatus::Active || current.catalog_ttl_s <= 0 {
            continue;
        }
        let now = now_ms();
        let ttl_ms = current.catalog_ttl_s.saturating_mul(1000);
        if now.saturating_sub(current.synced_at) < ttl_ms {
            continue;
        }
        if let Err(error) = sync_and_ingest(db, host, managed_dir, &current, now).await {
            tracing::warn!(plugin = %current.id, error = %error, "catalog sync failed");
        } else {
            tracing::debug!(plugin = %current.id, "catalog sync ok");
        }
    }
}

fn mark_incompatible(
    db: &Db,
    plugin: &PluginRow,
    message: &str,
    contract: &str,
    now_ms: i64,
) -> Result<(), RouterError> {
    let mut updated = plugin.clone();
    updated.status = PluginStatus::Incompatible;
    updated.status_error = Some(message.to_string());
    updated.contract = contract.to_string();
    updated.hosts = Vec::new();
    updated.described_at = 0;
    updated.updated_at = now_ms;
    updated.dependencies = Vec::new();
    updated.catalog_ttl_s = 0;
    updated.synced_at = 0;
    updated.sync_error = None;
    db.apply_plugin_incompatible(&updated)
        .map_err(catalog_internal)?;
    Ok(())
}

fn mark_error(db: &Db, plugin: &PluginRow, message: &str, now_ms: i64) -> Result<(), RouterError> {
    let mut updated = plugin.clone();
    updated.status = PluginStatus::Error;
    updated.status_error = Some(message.to_string());
    updated.updated_at = now_ms;
    db.upsert_plugin(&updated).map_err(catalog_internal)?;
    Ok(())
}
