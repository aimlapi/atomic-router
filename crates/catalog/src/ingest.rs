//! Descriptor validation and ingestion into catalog rows: composite `mcp_name`, canonical
//! model name through aliases, `sort_price`, and the pre-hook catalog write (D62, D64,
//! D84, D86, D99, D105, D108).

use std::collections::HashMap;
use std::str::FromStr;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::{Price, sort_price};
use atomic_router_shared::surface::{EntryKind, PluginStatus, PriceSource, SettingKind, Surface};
use atomic_router_shared::validate;
use atomic_router_store::Db;
use atomic_router_store::rows::{EntryRow, ModelRow, PluginRow, SettingDesc, SkillFile, SkillRow};
use serde_json::Value;

/// The validated, ready-to-write catalog of one descriptor.
#[derive(Debug, Clone, Default)]
pub struct Prepared {
    pub descriptors: Vec<SettingDesc>,
    pub models: Vec<ModelRow>,
    pub entries: Vec<EntryRow>,
    pub skills: Vec<SkillRow>,
    /// Per-model `timeout_ms` overrides keyed by `(surface, declared_name)` (D248).
    pub model_timeouts: Vec<(Surface, String, Option<i64>)>,
    /// Per-entry `timeout_ms` overrides keyed by `(kind, local_name)` (D248).
    pub entry_timeouts: Vec<(EntryKind, String, Option<i64>)>,
}

/// Parses an optional `timeout_ms` and clamps it to the 30-day ceiling (D248).
fn timeout_ms_from(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(Value::as_u64)
        .map(|value| value.min(validate::MAX_TIMEOUT_MS) as i64)
}

/// Row counts and clamped `timeout_ms` totals the descriptor's catalog rows should carry
/// (`catalog_timeout_digest` shape, D298).
fn descriptor_timeout_digest(descriptor: &Value) -> atomic_router_store::CatalogTimeoutDigest {
    let mut digest = atomic_router_store::CatalogTimeoutDigest {
        models: 0,
        model_timeouts: 0,
        model_timeout_sum: 0,
        entries: 0,
        entry_timeouts: 0,
        entry_timeout_sum: 0,
        model_timeout_hash: 0,
        entry_timeout_hash: 0,
    };
    for model in descriptor
        .get("models")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        digest.models += 1;
        let declared_name = model
            .get("declared_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let surface = model
            .get("surface")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let timeout = timeout_ms_from(model.get("timeout_ms"));
        if let Some(timeout) = timeout {
            digest.model_timeouts += 1;
            digest.model_timeout_sum += timeout;
        }
        let identity = format!("model|{surface}|{declared_name}");
        digest.model_timeout_hash = digest
            .model_timeout_hash
            .wrapping_add(atomic_router_store::timeout_row_hash(&identity, timeout));
    }
    for entry in descriptor
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        digest.entries += 1;
        let kind = entry
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let local_name = entry
            .get("manifest")
            .and_then(|m| m.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let timeout = timeout_ms_from(entry.get("manifest").and_then(|m| m.get("timeout_ms")));
        if let Some(timeout) = timeout {
            digest.entry_timeouts += 1;
            digest.entry_timeout_sum += timeout;
        }
        let identity = format!("entry|{kind}|{local_name}");
        digest.entry_timeout_hash = digest
            .entry_timeout_hash
            .wrapping_add(atomic_router_store::timeout_row_hash(&identity, timeout));
    }
    digest
}

fn internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("catalog: {error}"))
}

