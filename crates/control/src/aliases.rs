//! Alias admin operations: list, set, remove (data-shapes §6 ops 8–10, D72, D105).

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_store::rows::AliasRow;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;
use crate::plugins::now_ms;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// Alias charset (D136, D200): 1..=100 characters of `[A-Za-z0-9._:/-]` — `/` is allowed
/// so a canonical model name such as `openai/gpt-4o-mini` can be shadowed; whitespace and
/// control characters stay rejected. REST callers percent-encode `/` as `%2F` in the
/// `/aliases/{alias}` path.
pub fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 100
        && alias.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':' | b'/')
        })
}

fn alias_json(row: &AliasRow) -> Value {
    json!({
        "alias": row.alias,
        "target": row.target,
        "updated_at": row.updated_at,
    })
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AliasesListArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AliasArgs {
    #[arg(path)]
    pub alias: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AliasSetArgs {
    #[arg(path)]
    pub alias: String,
    #[arg(body)]
    pub target: String,
}

impl Control {
    #[admin_op(mcp = "admin_aliases_list", method = "GET", path = "/aliases")]
    /// Lists aliases ordered by alias.
    async fn aliases_list(&self, _args: AliasesListArgs) -> Result<Value, RouterError> {
        let aliases = self.db.list_aliases().map_err(store_internal)?;
        Ok(json!({
            "items": aliases.iter().map(alias_json).collect::<Vec<_>>(),
        }))
    }

    #[admin_op(mcp = "admin_aliases_set", method = "PUT", path = "/aliases/{alias}")]
    /// Sets a single-step alias to an existing canonical model name.
    async fn aliases_set(&self, args: AliasSetArgs) -> Result<Value, RouterError> {
        if !valid_alias(&args.alias) {
            return Err(RouterError::invalid_field(
                "alias",
                "alias must be 1..=100 characters of [A-Za-z0-9._:/-] (no whitespace)",
            ));
        }
        if args.alias == args.target {
            return Err(RouterError::invalid_field(
                "target",
                "alias and target must be different names",
            ));
        }
        if self
            .db
            .get_alias(&args.target)
            .map_err(store_internal)?
            .is_some()
        {
            return Err(RouterError::invalid_field(
                "target",
                format!(
                    "target {:?} is itself an alias key; point the alias at a canonical model",
                    args.target
                ),
            ));
        }
        let canonical = self.db.canonical_model_names().map_err(store_internal)?;
        if !canonical.iter().any(|name| name == &args.target) {
            return Err(RouterError::invalid_field(
                "target",
                format!("unknown canonical model {:?}", args.target),
            )
            .with_hint(
                "the alias target must be an existing canonical model name — list them with /v1/models or admin_models_list",
            )
            .with_docs(RouterError::DOCS_USAGE));
        }
        let now = now_ms();
        self.db
            .set_alias(&args.alias, &args.target, now)
            .map_err(store_internal)?;
        let row = self
            .db
            .get_alias(&args.alias)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("alias", &args.alias))?;
        Ok(alias_json(&row))
    }

    #[admin_op(
        mcp = "admin_aliases_remove",
        method = "DELETE",
        path = "/aliases/{alias}"
    )]
    /// Removes an alias.
    async fn aliases_remove(&self, args: AliasArgs) -> Result<Value, RouterError> {
        let removed = self.db.remove_alias(&args.alias).map_err(store_internal)?;
        if !removed {
            return Err(RouterError::not_found("alias", &args.alias));
        }
        Ok(json!({ "removed": true }))
    }
}
