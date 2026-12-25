//! Wasmtime host for provider modules: engine, WIT bindings, instance pool, describe,
//! install hook and the generic invoke (P1, P2, P5; D3, D57, D82, D84, D102).

pub mod bindings;
pub mod engine;
pub mod host_api;
pub mod invoke;
pub mod pool;

pub use pool::WasmModule;
pub mod realtime;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub use bindings::descriptor_to_json;
pub use host_api::url_allowed;
pub use invoke::{
    AttemptSink, CallContext, CallOutcome, DependencyProvider, HostInvocation, InstalledDependency,
    InvokeSession, InvokeStream, NestedAttempt, NoDependencies,
};
pub use pool::WasmModule as LoadedWasmModule;
pub use realtime::{RealtimePoll, RealtimeSession};

use atomic_router_shared::settings::SettingsSource;
use atomic_router_shared::surface::Surface;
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
    /// Surface attempt deadlines used for nested `call-plugin` invocations (D148).
    pub tool_run_ms: u64,
    pub media_ms: u64,
    pub decision_ms: u64,
    pub audio_ms: u64,
    pub embedding_ms: u64,
    pub total_ms: u64,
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
/// Cheap to clone (every field is an `Arc` or a small handle) so a store can hold a copy
/// for nested `call-plugin` invocations (D148).
#[derive(Clone)]
pub struct ProviderHost {
    pub(crate) engine: Engine,
    pub(crate) config: HostConfig,
    pub(crate) settings: Arc<dyn SettingsSource>,
    pub(crate) pool: Arc<pool::Pool>,
    pub(crate) components: Arc<pool::ComponentCache>,
    pub(crate) wasm: Arc<pool::WasmCache>,
    pub(crate) dependencies: Arc<dyn DependencyProvider>,
}

impl ProviderHost {
    pub fn new(config: HostConfig, settings: Arc<dyn SettingsSource>) -> Result<Self, HostError> {
        let engine = engine::build_engine().map_err(HostError::Protocol)?;
        let pool = Arc::new(pool::Pool::new(config.max_instances));
        Ok(Self {
            engine,
            config,
            settings,
            pool,
            components: Arc::new(pool::ComponentCache::new()),
            wasm: Arc::new(pool::WasmCache::new()),
            dependencies: Arc::new(NoDependencies),
        })
    }

    /// Attaches the installed-plugin/catalog lookup used by `call-plugin` (D148).
    pub fn with_dependencies(mut self, dependencies: Arc<dyn DependencyProvider>) -> Self {
        self.dependencies = dependencies;
        self
    }

    /// The host's `call-plugin` configuration (surface deadlines, LIMIT of 8).
    pub fn surface_deadline_ms(&self, surface: Surface) -> u64 {
        match surface {
            Surface::Tool => self.config.tool_run_ms,
            Surface::Media => self.config.media_ms,
            Surface::Decision => self.config.decision_ms,
            Surface::AudioTts | Surface::AudioStt => self.config.audio_ms,
            Surface::Embedding => self.config.embedding_ms,
            Surface::Chat => self.config.total_ms,
            Surface::Realtime => self.config.total_ms,
        }
    }

    /// Drops the compiled component and the cached wasm module bytes for `plugin_key`
    /// (remove / update). Call after replacing `module.wasm`.
    pub fn unload(&self, plugin_key: &str) {
        self.components.remove(plugin_key);
        self.wasm.remove(plugin_key);
    }

    /// Returns the plugin's wasm module bytes and sha256 from the in-memory cache, reading
    /// and hashing `module_path` only on a miss. Invalidated by [`Self::unload`].
    pub fn load_module(
        &self,
        plugin_key: &str,
        module_path: &Path,
    ) -> Result<Arc<WasmModule>, String> {
        if let Some(module) = self.wasm.get(plugin_key) {
            return Ok(module);
        }
        let bytes = std::fs::read(module_path)
            .map_err(|error| format!("read {}: {error}", module_path.display()))?;
        let sha256 = atomic_router_shared::naming::sha256_hex(&bytes);
        let module = Arc::new(WasmModule { bytes, sha256 });
        self.wasm.insert(plugin_key.to_string(), module.clone());
        Ok(module)
    }

    /// [`Self::load_module`] off the tokio worker threads (`spawn_blocking`) (M-3).
    pub async fn load_module_async(
        &self,
        plugin_key: &str,
        module_path: &Path,
    ) -> Result<Arc<WasmModule>, String> {
        if let Some(module) = self.wasm.get(plugin_key) {
            return Ok(module);
        }
        let host = self.clone();
        let plugin_key = plugin_key.to_string();
        let module_path = module_path.to_path_buf();
        tokio::task::spawn_blocking(move || host.load_module(&plugin_key, &module_path))
            .await
            .map_err(|error| format!("wasm load task: {error}"))?
    }

    pub fn config(&self) -> &HostConfig {
        &self.config
    }
}

/// Helper shared by callers: the plugin's data dir path is `<managed_dir>/plugins/<slug>/data`.
pub fn data_dir(managed_dir: &Path, slug: &str) -> std::path::PathBuf {
    managed_dir.join("plugins").join(slug).join("data")
}
