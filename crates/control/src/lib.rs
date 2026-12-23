//! Admin REST plane under `/api/v1/admin` (D63, D79): the `Control` state, the 19 admin
//! operations as annotated functions (7 wired in P1: plugins and settings), the bearer
//! token check and the axum router.

pub mod auth;
pub mod plugins;
pub mod router;
pub mod settings;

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
        Self::__admin_op_settings_set_route(router)
    }
}
