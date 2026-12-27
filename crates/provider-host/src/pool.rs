//! The global instance cap (`max_instances`, FIFO), bounded in-memory wasm/module caches
//! (count + byte LRU, D267) and their statistics.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// Bounded LRU map (D267): hits/updates move a key to the newest position; eviction pops
/// the least-recently-used entry first. `seq` is a monotonic counter (deterministic in
/// tests); `max_count == 0` / `max_bytes == 0` mean unlimited for that dimension.
pub struct Lru<K: Eq + Hash + Clone, V> {
    entries: HashMap<K, (u64, usize, V)>,
    order: BTreeMap<u64, K>,
    seq: u64,
    total_bytes: usize,
    max_count: usize,
    max_bytes: usize,
    evictions: u64,
}

impl<K: Eq + Hash + Clone, V> Lru<K, V> {
    pub fn new(max_count: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            seq: 0,
            total_bytes: 0,
            max_count,
            max_bytes,
            evictions: 0,
        }
    }

    fn touch(&mut self, key: &K) -> bool {
        let Some((old_seq, _, _)) = self.entries.get(key) else {
            return false;
        };
        let old_seq = *old_seq;
        self.seq = self.seq.saturating_add(1);
        let new_seq = self.seq;
        self.order.remove(&old_seq);
        self.order.insert(new_seq, key.clone());
        if let Some((seq, _, _)) = self.entries.get_mut(key) {
            *seq = new_seq;
        }
        true
    }

    /// Returns the value and marks the key most-recently-used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if !self.touch(key) {
            return None;
        }
        self.entries.get(key).map(|(_, _, value)| value)
    }

    /// Returns the value without touching the recency order (e.g. a sha check).
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(_, _, value)| value)
    }

    /// Inserts or replaces `key` and evicts least-recently-used entries until both caps
    /// hold; returns the evicted `(key, value)` pairs in eviction order. A replaced value
    /// is not counted as an eviction.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) -> Vec<(K, V)> {
        if let Some((old_seq, old_bytes, _)) = self.entries.remove(&key) {
            self.order.remove(&old_seq);
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
        }
        self.seq = self.seq.saturating_add(1);
        let seq = self.seq;
        self.order.insert(seq, key.clone());
        self.entries.insert(key, (seq, bytes, value));
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        let mut evicted = Vec::new();
        loop {
            let over_count = self.max_count > 0 && self.entries.len() > self.max_count;
            let over_bytes = self.max_bytes > 0 && self.total_bytes > self.max_bytes;
            if !over_count && !over_bytes {
                break;
            }
            let Some((&oldest_seq, _)) = self.order.iter().next() else {
                break;
            };
            let Some(victim) = self.order.remove(&oldest_seq) else {
                break;
            };
            if let Some((_, victim_bytes, victim_value)) = self.entries.remove(&victim) {
                self.total_bytes = self.total_bytes.saturating_sub(victim_bytes);
                self.evictions += 1;
                evicted.push((victim, victim_value));
            }
        }
        evicted
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let (seq, bytes, value) = self.entries.remove(key)?;
        self.order.remove(&seq);
        self.total_bytes = self.total_bytes.saturating_sub(bytes);
        Some(value)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }
}

/// Identity of the module file the bytes were read from (S2): a cached module is only
/// reused while the path still names the same file (atomic replace changes the inode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmFileId {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
}

/// One plugin's wasm module bytes plus their sha256, cached in memory (M-3).
pub struct WasmModule {
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub file_id: WasmFileId,
}

/// In-memory wasm module cache keyed by `plugin_key`, bounded by a byte LRU (D267);
/// invalidated by `ProviderHost::unload` on every install / update / remove.
pub struct WasmCache {
    inner: Mutex<Lru<String, Arc<WasmModule>>>,
}

impl Default for WasmCache {
    fn default() -> Self {
        Self::new(0)
    }
}

