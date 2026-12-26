//! Data-plane listener: route table (D76), wire-format detection, request id, the chat
//! attempt loop and commit point (D56), `/v1/models`, and error encoding (D67).

pub mod attempts;
pub mod errors;
pub mod images;
pub mod models;
pub mod realtime;
pub mod routes;
pub mod security;
pub mod surfaces;
pub mod tool_loop;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use atomic_router_catalog::Catalog;
use atomic_router_provider_host::ProviderHost;
use atomic_router_telemetry::Telemetry;
use atomic_router_translation::CatalogToolMode;

/// Timeouts and limits the data plane needs (data-shapes §2).
#[derive(Debug, Clone)]
pub struct IngressConfig {
    pub body_limit_bytes: usize,
    /// All timeout fields are milliseconds (or seconds for `_s`) with `0` = disabled
    /// (D248); handlers convert them to `Option<Duration>`.
    pub first_event_ms: u64,
    pub idle_ms: u64,
    pub nonstream_ms: u64,
    pub total_ms: u64,
    pub keepalive_ms: u64,
    pub tool_run_ms: u64,
    pub media_ms: u64,
    pub decision_ms: u64,
    pub audio_ms: u64,
    pub embedding_ms: u64,
    pub realtime_idle_s: u64,
    pub realtime_max_s: u64,
    /// Honour the opt-in `x-atomic-router-*-ms` per-request timeout headers (D248).
    pub allow_request_override: bool,
    pub max_realtime_sessions: usize,
    pub tool_rounds: usize,
    pub refresh_min_interval_ms: u64,
    /// The effective system-prompt injection text, `None` = disabled (D129).
    pub system_prompt: Option<String>,
    /// `[tools] merge` catalog-tool mode (D140).
    pub tools_merge: CatalogToolMode,
    /// `[tools] merge_max` cap on merged catalog entries after filtering (0 = uncapped, D147).
    pub tools_merge_max: usize,
    /// `[limits] budget_usd` (0.0 = unlimited, D141).
    pub budget_usd: f64,
    /// `[limits] budget_period` (day | month | total, D141).
    pub budget_period: String,
    /// `[auth] data_tokens` (empty = any key, D15; D136).
    pub data_tokens: Vec<String>,
    /// `[cors] allowed_origins` (empty = no CORS headers, D136).
    pub allowed_origins: Vec<String>,
    /// `[limits] rate_limit_rpm` (0 = unlimited, D136).
    pub rate_limit_rpm: u64,
}

/// Shared data-plane state built by the composition root.
pub struct IngressState {
    pub catalog: Arc<Catalog>,
    pub host: Arc<ProviderHost>,
    pub telemetry: Arc<Telemetry>,
    pub config: IngressConfig,
    pub managed_dir: PathBuf,
    /// Reserved realtime sessions (`max_realtime_sessions`, D83/D100).
    pub realtime_sessions: AtomicUsize,
    /// Fixed-window per-token rate limiter (`[limits] rate_limit_rpm`, D136).
    pub rate_limiter: std::sync::Mutex<security::RateLimiter>,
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

/// `0` = disabled (no deadline), otherwise a `Duration` (D248).
pub(crate) fn opt_ms(ms: u64) -> Option<std::time::Duration> {
    (ms > 0).then(|| std::time::Duration::from_millis(ms))
}

/// `0` = disabled, otherwise `Duration::from_secs` (D248).
pub(crate) fn opt_secs(seconds: u64) -> Option<std::time::Duration> {
    (seconds > 0).then(|| std::time::Duration::from_secs(seconds))
}

/// Awaits `future`, returning `Err(())` when the optional deadline expires (D248).
pub(crate) async fn timeout_opt<F: std::future::Future>(
    deadline: Option<tokio::time::Instant>,
    future: F,
) -> Result<F::Output, ()> {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, future)
            .await
            .map_err(|_| ()),
        None => Ok(future.await),
    }
}

/// True when an optional deadline has passed (D248).
pub(crate) fn past(deadline: Option<tokio::time::Instant>) -> bool {
    deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline)
}

/// The earlier of two optional deadlines and the name of the one that wins (D248).
pub(crate) fn earlier(
    a: Option<tokio::time::Instant>,
    a_name: &'static str,
    b: Option<tokio::time::Instant>,
    b_name: &'static str,
) -> (Option<tokio::time::Instant>, &'static str) {
    match (a, b) {
        (Some(a), Some(b)) => {
            if a <= b {
                (Some(a), a_name)
            } else {
                (Some(b), b_name)
            }
        }
        (Some(a), None) => (Some(a), a_name),
        (None, Some(b)) => (Some(b), b_name),
        (None, None) => (None, a_name),
    }
}

/// A far-future instant used where the telemetry `CallTracker` still wants an `Instant`
/// while a deadline is disabled (`0` = no deadline, D248).
pub(crate) const NO_DEADLINE: std::time::Duration =
    std::time::Duration::from_secs(60 * 60 * 24 * 365 * 100);

/// The `CallTracker` outer deadline for an optional request deadline.
pub(crate) fn tracker_deadline(deadline: Option<tokio::time::Instant>) -> tokio::time::Instant {
    deadline.unwrap_or_else(|| tokio::time::Instant::now() + NO_DEADLINE)
}
