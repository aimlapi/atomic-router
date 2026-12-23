//! Descriptor validation and ingestion into catalog rows: composite `mcp_name`, canonical
//! model name through aliases, `sort_price`, and the pre-hook catalog write (D62, D64,
//! D84, D86, D99, D105, D108).

use std::collections::HashMap;
use std::str::FromStr;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::{Price, sort_price};
use atomic_router_shared::surface::{EntryKind, PriceSource, SettingKind, Surface};
use atomic_router_shared::validate;
use atomic_router_store::Db;
use atomic_router_store::rows::{EntryRow, ModelRow, SettingDesc, SkillFile, SkillRow};
use serde_json::Value;

/// The validated, ready-to-write catalog of one descriptor.
#[derive(Debug, Clone, Default)]
pub struct Prepared {
    pub descriptors: Vec<SettingDesc>,
    pub models: Vec<ModelRow>,
    pub entries: Vec<EntryRow>,
    pub skills: Vec<SkillRow>,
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
    if let Some(entries) = descriptor.get("entries").and_then(Value::as_array) {
        for entry in entries {
            let name = entry
                .get("manifest")
                .and_then(|manifest| manifest.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mcp_name = naming::mcp_name(plugin_key, name);
            if let Some(existing) = db.get_entry_by_mcp_name(&mcp_name).map_err(internal)?
                && existing.plugin_key != plugin_key
            {
                return Err(RouterError::conflict_mcp_name(mcp_name));
            }
        }
    }
    Ok(())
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
/// (setting values and operator prices are preserved by `store`).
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
    )
    .map_err(internal)?;
    Ok(())
}