impl WasmCache {
    /// `max_bytes == 0` = unlimited.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(Lru::new(0, max_bytes)),
        }
    }

    pub fn get(&self, plugin_key: &str) -> Option<Arc<WasmModule>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&plugin_key.to_string())
            .cloned()
    }

    pub fn insert(&self, plugin_key: String, module: Arc<WasmModule>) -> Vec<String> {
        let bytes = module.bytes.len();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let evicted: Vec<String> = inner
            .insert(plugin_key, module, bytes)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        for key in &evicted {
            tracing::debug!(cache = "wasm", plugin = %key, "evicted");
        }
        evicted
    }

    pub fn remove(&self, plugin_key: &str) -> Option<Arc<WasmModule>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&plugin_key.to_string())
    }

    /// The cached sha256 when `wasm` is the cached module's own byte slice (pointer and
    /// length match), so an invocation does not re-hash the module.
    pub fn sha_for(&self, plugin_key: &str, wasm: &[u8]) -> Option<String> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let module = inner.peek(&plugin_key.to_string())?;
        (module.bytes.as_ptr() == wasm.as_ptr() && module.bytes.len() == wasm.len())
            .then(|| module.sha256.clone())
    }

    pub fn stats(&self) -> (usize, usize, u64) {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (inner.len(), inner.total_bytes(), inner.evictions())
    }
}

/// A compiled component plus the typed world pre-instantiation (or the type-check error
/// for a component not typed by `atomic-router:provider@0.4.0`), its cache size and compile time.
pub struct Compiled {
    pub sha256: String,
    pub component: Component,
    pub pre: Option<ProviderWorldPre<HostState>>,
    pub type_error: Option<String>,
    /// Serialized artifact length when the precompiled cache is enabled, else the
    /// documented `wasm.len() * 4` estimate (D267).
    pub size_bytes: usize,
    pub compiled_at_ms: i64,
}

/// Compiled components keyed by `plugin_key`, bounded by count + byte LRU (D267); a changed
/// `sha256` recompiles. Eviction is safe because `Compiled` is held through an `Arc` and
/// `InstancePre` keeps the `Component` alive for every in-flight invocation.
type InflightMap = HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>;

pub struct ComponentCache {
    inner: Mutex<Lru<String, Arc<Compiled>>>,
    inflight: Mutex<InflightMap>,
    compile_requests: AtomicU64,
    compile_misses: AtomicU64,
    compile_errors: AtomicU64,
}

impl Default for ComponentCache {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl ComponentCache {
    /// `max_count == 0` / `max_bytes == 0` = unlimited.
    pub fn new(max_count: usize, max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(Lru::new(max_count, max_bytes)),
            inflight: Mutex::new(HashMap::new()),
            compile_requests: AtomicU64::new(0),
            compile_misses: AtomicU64::new(0),
            compile_errors: AtomicU64::new(0),
        }
    }

