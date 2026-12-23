//! Lazy refresh: on a model (or tool) lookup miss, re-describe active plugins whose
//! `described_at` is older than `refresh_min_interval_ms` — single flight per plugin —
//! and retry the lookup once (D77, D99, D109).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use atomic_router_provider_host::{DescribeResult, ProviderHost};
use atomic_router_shared::error::RouterError;
use atomic_router_shared::naming;
use atomic_router_shared::surface::PluginStatus;
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;
use serde_json::Value;

use crate::internal as catalog_internal;
use crate::{prepare, write_catalog};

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

/// Describes one plugin and rebuilds its catalog in place; failures mark `status = error`.
async fn refresh_plugin(
    db: &Arc<Db>,
    host: &Arc<ProviderHost>,
    managed_dir: &Path,
    plugin: &PluginRow,
    now_ms: i64,
) -> Result<bool, RouterError> {
    let module_path = managed_dir
        .join("plugins")
        .join(&plugin.slug)
        .join("module.wasm");
    let wasm = match std::fs::read(&module_path) {
        Ok(wasm) => wasm,
        Err(error) => {
            mark_error(
                db,
                plugin,
                &format!("read {}: {error}", module_path.display()),
                now_ms,
            )?;
            return Ok(false);
        }
    };
    let data_dir = atomic_router_provider_host::data_dir(managed_dir, &plugin.slug);
    let _ = std::fs::create_dir_all(&data_dir);
    match host
        .describe(&plugin.plugin_key, &wasm, &data_dir, &plugin.hosts)
        .await
    {
        Ok(DescribeResult::Descriptor(descriptor_json)) => {
            match prepare(db, &plugin.plugin_key, &descriptor_json, now_ms) {
                Ok(prepared) => {
                    let mut updated = plugin.clone();
                    updated.status = PluginStatus::Active;
                    updated.status_error = None;
                    updated.updated_at = now_ms;
                    updated.described_at = now_ms;
                    updated.hosts = hosts_from(&descriptor_json);
                    if let Some(contract) = descriptor_json.get("contract").and_then(Value::as_str)
                    {
                        updated.contract = contract.to_string();
                    }
                    updated.sha256 = naming::sha256_hex(&wasm);
                    write_catalog(db, &updated, &prepared)?;
                    Ok(true)
                }
                Err(error) => {
                    mark_error(db, plugin, &error.to_string(), now_ms)?;
                    Ok(false)
                }
            }
        }
        Ok(DescribeResult::Incompatible { message, .. }) => {
            mark_error(db, plugin, &format!("contract mismatch: {message}"), now_ms)?;
            Ok(false)
        }
        Err(error) => {
            mark_error(db, plugin, &error.to_string(), now_ms)?;
            Ok(false)
        }
    }
}

fn mark_error(db: &Db, plugin: &PluginRow, message: &str, now_ms: i64) -> Result<(), RouterError> {
    let mut updated = plugin.clone();
    updated.status = PluginStatus::Error;
    updated.status_error = Some(message.to_string());
    updated.updated_at = now_ms;
    db.upsert_plugin(&updated).map_err(catalog_internal)?;
    Ok(())
}
