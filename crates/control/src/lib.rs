//! Admin REST plane under `/api/v1/admin` (D63, D79): the `Control` state, all 19 admin
//! operations as annotated functions, the bearer token check and the axum router.

pub mod aliases;
pub mod auth;
pub mod models;
pub mod plugins;
pub mod records;
pub mod router;
pub mod settings;
pub mod tools;

use std::path::PathBuf;
use std::sync::Arc;

use atomic_router_provider_host::ProviderHost;
use atomic_router_store::Db;
use axum::Router;

pub use router::router;

/// Shared admin state: the store, the provider host and the boot-time limits.
pub struct Control {
    pub db: Arc<Db>,
    pub host: Arc<ProviderHost>,
    pub managed_dir: PathBuf,
    pub admin_token: String,
    pub max_plugin_bytes: u64,
    pub refresh_min_interval_ms: u64,
    /// Serializes plugin lifecycle mutations (install / update / remove / refresh).
    pub lifecycle: tokio::sync::Mutex<()>,
}

impl Control {
    pub fn new(
        db: Arc<Db>,
        host: Arc<ProviderHost>,
        managed_dir: PathBuf,
        admin_token: String,
        max_plugin_bytes: u64,
        refresh_min_interval_ms: u64,
    ) -> Self {
        Self {
            db,
            host,
            managed_dir,
            admin_token,
            max_plugin_bytes,
            refresh_min_interval_ms,
            lifecycle: tokio::sync::Mutex::new(()),
        }
    }

    /// Registers every admin op route on `router` (state `Arc<Control>`).
    pub(crate) fn routes(router: Router<Arc<Control>>) -> Router<Arc<Control>> {
        let router = Self::__admin_op_plugins_list_route(router);
        let router = Self::__admin_op_plugins_install_route(router);
        let router = Self::__admin_op_plugins_get_route(router);
        let router = Self::__admin_op_plugins_remove_route(router);
        let router = Self::__admin_op_plugins_refresh_route(router);
        let router = Self::__admin_op_settings_list_route(router);
        let router = Self::__admin_op_settings_set_route(router);
        let router = Self::__admin_op_aliases_list_route(router);
        let router = Self::__admin_op_aliases_set_route(router);
        let router = Self::__admin_op_aliases_remove_route(router);
        let router = Self::__admin_op_models_list_route(router);
        let router = Self::__admin_op_models_set_price_route(router);
        let router = Self::__admin_op_models_reset_price_route(router);
        let router = Self::__admin_op_tools_list_route(router);
        let router = Self::__admin_op_tools_search_route(router);
        let router = Self::__admin_op_tools_set_price_route(router);
        let router = Self::__admin_op_tools_reset_price_route(router);
        let router = Self::__admin_op_records_list_route(router);
        Self::__admin_op_records_get_route(router)
    }

    /// Metadata of all 19 admin operations (data-shapes §6), in table order: the MCP
    /// admin tool name, REST method/path, description (doc comment) and flat input schema.
    pub fn admin_ops() -> Vec<router::AdminOpMeta> {
        vec![
            Self::__admin_op_plugins_list_meta(),
            Self::__admin_op_plugins_get_meta(),
            Self::__admin_op_plugins_install_meta(),
            Self::__admin_op_plugins_remove_meta(),
            Self::__admin_op_plugins_refresh_meta(),
            Self::__admin_op_settings_list_meta(),
            Self::__admin_op_settings_set_meta(),
            Self::__admin_op_aliases_list_meta(),
            Self::__admin_op_aliases_set_meta(),
            Self::__admin_op_aliases_remove_meta(),
            Self::__admin_op_models_list_meta(),
            Self::__admin_op_models_set_price_meta(),
            Self::__admin_op_models_reset_price_meta(),
            Self::__admin_op_tools_list_meta(),
            Self::__admin_op_tools_search_meta(),
            Self::__admin_op_tools_set_price_meta(),
            Self::__admin_op_tools_reset_price_meta(),
            Self::__admin_op_records_list_meta(),
            Self::__admin_op_records_get_meta(),
        ]
    }

    /// Calls one admin op from its MCP tool name with the flat JSON argument object;
    /// `None` when no admin op has that name (data-shapes §6, D93).
    pub async fn call_admin_op(
        &self,
        mcp: &str,
        args: serde_json::Value,
    ) -> Option<Result<serde_json::Value, atomic_router_shared::error::RouterError>> {
        match mcp {
            "admin_plugins_list" => Some(Self::__admin_op_plugins_list_call(self, args).await),
            "admin_plugins_get" => Some(Self::__admin_op_plugins_get_call(self, args).await),
            "admin_plugins_install" => {
                Some(Self::__admin_op_plugins_install_call(self, args).await)
            }
            "admin_plugins_remove" => Some(Self::__admin_op_plugins_remove_call(self, args).await),
            "admin_plugins_refresh" => {
                Some(Self::__admin_op_plugins_refresh_call(self, args).await)
            }
            "admin_settings_list" => Some(Self::__admin_op_settings_list_call(self, args).await),
            "admin_settings_set" => Some(Self::__admin_op_settings_set_call(self, args).await),
            "admin_aliases_list" => Some(Self::__admin_op_aliases_list_call(self, args).await),
            "admin_aliases_set" => Some(Self::__admin_op_aliases_set_call(self, args).await),
            "admin_aliases_remove" => Some(Self::__admin_op_aliases_remove_call(self, args).await),
            "admin_models_list" => Some(Self::__admin_op_models_list_call(self, args).await),
            "admin_models_set_price" => {
                Some(Self::__admin_op_models_set_price_call(self, args).await)
            }
            "admin_models_reset_price" => {
                Some(Self::__admin_op_models_reset_price_call(self, args).await)
            }
            "admin_tools_list" => Some(Self::__admin_op_tools_list_call(self, args).await),
            "admin_tools_search" => Some(Self::__admin_op_tools_search_call(self, args).await),
            "admin_tools_set_price" => {
                Some(Self::__admin_op_tools_set_price_call(self, args).await)
            }
            "admin_tools_reset_price" => {
                Some(Self::__admin_op_tools_reset_price_call(self, args).await)
            }
            "admin_records_list" => Some(Self::__admin_op_records_list_call(self, args).await),
            "admin_records_get" => Some(Self::__admin_op_records_get_call(self, args).await),
            _ => None,
        }
    }
}
