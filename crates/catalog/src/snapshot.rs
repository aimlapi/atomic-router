//! The admin `Descriptor` JSON view rebuilt from the catalog rows (provider-contract.md,
//! data-shapes §6): `descriptor` is `null` for an `incompatible` plugin.

use atomic_router_shared::surface::SettingKind;
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;
use serde_json::{Value, json};

fn setting_kind_token(kind: SettingKind) -> &'static str {
    kind.as_str()
}

/// Descriptor view detail mode for `admin_plugins_get` (D299): `full` (default),
/// `summary` (no entry `input_schema`/`output_schema`, no skill file contents) or `none`
/// (`descriptor: null`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptorMode {
    Full,
    Summary,
    None,
}

impl DescriptorMode {
    /// Parses the `descriptor` query token; `None` for an unknown value.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "full" => Some(Self::Full),
            "summary" => Some(Self::Summary),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

/// Rebuilds the descriptor JSON view (snake_case, `input_schema`/`output_schema` as
/// objects, prices from `plugin_price`) for an installed plugin from its catalog rows.
/// `mode` controls the detail level (`DescriptorMode::None` yields `None`).
pub fn descriptor_json(
    db: &Db,
    plugin: &PluginRow,
    mode: DescriptorMode,
) -> atomic_router_store::Result<Option<Value>> {
    if mode == DescriptorMode::None {
        return Ok(None);
    }
    let summary = mode == DescriptorMode::Summary;
    let key = &plugin.plugin_key;
    let model_timeouts: std::collections::HashMap<_, _> = db
        .list_model_timeouts(key)?
        .into_iter()
        .map(|(surface, declared_name, timeout_ms)| ((surface, declared_name), timeout_ms))
        .collect();
    let entry_timeouts: std::collections::HashMap<_, _> = db
        .list_entry_timeouts(key)?
        .into_iter()
        .map(|(kind, local_name, timeout_ms)| ((kind, local_name), timeout_ms))
        .collect();
    let models: Vec<Value> = db
        .list_models_for_plugin(key)?
        .into_iter()
        .map(|row| {
            let timeout_ms = model_timeouts
                .get(&(row.surface, row.declared_name.clone()))
                .copied()
                .flatten();
            json!({
                "declared_name": row.declared_name,
                "surface": row.surface.as_str(),
                "capabilities": row.capabilities,
                "price": serde_json::to_value(&row.plugin_price).unwrap_or(Value::Null),
                "timeout_ms": timeout_ms,
            })
        })
        .collect();
    let entries: Vec<Value> = db
        .list_entries_for_plugin(key)?
        .into_iter()
        .map(|row| {
            let timeout_ms = entry_timeouts
                .get(&(row.kind, row.local_name.clone()))
                .copied()
                .flatten();
            let mut manifest = json!({
                "name": row.local_name,
                "description": row.description,
                "tags": row.tags,
                "price": serde_json::to_value(&row.plugin_price).unwrap_or(Value::Null),
                "timeout_ms": timeout_ms,
            });
            if !summary && let Some(object) = manifest.as_object_mut() {
                object.insert("input_schema".to_string(), row.input_schema);
                object.insert(
                    "output_schema".to_string(),
                    row.output_schema.unwrap_or(Value::Null),
                );
            }
            json!({
                "kind": row.kind.as_str(),
                "manifest": manifest,
            })
        })
        .collect();
    let skills: Vec<Value> = db
        .list_skills_for_plugin(key)?
        .into_iter()
        .map(|row| {
            let files: Vec<Value> = row
                .files
                .iter()
                .map(|file| {
                    if summary {
                        json!({ "path": file.path })
                    } else {
                        json!({ "path": file.path, "contents": file.contents })
                    }
                })
                .collect();
            json!({
                "name": row.name,
                "description": row.description,
                "files": files,
            })
        })
        .collect();
    let settings: Vec<Value> = db
        .list_setting_descriptors(key)?
        .into_iter()
        .map(|desc| {
            json!({
                "name": desc.name,
                "kind": setting_kind_token(desc.kind),
                "required": desc.required,
                "default": desc.default,
                "description": desc.description,
            })
        })
        .collect();
    Ok(Some(json!({
        "contract": plugin.contract,
        "models": models,
        "entries": entries,
        "skills": skills,
        "settings": settings,
        "hosts": plugin.hosts,
    })))
}