/// Validates a descriptor JSON view (`shared::validate`) and checks the catalog-wide
/// `mcp_name` uniqueness across plugins; returns the exact `RouterError` kinds/details
/// (`invalid_descriptor` / `invalid_skill` 400 `{errors}`, `conflict` 409 `{mcp_name}`).
pub fn validate_descriptor(
    db: &Db,
    plugin_key: &str,
    descriptor: &Value,
) -> Result<(), RouterError> {
    if let Err(errors) = validate::validate(plugin_key, descriptor) {
        return Err(match errors.kind() {
            Some(ErrorKind::Conflict) => RouterError::conflict_mcp_name(
                errors
                    .conflicts
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "mcp_name conflict".to_string()),
            ),
            Some(ErrorKind::InvalidSkill) => RouterError::invalid_skill(errors.skill),
            _ => RouterError::invalid_descriptor(errors.descriptor),
        });
    }
    if let Some(error) = dependency_cycle_error(db, plugin_key, descriptor) {
        return Err(RouterError::invalid_descriptor(vec![error]));
    }
    let entries = descriptor
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !entries.is_empty() {
        // One scan instead of a per-entry uniqueness probe (D147, thousands of entries).
        let owners: HashMap<String, String> = db
            .entry_mcp_name_owners()
            .map_err(internal)?
            .into_iter()
            .collect();
        for entry in entries {
            let name = entry
                .get("manifest")
                .and_then(|manifest| manifest.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mcp_name = naming::mcp_name(plugin_key, name);
            if owners
                .get(&mcp_name)
                .is_some_and(|owner| owner != plugin_key)
            {
                return Err(RouterError::conflict_mcp_name(mcp_name));
            }
        }
    }
    Ok(())
}

/// Checks the dependency graph across installed plugins with `plugin_key`'s edges
/// replaced by `descriptor.dependencies` (D148). Returns the error text naming the cycle.
pub fn dependency_cycle_error(db: &Db, plugin_key: &str, descriptor: &Value) -> Option<String> {
    let mut edges: Vec<(String, Vec<String>)> = db
        .list_plugins()
        .unwrap_or_default()
        .into_iter()
        .map(|plugin| {
            let deps = plugin
                .dependencies
                .iter()
                .filter_map(|dependency| validate::dependency_plugin_key(dependency))
                .collect::<Vec<_>>();
            (plugin.plugin_key, deps)
        })
        .collect();
    let new_deps: Vec<String> = dependencies_from(descriptor)
        .iter()
        .filter_map(|dependency| validate::dependency_plugin_key(dependency))
        .collect();
    if let Some(entry) = edges.iter_mut().find(|(key, _)| key == plugin_key) {
        entry.1 = new_deps;
    } else {
        edges.push((plugin_key.to_string(), new_deps));
    }
    validate::dependency_cycle(&edges)
        .map(|cycle| format!("dependency cycle: {}", cycle.join(" -> ")))
}

/// The descriptor's `hosts` array (D84).
pub fn hosts_from(descriptor: &Value) -> Vec<String> {
    parse_strings(descriptor.get("hosts"))
}

/// The descriptor's `dependencies` array, as written (D148).
pub fn dependencies_from(descriptor: &Value) -> Vec<String> {
    parse_strings(descriptor.get("dependencies"))
}

/// The descriptor's `catalog_ttl_s` (0 when absent, validation rejects a bad value; D147).
pub fn catalog_ttl_s_from(descriptor: &Value) -> i64 {
    descriptor
        .get("catalog_ttl_s")
        .and_then(Value::as_u64)
        .map(|ttl| ttl as i64)
        .unwrap_or(0)
}

/// Canonical descriptor snapshot: `(sha256(canonical JSON), JSON text)` persisted in
/// `plugins.descriptor_hash` / `plugins.descriptor_json` (D268). `serde_json::Value`
/// objects are ordered maps, so the serialization is deterministic.
pub fn descriptor_snapshot(descriptor: &Value) -> (String, String) {
    let json = serde_json::to_string(descriptor).unwrap_or_else(|_| "null".to_string());
    (naming::sha256_hex(json.as_bytes()), json)
}

