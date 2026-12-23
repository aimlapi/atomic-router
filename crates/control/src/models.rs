//! Model admin operations: list, set price, reset price (data-shapes §6 ops 11–13, D62,
//! D86, D105, D109).

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::price::{Price, PriceRule, sort_price};
use atomic_router_shared::surface::Surface;
use atomic_router_store::rows::{ModelRow, PluginRow};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;

pub(crate) const MAX_PRICE_RULES: usize = 64;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

/// The `price` body of the price operations (a JSON-schema-able mirror of
/// [`atomic_router_shared::price::Price`]).
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
pub struct PriceInput {
    pub currency: String,
    pub rules: Vec<PriceRuleInput>,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
pub struct PriceRuleInput {
    pub measure: String,
    pub rate: f64,
    pub per: f64,
}

/// Validates a `Price` (USD only, `per > 0`, `rate >= 0` finite, ≤ 64 rules, non-empty
/// measure) → `invalid_request` with `details.field = "price"` on failure.
pub(crate) fn validate_price(input: PriceInput) -> Result<Price, RouterError> {
    let invalid = |message: String| invalid_field("price", message);
    if input.currency != "USD" {
        return Err(invalid(format!(
            "price.currency must be \"USD\", got {:?}",
            input.currency
        )));
    }
    if input.rules.len() > MAX_PRICE_RULES {
        return Err(invalid(format!(
            "price.rules: at most {MAX_PRICE_RULES} allowed, got {}",
            input.rules.len()
        )));
    }
    let mut rules = Vec::with_capacity(input.rules.len());
    for (index, rule) in input.rules.into_iter().enumerate() {
        if rule.measure.is_empty() {
            return Err(invalid(format!(
                "price.rules[{index}].measure must be a non-empty string"
            )));
        }
        if !rule.rate.is_finite() || rule.rate < 0.0 {
            return Err(invalid(format!(
                "price.rules[{index}].rate must be a finite number >= 0"
            )));
        }
        if !rule.per.is_finite() || rule.per <= 0.0 {
            return Err(invalid(format!(
                "price.rules[{index}].per must be a finite number > 0"
            )));
        }
        rules.push(PriceRule {
            measure: rule.measure,
            rate: rule.rate,
            per: rule.per,
        });
    }
    Ok(Price {
        currency: "USD".to_string(),
        rules,
    })
}

/// The admin `Model` shape.
pub(crate) fn model_json(plugin_id: &str, row: &ModelRow) -> Value {
    json!({
        "plugin_id": plugin_id,
        "plugin_key": row.plugin_key,
        "surface": row.surface.as_str(),
        "declared_name": row.declared_name,
        "name": row.name,
        "capabilities": row.capabilities,
        "plugin_price": row.plugin_price,
        "price": row.price,
        "price_source": row.price_source.as_str(),
        "sort_price": row.sort_price,
        "refreshed_at": row.refreshed_at,
    })
}

pub(crate) fn resolve_plugin(control: &Control, id_or_key: &str) -> Result<PluginRow, RouterError> {
    control
        .db
        .get_plugin(id_or_key)
        .map_err(store_internal)?
        .ok_or_else(|| RouterError::not_found("plugin", id_or_key))
}

pub(crate) fn parse_surface(token: &str) -> Result<Surface, RouterError> {
    token
        .parse::<Surface>()
        .map_err(|_| invalid_field("surface", format!("unknown surface {token:?}")))
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ModelsListArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ModelPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub surface: String,
    #[arg(path)]
    pub declared_name: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ModelSetPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub surface: String,
    #[arg(path)]
    pub declared_name: String,
    #[arg(body)]
    pub price: PriceInput,
}

impl Control {
    #[admin_op(mcp = "admin_models_list", method = "GET", path = "/models")]
    /// Lists catalog models with their effective and plugin prices.
    async fn models_list(&self, _args: ModelsListArgs) -> Result<Value, RouterError> {
        let plugins: std::collections::HashMap<String, String> = self
            .db
            .list_plugins()
            .map_err(store_internal)?
            .into_iter()
            .map(|plugin| (plugin.plugin_key, plugin.id))
            .collect();
        let rows = self.db.list_models().map_err(store_internal)?;
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                let plugin_id = plugins.get(&row.plugin_key).cloned().unwrap_or_default();
                model_json(&plugin_id, row)
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    #[admin_op(
        mcp = "admin_models_set_price",
        method = "PUT",
        path = "/models/{plugin_id}/{surface}/{declared_name}/price"
    )]
    /// Sets an operator price on a model row.
    async fn models_set_price(&self, args: ModelSetPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let surface = parse_surface(&args.surface)?;
        let price = validate_price(args.price)?;
        let scalar = sort_price(surface, &price);
        let updated = self
            .db
            .set_model_price(
                &plugin.plugin_key,
                surface,
                &args.declared_name,
                &price,
                scalar,
            )
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("model", &args.declared_name));
        }
        let row = self
            .db
            .get_model(&plugin.plugin_key, surface, &args.declared_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("model", &args.declared_name))?;
        Ok(model_json(&plugin.id, &row))
    }

    #[admin_op(
        mcp = "admin_models_reset_price",
        method = "DELETE",
        path = "/models/{plugin_id}/{surface}/{declared_name}/price"
    )]
    /// Resets a model row to its plugin price.
    async fn models_reset_price(&self, args: ModelPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let surface = parse_surface(&args.surface)?;
        let existing = self
            .db
            .get_model(&plugin.plugin_key, surface, &args.declared_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("model", &args.declared_name))?;
        let scalar = sort_price(surface, &existing.plugin_price);
        let updated = self
            .db
            .reset_model_price(&plugin.plugin_key, surface, &args.declared_name, scalar)
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("model", &args.declared_name));
        }
        let row = self
            .db
            .get_model(&plugin.plugin_key, surface, &args.declared_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("model", &args.declared_name))?;
        Ok(model_json(&plugin.id, &row))
    }
}