    pub fn get(&self, plugin_key: &str, sha256: &str) -> Option<Arc<Compiled>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = plugin_key.to_string();
        let matches = inner.peek(&key).is_some_and(|entry| entry.sha256 == sha256);
        if !matches {
            return None;
        }
        inner.get(&key).cloned()
    }

    pub fn insert(
        &self,
        plugin_key: String,
        compiled: Arc<Compiled>,
    ) -> Vec<(String, Arc<Compiled>)> {
        let bytes = compiled.size_bytes;
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let evicted = inner.insert(plugin_key, compiled, bytes);
        for (key, entry) in &evicted {
            tracing::debug!(
                cache = "component",
                plugin = %key,
                bytes = entry.size_bytes,
                "evicted"
            );
        }
        evicted
    }

    pub fn remove(&self, plugin_key: &str) -> Option<Arc<Compiled>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&plugin_key.to_string())
    }

    /// The single-flight gate for `(plugin_key, sha256)`; the returned mutex serializes
    /// concurrent cold compiles of the same artifact.
    pub fn inflight(&self, plugin_key: &str, sha256: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.entry((plugin_key.to_string(), sha256.to_string()))
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Drops an idle single-flight entry once the last waiter released it.
    pub fn release_inflight(&self, plugin_key: &str, sha256: &str) {
        let mut map = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(gate) = map.get(&(plugin_key.to_string(), sha256.to_string()))
            && Arc::strong_count(gate) == 1
        {
            map.remove(&(plugin_key.to_string(), sha256.to_string()));
        }
    }

    pub fn record_request(&self) {
        self.compile_requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_miss(&self) {
        self.compile_misses.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_error(&self) {
        self.compile_errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn stats(&self) -> (usize, usize, u64, u64, u64, u64) {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            inner.len(),
            inner.total_bytes(),
            inner.evictions(),
            self.compile_requests.load(Ordering::Relaxed),
            self.compile_misses.load(Ordering::Relaxed),
            self.compile_errors.load(Ordering::Relaxed),
        )
    }

    pub fn clear(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (max_count, max_bytes) = (inner.max_count, inner.max_bytes);
        *inner = Lru::new(max_count, max_bytes);
    }
}

/// A snapshot of the host caches and compile counters for `/metrics` (D267).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub wasm_entries: usize,
    pub wasm_bytes: usize,
    pub wasm_evictions: u64,
    pub component_entries: usize,
    pub component_bytes: usize,
    pub component_evictions: u64,
    pub compile_requests: u64,
    pub compile_misses: u64,
    pub compile_errors: u64,
    pub precompiled_hits: u64,
    pub precompiled_misses: u64,
    pub instances_live: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_touch_reorders_and_count_eviction_returns_victims_in_order() {
        let mut lru: Lru<String, usize> = Lru::new(2, 0);
        assert!(lru.insert("a".into(), 1, 1).is_empty());
        assert!(lru.insert("b".into(), 2, 1).is_empty());
        // Touch `a` so `b` becomes the least-recently-used entry.
        assert_eq!(lru.get(&"a".to_string()), Some(&1));
        assert_eq!(
            lru.insert("c".into(), 3, 1)
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>(),
            vec!["b".to_string()]
        );
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.evictions(), 1);
        assert_eq!(
            lru.insert("d".into(), 4, 1)
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>(),
            vec!["a".to_string()]
        );
    }

    #[test]
    fn lru_byte_eviction_and_replacement_accounting() {
        let mut lru: Lru<String, usize> = Lru::new(0, 10);
        assert!(lru.insert("a".into(), 1, 6).is_empty());
        assert!(lru.insert("b".into(), 2, 4).is_empty());
        assert_eq!(lru.total_bytes(), 10);
        assert_eq!(
            lru.insert("c".into(), 3, 5)
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>(),
            vec!["a".to_string()]
        );
        assert_eq!(lru.total_bytes(), 9);
        // Replacing `b` (4 bytes) with 2 bytes updates the byte total.
        assert!(lru.insert("b".into(), 9, 2).is_empty());
        assert_eq!(lru.total_bytes(), 7);
        assert_eq!(lru.get(&"b".to_string()), Some(&9));
    }

    #[test]
    fn lru_zero_is_unlimited_and_remove_works() {
        let mut lru: Lru<String, usize> = Lru::new(0, 0);
        for index in 0..1000 {
            lru.insert(format!("k{index}"), index, 1_000_000);
        }
        assert_eq!(lru.len(), 1000);
        assert_eq!(lru.total_bytes(), 1_000_000_000);
        assert!(lru.remove(&"k0".to_string()).is_some());
        assert!(lru.remove(&"k0".to_string()).is_none());
        assert_eq!(lru.len(), 999);
    }

    fn test_id() -> WasmFileId {
        WasmFileId {
            len: 0,
            modified: None,
            #[cfg(unix)]
            dev: 0,
            #[cfg(unix)]
            ino: 0,
        }
    }

    #[test]
    fn wasm_cache_returns_cached_sha_for_its_own_bytes_and_invalidates() {
        let cache = WasmCache::new(0);
        let module = Arc::new(WasmModule {
            bytes: vec![1, 2, 3, 4],
            sha256: "abcd".to_string(),
            file_id: test_id(),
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

    #[test]
    fn wasm_cache_evicts_by_byte_cap() {
        let cache = WasmCache::new(5);
        cache.insert(
            "a".to_string(),
            Arc::new(WasmModule {
                bytes: vec![0; 3],
                sha256: "a".into(),
                file_id: test_id(),
            }),
        );
        let evicted = cache.insert(
            "b".to_string(),
            Arc::new(WasmModule {
                bytes: vec![0; 3],
                sha256: "b".into(),
                file_id: test_id(),
            }),
        );
        assert_eq!(evicted, vec!["a".to_string()]);
        assert!(cache.get("a").is_none());
        assert!(cache.get("b").is_some());
        assert_eq!(cache.stats(), (1, 3, 1));
    }
}
