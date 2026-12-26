//! Wasmtime engine configuration: component-model async, epoch interruption, the
//! background epoch ticker used for the CPU budget (D31, D59, D82), the on-disk
//! precompiled cache under `<managed_dir>/cache/wasmtime` and the optional pooling
//! allocator behind `[limits] wasm_pooling` (D267, D269).

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use atomic_router_config::LimitsConfig;
use wasmtime::{
    Cache, CacheConfig, Config, Engine, InstanceAllocationStrategy, PoolingAllocationConfig,
};

use crate::HostError;

/// How often the epoch is incremented; `cpu_budget_ms` is converted to ticks with it.
pub const EPOCH_TICK_MS: u64 = 10;

/// The process-wide engine plus the Wasmtime precompiled `Cache` handle (built once, with
/// one epoch ticker thread; L-1).
static ENGINE: OnceLock<Result<(Engine, Option<Cache>), String>> = OnceLock::new();

/// Returns the shared engine used by every plugin store (built once per process; the
/// first call starts the single `wasm-epoch` ticker thread). `build_engine(limits,
/// managed_dir)` configures the Wasmtime precompiled cache and the optional pooling
/// allocator (D267, D269).
pub fn build_engine(limits: &LimitsConfig, managed_dir: &Path) -> Result<Engine, HostError> {
    ENGINE
        .get_or_init(|| build_engine_inner(limits, Some(managed_dir)).map_err(|e| e.to_string()))
        .clone()
        .map(|(engine, _)| engine)
        .map_err(HostError::Protocol)
}

/// The engine built with default limits and no on-disk cache (`ProviderHost::new` in tests
/// and tooling; the composition root uses [`build_engine`] with the boot limits).
pub fn build_engine_default() -> Result<Engine, HostError> {
    let limits = LimitsConfig {
        precompiled_cache: false,
        ..LimitsConfig::default()
    };
    ENGINE
        .get_or_init(|| build_engine_inner(&limits, None).map_err(|e| e.to_string()))
        .clone()
        .map(|(engine, _)| engine)
        .map_err(HostError::Protocol)
}

/// The Wasmtime precompiled cache handle for stats (`cache_hits`/`cache_misses`), when
/// enabled at boot.
pub fn precompiled_cache() -> Option<Cache> {
    ENGINE
        .get()
        .and_then(|result| result.as_ref().ok())
        .and_then(|(_, cache)| cache.clone())
}

fn build_engine_inner(
    limits: &LimitsConfig,
    managed_dir: Option<&Path>,
) -> Result<(Engine, Option<Cache>), String> {
    let mut config = Config::new();
    config.wasm_component_model_async(true);
    config.epoch_interruption(true);
    let mut cache_handle = None;
    if limits.precompiled_cache
        && limits.precompiled_cache_mib > 0
        && let Some(managed_dir) = managed_dir
    {
        let dir = managed_dir.join("cache").join("wasmtime");
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("create {}: {error}", dir.display()))?;
        let mut cache_config = CacheConfig::new();
        cache_config
            .with_directory(&dir)
            .with_files_total_size_soft_limit(limits.precompiled_cache_mib as u64 * 1024 * 1024)
            .with_file_count_soft_limit(limits.component_cache_max.max(1) as u64 * 4)
            .with_cleanup_interval(Duration::from_secs(3600));
        let cache = Cache::new(cache_config)
            .map_err(|error| format!("wasmtime cache {}: {error}", dir.display()))?;
        config.cache(Some(cache.clone()));
        cache_handle = Some(cache);
    }
    if limits.wasm_pooling {
        let memory_mib = limits.memory_mib.max(1) as u64;
        let slots = (limits.max_instances.max(1) as u64 * 9).max(9) as u32;
        let mut pool = PoolingAllocationConfig::new();
        pool.total_component_instances(slots)
            .max_component_instance_size(32 * 1024 * 1024)
            .total_core_instances(slots.saturating_mul(2))
            .max_core_instances_per_component(16)
            .max_memories_per_component(8)
            .max_tables_per_component(16)
            .total_memories(slots)
            .total_tables(slots)
            .total_stacks(slots)
            .max_memory_size(memory_mib as usize * 1024 * 1024)
            .table_elements((memory_mib as usize * 1024).max(1024))
            .max_unused_warm_slots(limits.component_cache_max.max(1) as u32);
        config.memory_reservation(memory_mib * 1024 * 1024);
        config.allocation_strategy(InstanceAllocationStrategy::Pooling(pool));
    }
    let engine = Engine::new(&config).map_err(|error| error.to_string())?;
    let ticker = engine.clone();
    std::thread::Builder::new()
        .name("wasm-epoch".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(EPOCH_TICK_MS));
                ticker.increment_epoch();
            }
        })
        .map_err(|error| error.to_string())?;
    Ok((engine, cache_handle))
}

/// Epoch ticks for a `cpu_budget_ms` budget (at least one tick).
pub fn cpu_ticks(cpu_budget_ms: u64) -> u64 {
    (cpu_budget_ms / EPOCH_TICK_MS).max(1)
}
