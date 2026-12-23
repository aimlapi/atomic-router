//! The admin `Descriptor` JSON view rebuilt from the catalog rows (provider-contract.md,
//! data-shapes §6): `descriptor` is `null` for an `incompatible` plugin.

use atomic_router_shared::surface::SettingKind;
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;
use serde_json::{Value, json};

fn setting_kind_token(kind: SettingKind) -> &'static str {
    kind.as_str()
}

/// Rebuilds the descriptor JSON view (snake_case, `input_schema`/`output_schema` as
/// objects, prices from `plugin_price`) for an installed plugin from its catalog rows.
pub fn descriptor_json(db: &Db, plugin: &PluginRow) -> atomic_router_store::Result<Value> {
    let key = &plugin.plugin_key;
    let models: Vec<Value> = db
        .list_models()?
        .into_iter()
        .filter(|row| &row.plugin_key == key)
        .map(|row| {
            json!({
                "declared_name": row.declared_name,
                "surface": row.surface.as_str(),
                "capabilities": row.capabilities,
                "price": serde_json::to_value(&row.plugin_price).unwrap_or(Value::Null),
            })
        })
        .collect();
    let entries: Vec<Value> = db
        .list_entries()?
        .into_iter()
        .filter(|row| &row.plugin_key == key)
        .map(|row| {
            json!({
                "kind": row.kind.as_str(),
                "manifest": {
                    "name": row.local_name,
                    "description": row.description,
                    "input_schema": row.input_schema,
                    "output_schema": row.output_schema,
                    "tags": row.tags,
                    "price": serde_json::to_value(&row.plugin_price).unwrap_or(Value::Null),
                },
            })
        })
        .collect();
    let skills: Vec<Value> = db
        .list_skills()?
        .into_iter()
        .filter(|row| &row.plugin_key == key)
        .map(|row| {
            json!({
                "name": row.name,
                "description": row.description,
                "files": row.files,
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
    Ok(json!({
        "contract": plugin.contract,
        "models": models,
        "entries": entries,
        "skills": skills,
        "settings": settings,
        "hosts": plugin.hosts,
    }))
}
