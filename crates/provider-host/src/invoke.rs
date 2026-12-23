//! describe / install / invoke over the WIT world: type check, store creation, budgets and
//! result mapping (P1; P2/P5 extend invoke).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use atomic_router_shared::settings::SettingsSnapshot;
use atomic_router_shared::surface::Surface;
use tokio::sync::OwnedSemaphorePermit;
use wasmtime::component::{Linker, ResourceTable, StreamReader};
use wasmtime::{Store, StoreLimitsBuilder};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder};

use crate::bindings::atomic_router::provider::types as wit;
use crate::bindings::{CONTRACT, ProviderWorldPre, descriptor_to_json};
use crate::engine::cpu_ticks;
use crate::host_api::HostState;
use crate::pool::Compiled;
use crate::{DescribeResult, HostError, ProviderHost};

/// A caller's invocation request in shared vocabulary (D90).
#[derive(Debug, Clone)]
pub struct HostInvocation {
    pub surface: Surface,
    pub model: Option<String>,
    pub entry: Option<String>,
    pub payload: Vec<u8>,
}

/// A stream result kept alive by its store (P2 consumes it).
pub struct InvokeStream {
    pub store: Store<HostState>,
    pub reader: StreamReader<Vec<u8>>,
    pub permit: OwnedSemaphorePermit,
}

/// A realtime session handle kept alive by its store (P5 consumes it).
pub struct InvokeSession {
    pub store: Store<HostState>,
    pub outbound: StreamReader<Vec<u8>>,
    pub permit: OwnedSemaphorePermit,
}

/// The three `call-result` shapes (provider-contract.md).
pub enum CallOutcome {
    Complete(Vec<u8>),
    Stream(InvokeStream),
    Session(InvokeSession),
}

fn surface_to_wit(surface: Surface) -> wit::Surface {
    match surface {
        Surface::Chat => wit::Surface::Chat,
        Surface::Realtime => wit::Surface::Realtime,
        Surface::Decision => wit::Surface::Decision,
        Surface::AudioTts => wit::Surface::AudioTts,
        Surface::AudioStt => wit::Surface::AudioStt,
        Surface::Embedding => wit::Surface::Embedding,
        Surface::Tool => wit::Surface::Tool,
        Surface::Media => wit::Surface::Media,
    }
}

fn provider_error(error: wit::ProviderError) -> HostError {
    HostError::Provider {
        status: error.status,
        code: error.code,
        message: error.message,
    }
}

fn build_linker(engine: &wasmtime::Engine) -> Result<Linker<HostState>, String> {
    let mut linker = Linker::new(engine);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|error| error.to_string())?;
    wasmtime_wasi::p3::add_to_linker(&mut linker).map_err(|error| error.to_string())?;
    crate::bindings::atomic_router::provider::host_api::add_to_linker::<
        _,
        wasmtime::component::HasSelf<_>,
    >(&mut linker, |state| state)
    .map_err(|error| error.to_string())?;
    Ok(linker)
}

