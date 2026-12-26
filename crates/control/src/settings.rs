//! Settings admin operations: list (masked secrets unless `reveal=true`) and set
//! (`{"value": null}` clears; otherwise kind-validated) — data-shapes §6 ops 6–7, D73, D102.
//! Over MCP, `reveal=true` only returns plaintext when `[mcp] reveal_secrets = true` or the
//! request carries the admin bearer token; otherwise the call is treated as `reveal=false`
//! and secrets stay masked `"••••"` (D135). REST reveal (bearer-gated) is unchanged.

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::SettingKind;
use atomic_router_shared::validate::validate_setting_value;
use atomic_router_store::rows::SettingRow;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;
use crate::plugins::now_ms;

const SECRET_MASK: &str = "••••";

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// The admin `Setting` shape: the operator value, secret values masked unless revealed
/// (data-shapes §6).
fn setting_json(row: &SettingRow, reveal: bool) -> Value {
    let value = match (row.kind, reveal) {
        (SettingKind::Oauth, _) => None,
        (SettingKind::Secret, false) => row.value.as_ref().map(|_| SECRET_MASK.to_string()),
        _ => row.value.clone(),
    };
    json!({
        "plugin_id": row.plugin_id,
        "plugin_key": row.plugin_key,
        "name": row.name,
        "kind": row.kind.as_str(),
        "required": row.required,
        "default": row.default,
        "description": row.description,
        "value": value,
    })
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SettingsListArgs {
    #[arg(query)]
    pub plugin_id: Option<String>,
    #[arg(query)]
    pub reveal: Option<bool>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SettingSetArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub name: String,
    #[arg(body)]
    pub value: Value,
}

impl Control {
    #[admin_op(mcp = "admin_settings_list", method = "GET", path = "/settings")]
    /// Lists setting descriptors with their operator values; secrets masked unless reveal=true.
    async fn settings_list(&self, args: SettingsListArgs) -> Result<Value, RouterError> {
        let reveal = args.reveal.unwrap_or(false);
        let plugin_key = match args.plugin_id.as_deref() {
            Some(reference) => Some(self.resolve_plugin_ref(reference)?.plugin_key),
            None => None,
        };
        let rows = self
            .db
            .list_settings(plugin_key.as_deref())
            .map_err(store_internal)?;
        Ok(json!({
            "items": rows.iter().map(|row| setting_json(row, reveal)).collect::<Vec<_>>(),
        }))
    }

    #[admin_op(
        mcp = "admin_settings_set",
        method = "PUT",
        path = "/settings/{plugin_id}/{name}"
    )]
    /// Sets the operator value of a declared setting; null clears it.
    async fn settings_set(&self, args: SettingSetArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let missing_setting = || {
            RouterError::new(
                ErrorKind::NotFound,
                format!("plugin {} has no setting named {:?}", plugin.id, args.name),
            )
            .with_details(json!({ "resource": "setting", "id": args.name, "plugin_id": plugin.id }))
            .with_hint(format!(
                "call admin_settings_list?plugin_id={} to list settings",
                plugin.id
            ))
            .with_docs(RouterError::DOCS_USAGE)
        };
        let existing = self
            .db
            .get_setting(&plugin.plugin_key, &args.name)
            .map_err(store_internal)?
            .ok_or_else(missing_setting)?;
        let value: Option<String> = match &args.value {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            _ => {
                return Err(
                    RouterError::invalid_field("value", "value must be a string or null")
                        .with_hint(
                            "send {\"value\": \"<string>\"}, or {\"value\": null} to clear it",
                        )
                        .with_example("{\"value\": \"sk-…\"}")
                        .with_docs(RouterError::DOCS_USAGE),
                );
            }
        };
        if existing.kind == SettingKind::Oauth && value.is_some() {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "oauth settings are set by connecting an account",
            )
            .with_field("value"));
        }
        if let Some(text) = &value
            && let Err(expectation) = validate_setting_value(existing.kind, text)
        {
            return Err(RouterError::invalid_field(
                "value",
                format!(
                    "setting {:?} expects {expectation}, got {text:?}",
                    args.name
                ),
            )
            .with_hint(format!(
                "fix the value; {{\"value\": null}} clears {:?}",
                args.name
            ))
            .with_docs(RouterError::DOCS_USAGE));
        }
        let now = now_ms();
        let updated = self
            .db
            .set_setting_value(&plugin.plugin_key, &args.name, value.as_deref(), now)
            .map_err(store_internal)?;
        if !updated {
            return Err(missing_setting());
        }
        // A setting change on a dynamic plugin marks its catalog TTL expired and wakes the
        // background sync loop so the new configuration is synced immediately instead of
        // waiting for the next tick (D147, D149, D155, D185). The call returns before the
        // sync runs; single flight and `sync_ms` bound it.
        if plugin.catalog_ttl_s > 0 {
            self.db
                .reset_plugin_synced(&plugin.plugin_key)
                .map_err(store_internal)?;
            self.wake_catalog_sync();
        }
        let row = self
            .db
            .get_setting(&plugin.plugin_key, &args.name)
            .map_err(store_internal)?
            .ok_or_else(missing_setting)?;
        Ok(setting_json(&row, false))
    }
}
