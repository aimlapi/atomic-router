//! Wasmtime engine configuration: component-model async, epoch interruption and the
//! background epoch ticker used for the CPU budget (D31, D59, D82).

use std::sync::OnceLock;
use std::time::Duration;

use wasmtime::{Config, Engine};

/// How often the epoch is incremented; `cpu_budget_ms` is converted to ticks with it.
pub const EPOCH_TICK_MS: u64 = 10;

/// The process-wide engine: built once, with one epoch ticker thread (L-1).
static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();

/// Returns the shared engine used by every plugin store (built once per process; the
/// first call starts the single `wasm-epoch` ticker thread).
pub fn build_engine() -> Result<Engine, String> {
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config.wasm_component_model_async(true);
            config.epoch_interruption(true);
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
            Ok(engine)
        })
        .clone()
}

/// Epoch ticks for a `cpu_budget_ms` budget (at least one tick).
pub fn cpu_ticks(cpu_budget_ms: u64) -> u64 {
    (cpu_budget_ms / EPOCH_TICK_MS).max(1)
}