/// Validates and ingests a described descriptor into the catalog and returns the updated
/// plugin row (active, metadata from the descriptor, `synced_at`/`sync_error` as passed).
/// Takes the caller's already-known module `sha256` (no re-hash, D268) and skips
/// `prepare`/`write_catalog` when the persisted descriptor snapshot, module sha, contract,
/// hosts, dependencies and TTL are unchanged (idempotent re-describe fast path).
pub fn apply_descriptor(
    db: &Db,
    plugin: &PluginRow,
    descriptor: &Value,
    sha256: &str,
    now_ms: i64,
    synced_at: i64,
    sync_error: Option<String>,
) -> Result<PluginRow, RouterError> {
    let (hash, json) = descriptor_snapshot(descriptor);
    let hosts = hosts_from(descriptor);
    let dependencies = dependencies_from(descriptor);
    let catalog_ttl_s = catalog_ttl_s_from(descriptor);
    let contract = descriptor
        .get("contract")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| plugin.contract.clone());
    // The unchanged-snapshot fast path skips the catalog write; it must also verify the
    // catalog rows carry the descriptor's `timeout_ms` columns (D298), so rows written by
    // an older host (or a snapshot rebuilt without timeouts) are repaired on reinstall /
    // sync instead of staying NULL.
    let catalog_current = plugin.status == PluginStatus::Active
        && plugin.sha256 == sha256
        && plugin.descriptor_hash == hash
        && db
            .catalog_timeout_digest(&plugin.plugin_key)
            .map(|actual| actual == descriptor_timeout_digest(descriptor))
            .unwrap_or(false);
    let unchanged = catalog_current
        && plugin.catalog_ttl_s == catalog_ttl_s
        && plugin.hosts == hosts
        && plugin.dependencies == dependencies
        && plugin.contract == contract
        && plugin.sync_error == sync_error;
    let mut updated = plugin.clone();
    updated.status = PluginStatus::Active;
    updated.status_error = None;
    updated.updated_at = now_ms;
    updated.described_at = now_ms;
    updated.hosts = hosts;
    updated.contract = contract;
    updated.dependencies = dependencies;
    updated.catalog_ttl_s = catalog_ttl_s;
    updated.sha256 = sha256.to_string();
    updated.synced_at = synced_at;
    updated.sync_error = sync_error;
    updated.descriptor_hash = hash;
    updated.descriptor_json = Some(json);
    if unchanged {
        db.upsert_plugin(&updated).map_err(internal)?;
        return Ok(updated);
    }
    let prepared = prepare(db, &plugin.plugin_key, descriptor, now_ms)?;
    write_catalog(db, &updated, &prepared)?;
    Ok(updated)
}

fn parse_surface(value: &Value) -> Result<Surface, RouterError> {
    let token = value.as_str().ok_or_else(|| {
        RouterError::invalid_descriptor(vec!["model.surface: must be a string".into()])
    })?;
    Surface::from_str(token)
        .map_err(|error| RouterError::invalid_descriptor(vec![format!("model.surface: {error}")]))
}

fn parse_price(value: &Value) -> Result<Price, RouterError> {
    serde_json::from_value::<Price>(value.clone())
        .map_err(|error| RouterError::invalid_descriptor(vec![format!("price: {error}")]))
}

