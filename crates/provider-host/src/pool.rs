//! The global instance cap (`max_instances`, FIFO) and the per-plugin compiled component
//! cache (D82, P1).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::component::Component;

use crate::bindings::ProviderWorldPre;
use crate::host_api::HostState;

/// One global FIFO slot pool: invocations wait for a slot; a realtime session pins one.
pub struct Pool {
    semaphore: Arc<Semaphore>,
}

impl Pool {
    pub fn new(max_instances: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(max_instances.max(1))),
        }
    }

    /// Waits for the next free instance slot (FIFO order).
    pub async fn acquire(&self) -> OwnedSemaphorePermit {
        self.semaphore
            .clone()
            .acquire_owned()
            .await
            .expect("instance pool semaphore is never closed")
    }
}

/// One plugin's wasm module bytes plus their sha256, cached in memory (M-3).
pub struct WasmModule {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// In-memory wasm module cache keyed by `plugin_key`; invalidated by `ProviderHost::unload`
/// on every install / update / remove.
#[derive(Default)]
pub struct WasmCache {
    entries: Mutex<HashMap<String, Arc<WasmModule>>>,
}

impl WasmCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, plugin_key: &str) -> Option<Arc<WasmModule>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(plugin_key)
            .cloned()
    }

    pub fn insert(&self, plugin_key: String, module: Arc<WasmModule>) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(plugin_key, module);
    }

    pub fn remove(&self, plugin_key: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(plugin_key);
    }

    /// The cached sha256 when `wasm` is the cached module's own byte slice (pointer and
    /// length match), so an invocation does not re-hash the module.
    pub fn sha_for(&self, plugin_key: &str, wasm: &[u8]) -> Option<String> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let module = entries.get(plugin_key)?;
        (module.bytes.as_ptr() == wasm.as_ptr() && module.bytes.len() == wasm.len())
            .then(|| module.sha256.clone())
    }
}

/// A compiled component plus the typed world pre-instantiation (or the type-check error
/// for a component not typed by `atomic-router:provider@0.3.0`).
pub struct Compiled {
    pub sha256: String,
    pub component: Component,
    pub pre: Option<ProviderWorldPre<HostState>>,
    pub type_error: Option<String>,
}

/// Compiled components keyed by `plugin_key`; a changed `sha256` recompiles.
pub struct ComponentCache {
    entries: Mutex<HashMap<String, Arc<Compiled>>>,
}

impl Default for ComponentCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ComponentCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, plugin_key: &str, sha256: &str) -> Option<Arc<Compiled>> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries
            .get(plugin_key)
            .filter(|entry| entry.sha256 == sha256)
            .cloned()
    }

    pub fn insert(&self, plugin_key: String, compiled: Arc<Compiled>) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(plugin_key, compiled);
    }

    pub fn remove(&self, plugin_key: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(plugin_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_cache_returns_cached_sha_for_its_own_bytes_and_invalidates() {
        let cache = WasmCache::new();
        let module = Arc::new(WasmModule {
            bytes: vec![1, 2, 3, 4],
            sha256: "abcd".to_string(),
        });
        cache.insert("local:a".to_string(), module.clone());
        let loaded = cache.get("local:a").expect("cached");
        assert_eq!(
            cache.sha_for("local:a", &loaded.bytes).as_deref(),
            Some("abcd")
        );
        assert_eq!(cache.sha_for("local:a", &[1, 2, 3, 4]), None);
        assert_eq!(cache.sha_for("local:b", &loaded.bytes), None);
        cache.remove("local:a");
        assert!(cache.get("local:a").is_none());
    }
}