impl ProviderHost {
    /// Compiles the component (or reuses the cached one for the same sha256) and performs
    /// the authoritative component-type check against `atomic-router:provider@0.1.0`.
    pub(crate) fn compile(
        &self,
        plugin_key: &str,
        wasm: &[u8],
    ) -> Result<Arc<Compiled>, HostError> {
        let sha256 = atomic_router_shared::naming::sha256_hex(wasm);
        if let Some(compiled) = self.components.get(plugin_key, &sha256) {
            return Ok(compiled);
        }
        let component = wasmtime::component::Component::new(&self.engine, wasm)
            .map_err(|error| HostError::NotComponent(error.to_string()))?;
        let linker = build_linker(&self.engine).map_err(HostError::Protocol)?;
        let (pre, type_error) = match linker
            .instantiate_pre(&component)
            .and_then(ProviderWorldPre::new)
        {
            Ok(pre) => (Some(pre), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let compiled = Arc::new(Compiled {
            sha256,
            component,
            pre,
            type_error,
        });
        self.components
            .insert(plugin_key.to_string(), compiled.clone());
        Ok(compiled)
    }

    /// Creates a fresh store for one call: settings snapshot, `/data` preopen, memory limit
    /// and the CPU-budget epoch deadline.
    pub(crate) fn make_store(
        &self,
        plugin_key: &str,
        hosts: &[String],
        data_dir: &Path,
        snapshot: SettingsSnapshot,
    ) -> Result<Store<HostState>, HostError> {
        let mut builder = WasiCtxBuilder::new();
        builder
            .preopened_dir(data_dir, "/data", FsPerms::ReadWrite)
            .map_err(|error| {
                HostError::Protocol(format!("preopen {} failed: {error}", data_dir.display()))
            })?;
        let limits = StoreLimitsBuilder::new()
            .memory_size((self.config.memory_mib as usize).saturating_mul(1024 * 1024))
            .build();
        let state = HostState {
            ctx: builder.build(),
            table: ResourceTable::new(),
            settings: snapshot,
            plugin_key: plugin_key.to_string(),
            hosts: hosts.to_vec(),
            limits,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(cpu_ticks(self.config.cpu_budget_ms));
        Ok(store)
    }

    /// Calls the module's `describe()` within `describe_ms` and maps the outcome:
    /// a valid contract yields the descriptor JSON view; a wrong contract or a failed type
    /// check yields `Incompatible` (contract `""` for the type check, D84).
    pub async fn describe(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
    ) -> Result<DescribeResult, HostError> {
        let compiled = self.compile(plugin_key, wasm)?;
        let Some(pre) = compiled.pre.clone() else {
            return Ok(DescribeResult::Incompatible {
                contract: String::new(),
                message: compiled
                    .type_error
                    .clone()
                    .unwrap_or_else(|| "component type check failed".to_string()),
            });
        };
        let _permit = self.pool.acquire().await;
        let snapshot = self.settings.snapshot(plugin_key);
        let mut store = self.make_store(plugin_key, hosts, data_dir, snapshot)?;
        let deadline = self.config.describe_budget();
        let outcome = tokio::time::timeout(deadline, async {
            let bindings = pre
                .instantiate_async(&mut store)
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let guest = bindings.atomic_router_provider_provider();
            let (result,) = guest
                .func_describe()
                .call_async(&mut store, ())
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            match result {
                Ok(descriptor) => {
                    if descriptor.contract == CONTRACT {
                        Ok(DescribeResult::Descriptor(descriptor_to_json(&descriptor)))
                    } else {
                        Ok(DescribeResult::Incompatible {
                            message: format!(
                                "contract mismatch: expected {CONTRACT}, got {}",
                                descriptor.contract
                            ),
                            contract: descriptor.contract.clone(),
                        })
                    }
                }
                Err(error) => Err(provider_error(error)),
            }
        })
        .await;
        match outcome {
            Ok(result) => result,
            Err(_) => Err(HostError::Timeout),
        }
    }

    /// Runs the `install()` hook within `budget` (the remaining part of `install_ms`).
    pub async fn install(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
        budget: Duration,
    ) -> Result<(), HostError> {
        let compiled = self.compile(plugin_key, wasm)?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        let _permit = self.pool.acquire().await;
        let snapshot = self.settings.snapshot(plugin_key);
        let mut store = self.make_store(plugin_key, hosts, data_dir, snapshot)?;
        let outcome = tokio::time::timeout(budget, async {
            let bindings = pre
                .instantiate_async(&mut store)
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let guest = bindings.atomic_router_provider_provider();
            let (result,) = guest
                .func_install()
                .call_async(&mut store, ())
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            match result {
                Ok(_) => Ok(()),
                Err(error) => Err(provider_error(error)),
            }
        })
        .await;
        match outcome {
            Ok(result) => result,
            Err(_) => Err(HostError::Timeout),
        }
    }

    /// Generic invoke: one call bounded by `deadline` and the standard CPU/memory budget,
    /// returning the module's `complete`, `stream` or `session` result.
    pub async fn invoke(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
        invocation: &HostInvocation,
        deadline: Duration,
    ) -> Result<CallOutcome, HostError> {
        let compiled = self.compile(plugin_key, wasm)?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        let permit = self.pool.acquire().await;
        let snapshot = self.settings.snapshot(plugin_key);
        let mut store = self.make_store(plugin_key, hosts, data_dir, snapshot)?;
        let call = wit::Invocation {
            surface: surface_to_wit(invocation.surface),
            model: invocation.model.clone(),
            entry: invocation.entry.clone(),
            payload: invocation.payload.clone(),
            inbound: None,
        };
        enum Raw {
            Complete(Vec<u8>),
            Stream(StreamReader<Vec<u8>>),
            Session(StreamReader<Vec<u8>>),
        }
        let outcome = tokio::time::timeout(deadline, async {
            let bindings = pre
                .instantiate_async(&mut store)
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let guest = bindings.atomic_router_provider_provider();
            let (result,) = guest
                .func_invoke()
                .call_async(&mut store, (call,))
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            match result {
                Ok(wit::CallResult::Complete(bytes)) => Ok(Raw::Complete(bytes)),
                Ok(wit::CallResult::Stream(reader)) => Ok(Raw::Stream(reader)),
                Ok(wit::CallResult::Session(handle)) => Ok(Raw::Session(handle.outbound)),
                Err(error) => Err(provider_error(error)),
            }
        })
        .await;
        match outcome {
            Ok(Ok(Raw::Complete(bytes))) => Ok(CallOutcome::Complete(bytes)),
            Ok(Ok(Raw::Stream(reader))) => {
                // A returned store outlives the call: the per-call CPU epoch deadline
                // must not trap later stream consumption (P2/P5 deadlines apply).
                store.set_epoch_deadline(u64::MAX);
                Ok(CallOutcome::Stream(InvokeStream {
                    store,
                    reader,
                    permit,
                }))
            }
            Ok(Ok(Raw::Session(outbound))) => {
                store.set_epoch_deadline(u64::MAX);
                Ok(CallOutcome::Session(InvokeSession {
                    store,
                    outbound,
                    permit,
                }))
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(HostError::Timeout),
        }
    }
}