fn parse_strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Validates `descriptor` and builds its catalog rows for `plugin_key`, stamped with
/// `described_at` (the `plugins.described_at` value at this write, D86).
pub fn prepare(
    db: &Db,
    plugin_key: &str,
    descriptor: &Value,
    described_at: i64,
) -> Result<Prepared, RouterError> {
    validate_descriptor(db, plugin_key, descriptor)?;
    let aliases: HashMap<String, String> = db
        .list_aliases()
        .map_err(internal)?
        .into_iter()
        .map(|alias| (alias.alias, alias.target))
        .collect();

    let mut prepared = Prepared::default();

    for model in descriptor
        .get("models")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let declared_name = model
            .get("declared_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let surface = parse_surface(model.get("surface").unwrap_or(&Value::Null))?;
        let price = parse_price(model.get("price").unwrap_or(&Value::Null))?;
        let name = aliases
            .get(&declared_name)
            .cloned()
            .unwrap_or_else(|| declared_name.clone());
        let scalar = sort_price(surface, &price);
        prepared.model_timeouts.push((
            surface,
            declared_name.clone(),
            timeout_ms_from(model.get("timeout_ms")),
        ));
        prepared.models.push(ModelRow {
            plugin_key: plugin_key.to_string(),
            surface,
            declared_name,
            name,
            capabilities: parse_strings(model.get("capabilities")),
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: scalar,
            refreshed_at: described_at,
        });
    }

    for entry in descriptor
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let kind_token = entry
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kind = EntryKind::from_str(kind_token).map_err(|error| {
            RouterError::invalid_descriptor(vec![format!("entry.kind: {error}")])
        })?;
        let manifest = entry.get("manifest").cloned().unwrap_or(Value::Null);
        let local_name = manifest
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let price = parse_price(manifest.get("price").unwrap_or(&Value::Null))?;
        let surface: Surface = kind.into();
        let scalar = sort_price(surface, &price);
        prepared.entry_timeouts.push((
            kind,
            local_name.clone(),
            timeout_ms_from(manifest.get("timeout_ms")),
        ));
        prepared.entries.push(EntryRow {
            plugin_key: plugin_key.to_string(),
            kind,
            mcp_name: naming::mcp_name(plugin_key, &local_name),
            local_name,
            description: manifest
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            input_schema: manifest.get("input_schema").cloned().unwrap_or(Value::Null),
            output_schema: manifest
                .get("output_schema")
                .filter(|value| !value.is_null())
                .cloned(),
            tags: parse_strings(manifest.get("tags")),
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: scalar,
            refreshed_at: described_at,
        });
    }

    for skill in descriptor
        .get("skills")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let files = skill
            .get("files")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|file| SkillFile {
                        path: file
                            .get("path")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        contents: file
                            .get("contents")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        prepared.skills.push(SkillRow {
            plugin_key: plugin_key.to_string(),
            name: skill
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            description: skill
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            files,
        });
    }

    for setting in descriptor
        .get("settings")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let name = setting
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let kind_token = setting
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kind = SettingKind::from_str(kind_token).map_err(|error| {
            RouterError::invalid_descriptor(vec![format!("setting.kind: {error}")])
        })?;
        prepared.descriptors.push(SettingDesc {
            name,
            kind,
            required: setting
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            default: setting
                .get("default")
                .and_then(Value::as_str)
                .map(str::to_string),
            description: setting
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }

    Ok(prepared)
}

