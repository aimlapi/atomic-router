//! Data-plane listener: route table (D76), wire-format detection, request id, the chat
//! attempt loop and commit point (D56), `/v1/models`, and error encoding (D67).

pub mod attempts;
pub mod errors;
pub mod models;
pub mod routes;
pub mod tool_loop;

use std::path::PathBuf;
use std::sync::Arc;

use atomic_router_catalog::Catalog;
use atomic_router_provider_host::ProviderHost;
use atomic_router_telemetry::Telemetry;

/// Timeouts and limits the data plane needs (data-shapes §2).
#[derive(Debug, Clone)]
pub struct IngressConfig {
    pub body_limit_bytes: usize,
    pub first_event_ms: u64,
    pub idle_ms: u64,
    pub total_ms: u64,
    pub tool_run_ms: u64,
    pub media_ms: u64,
    pub tool_rounds: usize,
    pub refresh_min_interval_ms: u64,
}

/// Shared data-plane state built by the composition root.
pub struct IngressState {
    pub catalog: Arc<Catalog>,
    pub host: Arc<ProviderHost>,
    pub telemetry: Arc<Telemetry>,
    pub config: IngressConfig,
    pub managed_dir: PathBuf,
}

/// The data-plane axum router (route table in `routes.rs`).
pub fn router(state: Arc<IngressState>) -> axum::Router {
    routes::router(state)
}

/// Unix milliseconds now.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
