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
    /// `http-fetch` connect timeout in ms (`0` = no connect timeout, D248).
    pub(crate) connect_ms: u64,
    /// Shared `http-fetch` client built with `connect_ms`.
    pub(crate) http_client: reqwest::Client,
}

/// Default host `http-fetch` connect timeout when no config is wired (10 s, D248).
pub const DEFAULT_CONNECT_MS: u64 = 10_000;

fn build_http_client(connect_ms: u64) -> reqwest::Client {
    let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if connect_ms > 0 {
        builder = builder.connect_timeout(Duration::from_millis(connect_ms));
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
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
            connect_ms: DEFAULT_CONNECT_MS,
            http_client: build_http_client(DEFAULT_CONNECT_MS),
        })
    }

    /// Sets the `http-fetch` connect timeout in ms (`0` = disabled, D248).
    pub fn with_connect_ms(mut self, connect_ms: u64) -> Self {
        self.connect_ms = connect_ms;
        self.http_client = build_http_client(connect_ms);
        self
    }

    /// The shared `http-fetch` client (connect timeout `connect_ms`).
    pub fn http_client(&self) -> &reqwest::Client {
        &self.http_client
    }

    /// Attaches the installed-plugin/catalog lookup used by `call-plugin` (D148).
    pub fn with_dependencies(mut self, dependencies: Arc<dyn DependencyProvider>) -> Self {
        self.dependencies = dependencies;
        self
    }

    /// The host's `call-plugin` surface deadline in ms (`None` = no deadline, D248).
    pub fn surface_deadline_ms(&self, surface: Surface) -> Option<u64> {
        let value = match surface {
            Surface::Tool => self.config.tool_run_ms,
            Surface::Media => self.config.media_ms,
            Surface::Decision => self.config.decision_ms,
            Surface::AudioTts | Surface::AudioStt => self.config.audio_ms,
            Surface::Embedding => self.config.embedding_ms,
            Surface::Chat => self.config.total_ms,
            Surface::Realtime => self.config.total_ms,
        };
        (value > 0).then_some(value)
    }

    /// The attempt deadline in ms for one invocation (D248): an entry `timeout_ms`
    /// override wins (`0` = no deadline; positive clamped to 30 days); absent falls back
    /// to the surface's global key (`0` = no deadline).
    pub fn attempt_deadline_ms(
        &self,
        surface: Surface,
        entry_timeout_ms: Option<i64>,
    ) -> Option<u64> {
        match entry_timeout_ms {
            Some(0) => None,
            Some(value) => {
                Some((value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS))
            }
            None => self.surface_deadline_ms(surface),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> HostConfig {
        HostConfig {
            cpu_budget_ms: 5_000,
            memory_mib: 256,
            max_instances: 8,
            describe_ms: 5_000,
            install_ms: 30_000,
            sync_ms: 180_000,
            tool_run_ms: 60_000,
            media_ms: 300_000,
            decision_ms: 30_000,
            audio_ms: 300_000,
            embedding_ms: 30_000,
            total_ms: 0,
        }
    }

    fn make_host(config: HostConfig) -> ProviderHost {
        struct NoSettings;
        impl SettingsSource for NoSettings {
            fn snapshot(
                &self,
                _plugin_key: &str,
            ) -> atomic_router_shared::settings::SettingsSnapshot {
                atomic_router_shared::settings::SettingsSnapshot::default()
            }
        }
        ProviderHost::new(config, Arc::new(NoSettings)).expect("host")
    }

    #[test]
    fn attempt_deadline_ms_honours_entry_override_zero_and_clamp() {
        let host = make_host(config());
        assert_eq!(host.attempt_deadline_ms(Surface::Tool, None), Some(60_000));
        assert_eq!(
            host.attempt_deadline_ms(Surface::Media, None),
            Some(300_000)
        );
        assert_eq!(
            host.attempt_deadline_ms(Surface::Tool, Some(604_800_000)),
            Some(604_800_000)
        );
        assert_eq!(host.attempt_deadline_ms(Surface::Tool, Some(0)), None);
        assert_eq!(
            host.attempt_deadline_ms(Surface::Media, Some(9_999_999_999)),
            Some(atomic_router_shared::validate::MAX_TIMEOUT_MS)
        );
        assert_eq!(host.attempt_deadline_ms(Surface::Chat, None), None);
        let mut zero = config();
        zero.media_ms = 0;
        zero.total_ms = 600_000;
        let host = make_host(zero);
        assert_eq!(host.attempt_deadline_ms(Surface::Media, None), None);
        assert_eq!(host.attempt_deadline_ms(Surface::Chat, None), Some(600_000));
        let host = make_host(config()).with_connect_ms(0);
        assert_eq!(host.connect_ms, 0);
        let host = make_host(config()).with_connect_ms(2_500);
        assert_eq!(host.connect_ms, 2_500);
    }
}