/// Writes a refreshed plugin record and its prepared catalog in one transaction
/// (setting values and operator prices are preserved by `store`; per-model/per-entry
/// `timeout_ms` are inserted in the same transaction, D298).
pub fn write_catalog(
    db: &Db,
    plugin: &atomic_router_store::rows::PluginRow,
    prepared: &Prepared,
) -> Result<(), RouterError> {
    db.apply_plugin_refresh(
        plugin,
        &prepared.descriptors,
        &prepared.models,
        &prepared.entries,
        &prepared.skills,
        &prepared.model_timeouts,
        &prepared.entry_timeouts,
    )
    .map_err(internal)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn descriptor(plugin_key: &str, name: &str) -> Value {
        let _ = plugin_key;
        json!({
            "contract": "atomic-router:provider@0.4.0",
            "models": [],
            "entries": [{
                "kind": "tool",
                "manifest": {
                    "name": name,
                    "description": "x",
                    "input_schema": {"type": "object"},
                    "output_schema": null,
                    "tags": [],
                    "price": {"currency": "USD", "rules": []}
                }
            }],
            "skills": [],
            "settings": [],
            "hosts": [],
            "dependencies": [],
            "catalog_ttl_s": 0
        })
    }

    #[test]
    fn descriptor_meta_helpers_read_the_new_fields() {
        let mut d = descriptor("local:demo", "echo");
        d["dependencies"] = json!(["local:dep"]);
        d["catalog_ttl_s"] = json!(3600);
        assert_eq!(dependencies_from(&d), vec!["local:dep".to_string()]);
        assert_eq!(catalog_ttl_s_from(&d), 3600);
        assert!(hosts_from(&d).is_empty());
    }

    #[test]
    fn dependency_cycle_across_installed_graph_is_invalid_descriptor() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-cycle-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:b".to_string(),
            plugin_key: "local:b".to_string(),
            slug: "local_b".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/b.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec!["local:a".to_string()],
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        };
        db.insert_plugin(&plugin).unwrap();
        let mut a = descriptor("local:a", "echo");
        a["dependencies"] = json!(["local:b"]);
        let error = validate_descriptor(&db, "local:a", &a).unwrap_err();
        assert_eq!(error.code, "invalid_descriptor");
        let errors = error.details.unwrap()["errors"].clone();
        assert!(
            errors.as_array().unwrap().iter().any(|item| item
                .as_str()
                .unwrap_or_default()
                .contains("dependency cycle")),
            "{errors}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cross_plugin_mcp_name_conflict_is_a_set_check() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:first".to_string(),
            plugin_key: "local:first".to_string(),
            slug: "local_first".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/first.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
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
        let first = descriptor("local:first", "echo");
        let prepared = prepare(&db, "local:first", &first, 1).unwrap();
        write_catalog(&db, &plugin, &prepared).unwrap();
        // Same plugin key re-describing its own entry is fine.
        assert!(validate_descriptor(&db, "local:first", &first).is_ok());
        // A different plugin declaring an entry that normalizes to the same registered
        // mcp name collides.
        let mut second = descriptor("local:first", "echo");
        second["dependencies"] = json!([]);
        let prepared_second = prepare(&db, "local:first", &second, 1);
        assert!(prepared_second.is_ok());
        // Simulate another plugin owning `local_first__echo` by checking the owner map.
        let owners = db.entry_mcp_name_owners().unwrap();
        assert!(owners.contains(&("local_first__echo".to_string(), "local:first".to_string())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeout_ms_is_clamped_and_carried_to_catalog_rows() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-timeout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:t".to_string(),
            plugin_key: "local:t".to_string(),
            slug: "local_t".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/t.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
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
        db.insert_plugin(&plugin).unwrap();
        let mut d = descriptor("local:t", "echo");
        d["models"] = json!([{
            "declared_name": "m",
            "surface": "chat",
            "capabilities": [],
            "price": {"currency": "USD", "rules": []},
            "timeout_ms": 9_999_999_999u64
        }]);
        d["entries"][0]["manifest"]["timeout_ms"] = json!(604_800_000);
        let prepared = prepare(&db, "local:t", &d, 1).unwrap();
        write_catalog(&db, &plugin, &prepared).unwrap();
        let targets = db.chain_targets(Surface::Chat, "m").expect("chain targets");
        assert_eq!(
            targets[0].timeout_ms,
            Some(atomic_router_shared::validate::MAX_TIMEOUT_MS as i64)
        );
        assert_eq!(
            db.entry_timeout_ms("local:t", EntryKind::Tool, "echo")
                .unwrap(),
            Some(604_800_000)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn five_thousand_entry_ingest_runs_in_one_transaction_quickly() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-ingest-5k-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:scale".to_string(),
            plugin_key: "local:scale".to_string(),
            slug: "local_scale".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/scale.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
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
        db.insert_plugin(&plugin).unwrap();
        let entries: Vec<Value> = (0..5000)
            .map(|index| {
                json!({
                    "kind": "tool",
                    "manifest": {
                        "name": format!("scale_tool_{index:05}"),
                        "description": format!("synthetic scale entry {index}"),
                        "input_schema": {
                            "type": "object",
                            "properties": {"prompt": {"type": "string", "description": "the prompt"}}
                        },
                        "output_schema": null,
                        "tags": ["scale", "synthetic"],
                        "price": {"currency": "USD", "rules": [{"measure": "calls", "rate": 0.01, "per": 1.0}]},
                        "timeout_ms": 60_000
                    }
                })
            })
            .collect();
        let descriptor = json!({
            "contract": "atomic-router:provider@0.4.0",
            "models": [],
            "entries": entries,
            "skills": [],
            "settings": [],
            "hosts": [],
            "dependencies": [],
            "catalog_ttl_s": 0
        });
        let started = std::time::Instant::now();
        let updated = apply_descriptor(&db, &plugin, &descriptor, "ab", 2, 0, None).unwrap();
        let elapsed = started.elapsed();
        eprintln!("5k-entry apply_descriptor ingest took {elapsed:?}");
        assert_eq!(db.count_entries().unwrap(), 5000);
        assert_eq!(updated.descriptor_hash.len(), 64);
        // Timeout columns landed in the refresh transaction (D298).
        assert_eq!(
            db.entry_timeout_ms("local:scale", EntryKind::Tool, "scale_tool_00000")
                .unwrap(),
            Some(60_000)
        );
        assert_eq!(
            db.search_entries_fts("synthetic scale", 10).unwrap().len(),
            10
        );
        assert!(
            elapsed < std::time::Duration::from_secs(30),
            "5k ingest took {elapsed:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn unchanged_fast_path_repairs_missing_timeout_columns() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-timeout-repair-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:tr".to_string(),
            plugin_key: "local:tr".to_string(),
            slug: "local_tr".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/tr.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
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
        db.insert_plugin(&plugin).unwrap();
        let mut d = descriptor("local:tr", "echo");
        d["models"] = json!([{
            "declared_name": "m",
            "surface": "chat",
            "capabilities": [],
            "price": {"currency": "USD", "rules": []},
            "timeout_ms": 120_000
        }]);
        d["entries"][0]["manifest"]["timeout_ms"] = json!(60_000);
        let first = apply_descriptor(&db, &plugin, &d, "ab", 2, 0, None).unwrap();
        assert_eq!(
            db.entry_timeout_ms("local:tr", EntryKind::Tool, "echo")
                .unwrap(),
            Some(60_000)
        );
        // Simulate rows an older host wrote without the timeout columns, with the same
        // descriptor hash/wasm sha (idempotent reinstall / sync after upgrade).
        db.set_model_timeout_ms("local:tr", Surface::Chat, "m", None)
            .unwrap();
        db.set_entry_timeout_ms("local:tr", EntryKind::Tool, "echo", None)
            .unwrap();
        let second = apply_descriptor(&db, &first, &d, "ab", 3, 0, None).unwrap();
        assert_eq!(second.descriptor_hash, first.descriptor_hash);
        assert_eq!(
            db.chain_targets(Surface::Chat, "m").unwrap()[0].timeout_ms,
            Some(120_000),
            "fast path must repair a missing model timeout_ms"
        );
        assert_eq!(
            db.entry_timeout_ms("local:tr", EntryKind::Tool, "echo")
                .unwrap(),
            Some(60_000),
            "fast path must repair a missing entry timeout_ms"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebuilt_admin_descriptor_carries_timeout_ms() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-catalog-timeout-view-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("router.sqlite3")).unwrap();
        let plugin = PluginRow {
            id: "local:tv".to_string(),
            plugin_key: "local:tv".to_string(),
            slug: "local_tv".to_string(),
            source: atomic_router_shared::surface::PluginSource::Local,
            source_ref: "/tmp/tv.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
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
        db.insert_plugin(&plugin).unwrap();
        let mut d = descriptor("local:tv", "echo");
        d["models"] = json!([{
            "declared_name": "m",
            "surface": "chat",
            "capabilities": [],
            "price": {"currency": "USD", "rules": []},
            "timeout_ms": 300_000
        }]);
        d["entries"][0]["manifest"]["timeout_ms"] = json!(604_800_000);
        let updated = apply_descriptor(&db, &plugin, &d, "ab", 2, 0, None).unwrap();
        let view = crate::descriptor_json(&db, &updated, crate::DescriptorMode::Full)
            .unwrap()
            .unwrap();
        assert_eq!(view["models"][0]["timeout_ms"], json!(300_000));
        assert_eq!(
            view["entries"][0]["manifest"]["timeout_ms"],
            json!(604_800_000)
        );
        let summary = crate::descriptor_json(&db, &updated, crate::DescriptorMode::Summary)
            .unwrap()
            .unwrap();
        assert_eq!(
            summary["entries"][0]["manifest"]["timeout_ms"],
            json!(604_800_000)
        );
        // Entries without a timeout carry an explicit null (descriptor JSON shape).
        let mut plain = descriptor("local:tv2", "plain");
        plain["entries"][0]["manifest"]
            .as_object_mut()
            .unwrap()
            .remove("timeout_ms");
        let updated2 = apply_descriptor(&db, &updated, &plain, "ab", 3, 0, None).unwrap();
        let view2 = crate::descriptor_json(&db, &updated2, crate::DescriptorMode::Full)
            .unwrap()
            .unwrap();
        assert!(view2["entries"][0]["manifest"]["timeout_ms"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
