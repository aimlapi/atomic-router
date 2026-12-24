//! Tool entry admin operations: list, search, set price, reset price (data-shapes §6
//! ops 14–17, D62, D70, D86, D105, D109).

use std::collections::HashMap;

use atomic_router_catalog::Catalog;
use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::price::sort_price;
use atomic_router_shared::surface::{EntryKind, Surface};
use atomic_router_store::rows::EntryRow;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;
use crate::models::{PriceInput, resolve_plugin, validate_price};

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

fn parse_kind(token: &str) -> Result<EntryKind, RouterError> {
    token
        .parse::<EntryKind>()
        .map_err(|_| invalid_field("kind", format!("unknown entry kind {token:?}")))
}

/// The admin `ToolEntry` shape.
pub(crate) fn tool_entry_json(plugin_id: &str, row: &EntryRow) -> Value {
    json!({
        "plugin_id": plugin_id,
        "plugin_key": row.plugin_key,
        "kind": row.kind.as_str(),
        "local_name": row.local_name,
        "mcp_name": row.mcp_name,
        "description": row.description,
        "input_schema": row.input_schema,
        "output_schema": row.output_schema,
        "tags": row.tags,
        "plugin_price": row.plugin_price,
        "price": row.price,
        "price_source": row.price_source.as_str(),
        "sort_price": row.sort_price,
        "refreshed_at": row.refreshed_at,
    })
}

fn plugin_ids(control: &Control) -> Result<HashMap<String, String>, RouterError> {
    Ok(control
        .db
        .list_plugins()
        .map_err(store_internal)?
        .into_iter()
        .map(|plugin| (plugin.plugin_key, plugin.id))
        .collect())
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolsListArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolsSearchArgs {
    #[arg(query)]
    pub q: String,
    #[arg(query)]
    pub limit: Option<i64>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub kind: String,
    #[arg(path)]
    pub local_name: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolSetPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub kind: String,
    #[arg(path)]
    pub local_name: String,
    #[arg(body)]
    pub price: PriceInput,
}

impl Control {
    #[admin_op(mcp = "admin_tools_list", method = "GET", path = "/tools")]
    /// Lists catalog tool and media entries ordered by sort_price, then mcp_name.
    async fn tools_list(&self, _args: ToolsListArgs) -> Result<Value, RouterError> {
        let plugins = plugin_ids(self)?;
        let rows = self.db.list_entries().map_err(store_internal)?;
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                let plugin_id = plugins.get(&row.plugin_key).cloned().unwrap_or_default();
                tool_entry_json(&plugin_id, row)
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    #[admin_op(mcp = "admin_tools_search", method = "GET", path = "/tools/search")]
    /// Searches catalog entries with FTS5 (same ranking as the MCP search_tool).
    async fn tools_search(&self, args: ToolsSearchArgs) -> Result<Value, RouterError> {
        let limit = args.limit.unwrap_or(10).clamp(1, 50);
        let catalog = Catalog::new(self.db.clone());
        let rows = catalog.search_tool(&args.q, limit)?;
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "name": row.name,
                    "description": row.description,
                    "plugin_id": row.plugin_id,
                    "score": row.score,
                    "price": row.price,
                    "sort_price": row.sort_price,
                })
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    #[admin_op(
        mcp = "admin_tools_set_price",
        method = "PUT",
        path = "/tools/{plugin_id}/{kind}/{local_name}/price"
    )]
    /// Sets an operator price on a tool or media entry row.
    async fn tools_set_price(&self, args: ToolSetPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let kind = parse_kind(&args.kind)?;
        let price = validate_price(args.price)?;
        let scalar = sort_price(Surface::from(kind), &price);
        let updated = self
            .db
            .set_entry_price(&plugin.plugin_key, kind, &args.local_name, &price, scalar)
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("tool", &args.local_name));
        }
        let row = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        Ok(tool_entry_json(&plugin.id, &row))
    }

    #[admin_op(
        mcp = "admin_tools_reset_price",
        method = "DELETE",
        path = "/tools/{plugin_id}/{kind}/{local_name}/price"
    )]
    /// Resets a tool or media entry row to its plugin price.
    async fn tools_reset_price(&self, args: ToolPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let kind = parse_kind(&args.kind)?;
        let existing = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        let scalar = sort_price(Surface::from(kind), &existing.plugin_price);
        let updated = self
            .db
            .reset_entry_price(&plugin.plugin_key, kind, &args.local_name, scalar)
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("tool", &args.local_name));
        }
        let row = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        Ok(tool_entry_json(&plugin.id, &row))
    }
}
