//! Wasmtime host for provider modules: engine, WIT bindings, instance pool, describe,
//! install hook and the generic invoke (P1, P2, P5; D3, D57, D82, D84, D102).

pub mod bindings;
pub mod engine;
pub mod host_api;
pub mod invoke;
pub mod pool;
pub mod realtime;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub use bindings::descriptor_to_json;
pub use host_api::url_allowed;
pub use invoke::{CallOutcome, HostInvocation, InvokeSession, InvokeStream};
pub use realtime::{RealtimePoll, RealtimeSession};

use atomic_router_shared::settings::SettingsSource;
use wasmtime::Engine;

/// Host-wide budgets and limits (data-shapes §2).
#[derive(Debug, Clone)]
pub struct HostConfig {
    pub cpu_budget_ms: u64,
    pub memory_mib: u64,
    pub max_instances: usize,
    pub describe_ms: u64,
    pub install_ms: u64,
    pub sync_ms: u64,
}

impl HostConfig {
    pub fn describe_budget(&self) -> Duration {
        Duration::from_millis(self.describe_ms)
    }

    pub fn sync_budget(&self) -> Duration {
        Duration::from_millis(self.sync_ms)
    }
}

/// What `describe()` yields: a valid descriptor JSON view, or the incompatible outcome
/// with the contract string (empty when the component type check failed, D84).
#[derive(Debug, Clone, PartialEq)]
pub enum DescribeResult {
    Descriptor(serde_json::Value),
    Incompatible { contract: String, message: String },
}

/// Failures of a single host call (D81, D84).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// The bytes are not a parseable component (install `fetch` stage).
    NotComponent(String),
    /// A deadline hit.
    Timeout,
    /// Trap, cpu budget or memory limit.
    Trap(String),
    /// The module returned a `provider-error`.
    Provider {
        status: u16,
        code: String,
        message: String,
    },
    /// Host-side protocol or configuration failure.
    Protocol(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::NotComponent(message) => write!(f, "not a component: {message}"),
            HostError::Timeout => write!(f, "timeout"),
            HostError::Trap(message) => write!(f, "wasm trap: {message}"),
            HostError::Provider {
                status,
                code,
                message,
            } => write!(f, "provider error {status} {code}: {message}"),
            HostError::Protocol(message) => write!(f, "host error: {message}"),
        }
    }
}

impl std::error::Error for HostError {}

/// The provider host: one engine, the settings source and the compiled component cache.
pub struct ProviderHost {
    pub(crate) engine: Engine,
    pub(crate) config: HostConfig,
    pub(crate) settings: Arc<dyn SettingsSource>,
    pub(crate) pool: pool::Pool,
    pub(crate) components: pool::ComponentCache,
}

impl ProviderHost {
    pub fn new(config: HostConfig, settings: Arc<dyn SettingsSource>) -> Result<Self, HostError> {
        let engine = engine::build_engine().map_err(HostError::Protocol)?;
        let pool = pool::Pool::new(config.max_instances);
        Ok(Self {
            engine,
            config,
            settings,
            pool,
            components: pool::ComponentCache::new(),
        })
    }

    /// Drops the compiled component cached for `plugin_key` (remove / update).
    pub fn unload(&self, plugin_key: &str) {
        self.components.remove(plugin_key);
    }

    pub fn config(&self) -> &HostConfig {
        &self.config
    }
}

/// Helper shared by callers: the plugin's data dir path is `<managed_dir>/plugins/<slug>/data`.
pub fn data_dir(managed_dir: &Path, slug: &str) -> std::path::PathBuf {
    managed_dir.join("plugins").join(slug).join("data")
}
