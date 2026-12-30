//! describe / install / invoke over the WIT world: type check, store creation, budgets and
//! result mapping (P1; P2 streams and attempt deadlines).

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use atomic_router_shared::price::Price;
use atomic_router_shared::settings::SettingsSnapshot;
use atomic_router_shared::surface::{AttemptKind, AttemptStatus, EntryKind, PluginStatus, Surface};
use tokio::sync::OwnedSemaphorePermit;
use wasmtime::component::{Source, StreamConsumer, StreamReader, StreamResult};
use wasmtime::{Store, StoreContextMut, StoreLimitsBuilder, UpdateDeadline};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder};

use crate::bindings::atomic_router::provider::host_api::PluginCall;
use crate::bindings::atomic_router::provider::types as wit;
use crate::bindings::{CONTRACT, ProviderWorldPre, descriptor_to_json};
use crate::engine::cpu_ticks;
use crate::host_api::HostState;
use crate::pool::Compiled;
use crate::{DescribeResult, HostError, ProviderHost};

/// One nested `call-plugin` attempt as the host reports it to the telemetry sink (D148).
#[derive(Debug, Clone)]
pub struct NestedAttempt {
    pub attempt_index: i64,
    pub kind: AttemptKind,
    pub plugin_id: String,
    pub provider_model: Option<String>,
    pub entry: Option<String>,
    pub status: AttemptStatus,
    pub http_status: Option<i64>,
    pub latency_ms: i64,
    /// Normalized usage object (`{"input_tokens",...,"measures":{...}}`) when present.
    pub usage: Option<serde_json::Value>,
    pub price: Option<Price>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub started_at: i64,
}

/// Sink for nested attempts emitted while the outer request is still running (D148).
pub trait AttemptSink: Send + Sync {
    fn record(&self, attempt: NestedAttempt);
}

/// Per-request call context threaded through `HostInvocation` into every nested call
/// (D148): shared request id, one per-request attempt counter, recursion depth, the
/// remaining outer deadline and the telemetry sink.
#[derive(Clone)]
pub struct CallContext {
    pub request_id: String,
    pub attempt_counter: Arc<AtomicU64>,
    pub depth: u32,
    pub outer_deadline: Option<tokio::time::Instant>,
    pub telemetry_sink: Option<Arc<dyn AttemptSink>>,
}

impl Default for CallContext {
    fn default() -> Self {
        Self {
            request_id: String::new(),
            attempt_counter: Arc::new(AtomicU64::new(0)),
            depth: 0,
            outer_deadline: None,
            telemetry_sink: None,
        }
    }
}

impl std::fmt::Debug for CallContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallContext")
            .field("request_id", &self.request_id)
            .field("depth", &self.depth)
            .field("outer_deadline", &self.outer_deadline)
            .finish()
    }
}

impl CallContext {
    /// A fresh top-level context: counter at 0, depth 0, optional outer deadline.
    pub fn new(
        request_id: impl Into<String>,
        outer_deadline: Option<tokio::time::Instant>,
    ) -> Self {
        Self {
            request_id: request_id.into(),
            outer_deadline,
            ..Self::default()
        }
    }

    /// Allocates the next `request_attempts.attempt_index` (occurrence order, outer first).
    pub fn next_attempt_index(&self) -> i64 {
        self.attempt_counter.fetch_add(1, Ordering::SeqCst) as i64
    }
}

/// A caller's invocation request in shared vocabulary (D90).
#[derive(Debug, Clone)]
pub struct HostInvocation {
    pub surface: Surface,
    pub model: Option<String>,
    pub entry: Option<String>,
    pub payload: Vec<u8>,
    /// Request attribution and deadline context for nested `call-plugin` calls (D148).
    pub context: CallContext,
}

impl HostInvocation {
    pub fn new(
        surface: Surface,
        model: Option<String>,
        entry: Option<String>,
        payload: Vec<u8>,
    ) -> Self {
        Self {
            surface,
            model,
            entry,
            payload,
            context: CallContext::default(),
        }
    }
}

/// One installed plugin dependency as `call-plugin` sees it (D148).
#[derive(Debug, Clone)]
pub struct InstalledDependency {
    pub id: String,
    pub plugin_key: String,
    pub slug: String,
    pub status: PluginStatus,
    pub hosts: Vec<String>,
}

/// Installed-plugin and catalog lookup used by `call-plugin` (implemented over the store
/// in `control`, and over the dependency map in the conformance kit, D148).
pub trait DependencyProvider: Send + Sync {
    /// Declared dependency ids of the calling plugin, as written in its descriptor.
    fn declared(&self, plugin_key: &str) -> Result<Vec<String>, String>;
    /// The installed plugin row for `id_or_key`, when present.
    fn installed(&self, id_or_key: &str) -> Result<Option<InstalledDependency>, String>;
    /// Looks up a catalog entry of `plugin_key` by `manifest.name` and kind; returns its
    /// effective price when present.
    fn entry(
        &self,
        plugin_key: &str,
        local_name: &str,
        kind: EntryKind,
    ) -> Result<Option<Price>, String>;
    /// Looks up a declared model of `plugin_key` on `surface`.
    fn model(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
    ) -> Result<Option<Price>, String>;
    /// The dependency's wasm module bytes.
    fn wasm(&self, plugin_key: &str) -> Result<Vec<u8>, String>;
    /// The dependency's `/data` directory.
    fn data_dir(&self, plugin_key: &str) -> Result<PathBuf, String>;
}

/// Resolver used when no dependency lookup is wired (top-level calls still work; every
/// `call-plugin` is `dependency_not_declared`).
pub struct NoDependencies;

impl DependencyProvider for NoDependencies {
    fn declared(&self, _plugin_key: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn installed(&self, _id_or_key: &str) -> Result<Option<InstalledDependency>, String> {
        Ok(None)
    }
    fn entry(
        &self,
        _plugin_key: &str,
        _local_name: &str,
        _kind: EntryKind,
    ) -> Result<Option<Price>, String> {
        Ok(None)
    }
    fn model(
        &self,
        _plugin_key: &str,
        _surface: Surface,
        _declared_name: &str,
    ) -> Result<Option<Price>, String> {
        Ok(None)
    }
    fn wasm(&self, _plugin_key: &str) -> Result<Vec<u8>, String> {
        Err("no dependency resolver configured".to_string())
    }
    fn data_dir(&self, _plugin_key: &str) -> Result<PathBuf, String> {
        Err("no dependency resolver configured".to_string())
    }
}

/// Result of one nested `call-plugin` invocation before converting to WIT.
pub(crate) enum NestedResult {
    Complete(Vec<u8>),
    Stream(Vec<Vec<u8>>),
}

/// `provider-error` helper for `call-plugin` failures (D148).
pub(crate) fn call_plugin_error(
    status: u16,
    code: &str,
    message: impl Into<String>,
) -> wit::ProviderError {
    wit::ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn extract_usage(bytes: &[u8]) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    value
        .get("usage")
        .filter(|usage| usage.is_object())
        .cloned()
}

fn extract_stream_usage(items: &[Vec<u8>]) -> Option<serde_json::Value> {
    let mut found = None;
    for item in items {
        let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(item) else {
            continue;
        };
        if value.get("type").and_then(serde_json::Value::as_str) == Some("usage") {
            if let Some(object) = value.as_object_mut() {
                object.remove("schema");
                object.remove("type");
            }
            found = Some(value);
        } else if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
            found = Some(usage.clone());
        }
    }
    found
}

/// True when a wasmtime instantiation error indicates an older provider-contract WIT
/// layout (component-model records are positional, so the old `model`/`manifest` records
/// fail the function type conversion at instantiation).
fn is_old_contract_trap(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("failed to convert function to given type")
        || lower.contains("type mismatch")
        || lower.contains("incompatible import type")
        || lower.contains("missing export")
}

impl ProviderHost {
    /// Executes one `call-plugin` host call (D148): declared-dependency check, installed
    /// and status check, catalog entry/model check, recursion depth and deadline rules,
    /// nested invoke in the dependency's own sandbox, attempt reporting and provider-error
    /// pass-through.
    pub(crate) async fn call_plugin(
        &self,
        caller_key: &str,
        ctx: &CallContext,
        call: &PluginCall,
    ) -> Result<NestedResult, wit::ProviderError> {
        let plugin_name = call.plugin.clone();
        let declared = match self.dependencies.declared(caller_key) {
            Ok(declared) => declared,
            Err(error) => {
                return Err(call_plugin_error(
                    500,
                    "host_error",
                    format!("read declared dependencies: {error}"),
                ));
            }
        };
        let resolved = declared.iter().find_map(|declared_id| {
            let key = atomic_router_shared::validate::dependency_plugin_key(declared_id)?;
            if call.plugin == *declared_id || call.plugin == key {
                Some((declared_id.clone(), key))
            } else {
                None
            }
        });
        let Some((_declared_id, dep_key)) = resolved else {
            return Err(call_plugin_error(
                400,
                "dependency_not_declared",
                format!("plugin {plugin_name:?} is not a declared dependency of {caller_key}"),
            ));
        };
        let surface = match call.surface {
            wit::Surface::Tool => Surface::Tool,
            wit::Surface::Media => Surface::Media,
            wit::Surface::Decision => Surface::Decision,
            wit::Surface::Chat => Surface::Chat,
            wit::Surface::Embedding => Surface::Embedding,
            wit::Surface::AudioTts => Surface::AudioTts,
            wit::Surface::AudioStt => Surface::AudioStt,
            wit::Surface::Realtime => {
                return Err(call_plugin_error(
                    400,
                    "unsupported_surface",
                    "call-plugin does not support the realtime surface",
                ));
            }
        };
        let nested_depth = ctx.depth + 1;
        if nested_depth > 8 {
            return Err(call_plugin_error(
                502,
                "dependency_depth",
                "dependency recursion depth exceeds 8",
            ));
        }
        let dep = match self.dependencies.installed(&dep_key) {
            Ok(Some(dep)) if dep.status != PluginStatus::Incompatible => dep,
            Ok(Some(dep)) => {
                return Err(call_plugin_error(
                    502,
                    "dependency_unavailable",
                    format!("dependency {dep_key} is {}", dep.status.as_str()),
                ));
            }
            Ok(None) => {
                return Err(call_plugin_error(
                    502,
                    "dependency_unavailable",
                    format!("dependency {dep_key} is not installed"),
                ));
            }
            Err(error) => {
                return Err(call_plugin_error(
                    502,
                    "dependency_unavailable",
                    format!("dependency {dep_key} lookup failed: {error}"),
                ));
            }
        };
        let surface_budget = self
            .attempt_deadline_ms(surface, None)
            .map(Duration::from_millis);
        let started = tokio::time::Instant::now();
        let started_at = now_ms();
        // D248: no surface deadline and no outer deadline = no inner deadline; the outer
        // invocation deadline always caps a nested call.
        let deadline = match (
            surface_budget.map(|budget| started + budget),
            ctx.outer_deadline,
        ) {
            (Some(inner), Some(outer)) => Some(inner.min(outer)),
            (Some(inner), None) => Some(inner),
            (None, outer) => outer,
        };
        let attempt_kind = match surface {
            Surface::Tool => AttemptKind::Tool,
            Surface::Media => AttemptKind::Media,
            _ => AttemptKind::Model,
        };
        let record = |status: AttemptStatus,
                      http_status: Option<i64>,
                      usage: Option<serde_json::Value>,
                      price: Option<Price>,
                      provider_model: Option<String>,
                      entry: Option<String>,
                      error_code: Option<String>,
                      error_message: Option<String>| {
            if let Some(sink) = &ctx.telemetry_sink {
                sink.record(NestedAttempt {
                    attempt_index: ctx.next_attempt_index(),
                    kind: attempt_kind,
                    plugin_id: dep.id.clone(),
                    provider_model,
                    entry,
                    status,
                    http_status,
                    latency_ms: started.elapsed().as_millis() as i64,
                    usage,
                    price,
                    error_code,
                    error_message,
                    started_at,
                });
            }
        };
        let (entry_name, model_name, price) = match surface {
            Surface::Tool | Surface::Media => {
                let kind = if surface == Surface::Tool {
                    EntryKind::Tool
                } else {
                    EntryKind::Media
                };
                let Some(entry) = call.entry.clone() else {
                    record(
                        AttemptStatus::Error,
                        Some(404),
                        None,
                        None,
                        None,
                        None,
                        Some("unknown_entry".to_string()),
                        Some("call-plugin tool/media call requires `entry`".to_string()),
                    );
                    return Err(call_plugin_error(
                        404,
                        "unknown_entry",
                        "call-plugin tool/media call requires `entry`",
                    ));
                };
                match self.dependencies.entry(&dep.plugin_key, &entry, kind) {
                    Ok(Some(price)) => (Some(entry), None, Some(price)),
                    Ok(None) => {
                        let message = format!("unknown entry {entry:?} for {}", dep.plugin_key);
                        record(
                            AttemptStatus::Error,
                            Some(404),
                            None,
                            None,
                            None,
                            Some(entry.clone()),
                            Some("unknown_entry".to_string()),
                            Some(message.clone()),
                        );
                        return Err(call_plugin_error(404, "unknown_entry", message));
                    }
                    Err(error) => {
                        let message = format!("catalog lookup failed: {error}");
                        record(
                            AttemptStatus::Error,
                            Some(502),
                            None,
                            None,
                            None,
                            Some(entry),
                            Some("dependency_unavailable".to_string()),
                            Some(message.clone()),
                        );
                        return Err(call_plugin_error(502, "dependency_unavailable", message));
                    }
                }
            }
            _ => {
                let Some(model) = call.model.clone() else {
                    record(
                        AttemptStatus::Error,
                        Some(404),
                        None,
                        None,
                        None,
                        None,
                        Some("unknown_model".to_string()),
                        Some("call-plugin model call requires `model`".to_string()),
                    );
                    return Err(call_plugin_error(
                        404,
                        "unknown_model",
                        "call-plugin model call requires `model`",
                    ));
                };
                match self.dependencies.model(&dep.plugin_key, surface, &model) {
                    Ok(Some(price)) => (None, Some(model), Some(price)),
                    Ok(None) => {
                        let message =
                            format!("unknown {surface} model {model:?} for {}", dep.plugin_key);
                        record(
                            AttemptStatus::Error,
                            Some(404),
                            None,
                            None,
                            Some(model),
                            None,
                            Some("unknown_model".to_string()),
                            Some(message.clone()),
                        );
                        return Err(call_plugin_error(404, "unknown_model", message));
                    }
                    Err(error) => {
                        let message = format!("catalog lookup failed: {error}");
                        record(
                            AttemptStatus::Error,
                            Some(502),
                            None,
                            None,
                            Some(model),
                            None,
                            Some("dependency_unavailable".to_string()),
                            Some(message.clone()),
                        );
                        return Err(call_plugin_error(502, "dependency_unavailable", message));
                    }
                }
            }
        };
        let wasm = match self.dependencies.wasm(&dep.plugin_key) {
            Ok(wasm) => wasm,
            Err(error) => {
                let message = format!("read dependency module: {error}");
                record(
                    AttemptStatus::Error,
                    Some(502),
                    None,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    Some("dependency_unavailable".to_string()),
                    Some(message.clone()),
                );
                return Err(call_plugin_error(502, "dependency_unavailable", message));
            }
        };
        let data_dir = match self.dependencies.data_dir(&dep.plugin_key) {
            Ok(dir) => dir,
            Err(error) => {
                let message = format!("dependency data dir: {error}");
                record(
                    AttemptStatus::Error,
                    Some(502),
                    None,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    Some("dependency_unavailable".to_string()),
                    Some(message.clone()),
                );
                return Err(call_plugin_error(502, "dependency_unavailable", message));
            }
        };
        let nested_context = CallContext {
            request_id: ctx.request_id.clone(),
            attempt_counter: ctx.attempt_counter.clone(),
            depth: nested_depth,
            outer_deadline: deadline,
            telemetry_sink: ctx.telemetry_sink.clone(),
        };
        let invocation = HostInvocation {
            surface,
            model: model_name.clone(),
            entry: entry_name.clone(),
            payload: call.payload.clone(),
            context: nested_context,
        };
        let remaining = match deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    record(
                        AttemptStatus::Timeout,
                        None,
                        None,
                        price.clone(),
                        model_name.clone(),
                        entry_name.clone(),
                        Some("timeout".to_string()),
                        Some("timed out (deadline: outer)".to_string()),
                    );
                    return Err(call_plugin_error(504, "timeout", "dependency timed out"));
                }
                Some(remaining)
            }
            None => None,
        };
        let outcome = self
            .invoke_with_deadline(
                &dep.plugin_key,
                &wasm,
                &data_dir,
                &dep.hosts,
                &invocation,
                remaining,
            )
            .await;
        match outcome {
            Ok(CallOutcome::Complete(bytes)) => {
                let usage = extract_usage(&bytes);
                record(
                    AttemptStatus::Ok,
                    None,
                    usage,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    None,
                    None,
                );
                Ok(NestedResult::Complete(bytes))
            }
            Ok(CallOutcome::Stream(mut stream)) => {
                // S-04/M-6: a nested dependency stream is collected in host memory only up
                // to `MAX_NESTED_STREAM_BYTES` (64 MiB) and then fails with a typed error.
                let mut items: Vec<Vec<u8>> = Vec::new();
                let mut total_bytes = 0usize;
                if let Some(first) = stream.first.take() {
                    total_bytes = total_bytes.saturating_add(first.len());
                    items.push(first);
                }
                let mut stream_error: Option<HostError> = None;
                loop {
                    if total_bytes > MAX_NESTED_STREAM_BYTES {
                        stream_error = Some(HostError::Provider {
                            status: 502,
                            code: "stream_overflow".to_string(),
                            message: format!(
                                "nested stream exceeded {MAX_NESTED_STREAM_BYTES} bytes"
                            ),
                        });
                        break;
                    }
                    let next = match deadline {
                        Some(deadline) => {
                            match tokio::time::timeout_at(deadline, stream.next_item()).await {
                                Ok(result) => result,
                                Err(_) => Err(HostError::Timeout),
                            }
                        }
                        None => stream.next_item().await,
                    };
                    match next {
                        Ok(Some(item)) => {
                            total_bytes = total_bytes.saturating_add(item.len());
                            if total_bytes > MAX_NESTED_STREAM_BYTES {
                                stream_error = Some(HostError::Provider {
                                    status: 502,
                                    code: "stream_overflow".to_string(),
                                    message: format!(
                                        "nested stream exceeded {MAX_NESTED_STREAM_BYTES} bytes"
                                    ),
                                });
                                break;
                            }
                            items.push(item)
                        }
                        Ok(None) => break,
                        Err(error) => {
                            stream_error = Some(error);
                            break;
                        }
                    }
                }
                match stream_error {
                    None => {
                        let usage = extract_stream_usage(&items);
                        record(
                            AttemptStatus::Ok,
                            None,
                            usage,
                            price.clone(),
                            model_name.clone(),
                            entry_name.clone(),
                            None,
                            None,
                        );
                        Ok(NestedResult::Stream(items))
                    }
                    Some(error) => {
                        let (provider_error, status, code, message) =
                            map_nested_error(error, &dep.plugin_key);
                        record(
                            status,
                            provider_error_status(&provider_error),
                            None,
                            price.clone(),
                            model_name.clone(),
                            entry_name.clone(),
                            Some(code),
                            Some(message),
                        );
                        Err(provider_error)
                    }
                }
            }
            Ok(CallOutcome::Session(_)) => {
                let message = "nested invoke returned a realtime session".to_string();
                record(
                    AttemptStatus::Error,
                    Some(502),
                    None,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    Some("dependency_error".to_string()),
                    Some(message.clone()),
                );
                Err(call_plugin_error(502, "dependency_error", message))
            }
            Err(HostError::Timeout) => {
                record(
                    AttemptStatus::Timeout,
                    None,
                    None,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    Some("timeout".to_string()),
                    Some("timed out (dependency deadline)".to_string()),
                );
                Err(call_plugin_error(504, "timeout", "dependency timed out"))
            }
            Err(error) => {
                let (provider_error, status, code, message) =
                    map_nested_error(error, &dep.plugin_key);
                record(
                    status,
                    provider_error_status(&provider_error),
                    None,
                    price.clone(),
                    model_name.clone(),
                    entry_name.clone(),
                    Some(code),
                    Some(message),
                );
                Err(provider_error)
            }
        }
    }
}

/// Maps a nested host error to the `provider-error` returned to the caller (D148): the
/// dependency's own `provider-error` verbatim, host timeouts `{504, timeout}`. A
/// `missing_setting` from a dependency names the dependency's plugin key in its message
/// (D347): the router's configuration_error message blames the called plugin otherwise.
fn map_nested_error(
    error: HostError,
    dependency: &str,
) -> (wit::ProviderError, AttemptStatus, String, String) {
    match error {
        HostError::Provider {
            status,
            code,
            message,
        } => {
            let message = if status == 400 && code == "missing_setting" {
                format!("{message} (dependency {dependency})")
            } else {
                message
            };
            (
                wit::ProviderError {
                    status,
                    code: code.clone(),
                    message: message.clone(),
                },
                AttemptStatus::Error,
                code,
                message,
            )
        }
        HostError::Timeout => (
            call_plugin_error(504, "timeout", "dependency timed out"),
            AttemptStatus::Timeout,
            "timeout".to_string(),
            "dependency timed out".to_string(),
        ),
        HostError::Trap(message) => (
            call_plugin_error(502, "wasm_trap", message.clone()),
            AttemptStatus::Error,
            "wasm_trap".to_string(),
            message,
        ),
        HostError::Protocol(message) | HostError::NotComponent(message) => (
            call_plugin_error(502, "dependency_error", message.clone()),
            AttemptStatus::Error,
            "dependency_error".to_string(),
            message,
        ),
    }
}

/// Attempt `http_status` for a dependency provider error: a 504 timeout is classified as
/// `AttemptStatus::Timeout` (no http status, error code `timeout`); the canonical D295
/// code is `upstream_timeout`, `timeout` stays accepted for legacy plugins (D336).
fn provider_error_status(error: &wit::ProviderError) -> Option<i64> {
    if error.status == 504 && matches!(error.code.as_str(), "timeout" | "upstream_timeout") {
        None
    } else {
        Some(error.status as i64)
    }
}

/// A stream result kept alive by its store (P2 consumes it).
pub struct InvokeStream {
    pub(crate) store: Store<HostState>,
    pub(crate) rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    pub(crate) waker: StreamWaker,
    pub(crate) first: Option<Vec<u8>>,
    pub(crate) eof: bool,
    pub(crate) _permit: Option<OwnedSemaphorePermit>,
}

impl InvokeStream {
    /// Reads the next stream item. The first item peeked inside the attempt deadline is
    /// returned first; `Ok(None)` is end of stream. The CPU budget (`cpu_budget_ms`) is
    /// cumulative across the whole invocation: the epoch deadline is re-based per drive
    /// but the remaining tick count is never refilled (M-7).
    pub async fn next_item(&mut self) -> Result<Option<Vec<u8>>, HostError> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first));
        }
        if self.eof {
            return Ok(None);
        }
        match self.rx.try_recv() {
            Ok(item) => {
                wake_consumer(&self.waker);
                return Ok(Some(item));
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                self.eof = true;
                return Ok(None);
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {}
        }
        // Re-base the epoch deadline on the current epoch (idle wall time does not eat CPU
        // budget); the callback's shared remaining count persists across items.
        self.store.set_epoch_deadline(1);
        let rx = &mut self.rx;
        let outcome = self
            .store
            .run_concurrent(async |_accessor| rx.recv().await)
            .await;
        match outcome {
            Ok(Some(item)) => {
                wake_consumer(&self.waker);
                Ok(Some(item))
            }
            Ok(None) => {
                self.eof = true;
                Ok(None)
            }
            Err(error) => {
                self.eof = true;
                Err(HostError::Trap(error.to_string()))
            }
        }
    }
}

/// Shared slot holding the stream consumer's waker so the host reader can wake a
/// backpressured pipe after draining an item.
pub(crate) type StreamWaker = Arc<Mutex<Option<Waker>>>;

fn wake_consumer(waker: &StreamWaker) {
    if let Ok(mut slot) = waker.lock()
        && let Some(waker) = slot.take()
    {
        waker.wake();
    }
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

/// Maximum stream chunks buffered between the guest/host pipe and the consumer (backpressure,
/// S-04/M-6).
pub(crate) const STREAM_CHANNEL_CHUNKS: usize = 64;

/// Maximum total bytes a nested `call-plugin` stream may collect in host memory before
/// failing with `provider_error {502, stream_overflow}` (S-04/M-6).
pub const MAX_NESTED_STREAM_BYTES: usize = 64 * 1024 * 1024;

/// CPU tick budget for an operation (D297): `max(cpu_budget_ms, op_wall_ms)` for
/// `describe`/`sync` (whose wall deadline is `describe_ms`/`sync_ms`); `cpu_budget_ms`
/// is passed directly for `install`/`invoke`.
pub(crate) fn op_cpu_budget_ms(cpu_budget_ms: u64, op_wall_ms: u64) -> u64 {
    cpu_budget_ms.max(op_wall_ms)
}

/// Arms the cumulative CPU budget on `store` (D59, D82, M-7): each epoch tick yields to
/// the async executor (so deadlines can fire on a spinning guest) and decrements the
/// invocation's shared remaining ticks; the last one traps. The counter is never refilled
/// for streamed items or realtime events.
pub(crate) fn arm_cpu_budget(store: &mut Store<HostState>, cpu_budget_ms: u64) {
    store.data_mut().cpu_remaining = Arc::new(AtomicU64::new(cpu_ticks(cpu_budget_ms)));
    store.epoch_deadline_callback(|ctx| {
        let shared = Arc::clone(&ctx.data().cpu_remaining);
        let left = shared.load(Ordering::Relaxed);
        if left <= 1 {
            Ok(UpdateDeadline::Interrupt)
        } else {
            shared.store(left - 1, Ordering::Relaxed);
            Ok(UpdateDeadline::Yield(1))
        }
    });
    store.set_epoch_deadline(1);
}

/// Host-side stream consumer: forwards items the guest writes into a bounded channel
/// (`STREAM_CHANNEL_CHUNKS`); when the channel is full it stashes the item and returns
/// `Pending` (backpressure) until the host consumer drains one and wakes it.
pub(crate) struct ChannelConsumer {
    pub(crate) tx: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    pub(crate) pending: Option<Vec<u8>>,
    pub(crate) waker: StreamWaker,
}

impl ChannelConsumer {
    pub(crate) fn channel() -> (Self, tokio::sync::mpsc::Receiver<Vec<u8>>, StreamWaker) {
        let (tx, rx) = tokio::sync::mpsc::channel(STREAM_CHANNEL_CHUNKS);
        let waker = Arc::new(Mutex::new(None));
        (
            Self {
                tx: Some(tx),
                pending: None,
                waker: waker.clone(),
            },
            rx,
            waker,
        )
    }
}

impl<D: 'static> StreamConsumer<D> for ChannelConsumer {
    type Item = Vec<u8>;

    fn poll_consume(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut store: StoreContextMut<D>,
        mut source: Source<'_, Vec<u8>>,
        finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let this = self.get_mut();
        let Some(tx) = this.tx.as_ref() else {
            return Poll::Ready(Ok(StreamResult::Dropped));
        };
        if let Some(pending) = this.pending.take() {
            match tx.try_send(pending) {
                Ok(()) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Full(item)) => {
                    this.pending = Some(item);
                    if let Ok(mut slot) = this.waker.lock() {
                        *slot = Some(cx.waker().clone());
                    }
                    return Poll::Pending;
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                    this.tx = None;
                    return Poll::Ready(Ok(StreamResult::Dropped));
                }
            }
        }
        loop {
            let mut one: Option<Vec<u8>> = None;
            source.read(&mut store, &mut one)?;
            match one {
                Some(item) => match tx.try_send(item) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(item)) => {
                        this.pending = Some(item);
                        if let Ok(mut slot) = this.waker.lock() {
                            *slot = Some(cx.waker().clone());
                        }
                        return Poll::Pending;
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                        this.tx = None;
                        return Poll::Ready(Ok(StreamResult::Dropped));
                    }
                },
                None => break,
            }
        }
        if finish {
            // Dropping the sender marks EOF for the receiver after queued items drain.
            this.tx = None;
            if let Ok(mut slot) = this.waker.lock()
                && let Some(waker) = slot.take()
            {
                waker.wake();
            }
        }
        Poll::Ready(Ok(StreamResult::Completed))
    }
}

impl Drop for ChannelConsumer {
    fn drop(&mut self) {
        self.tx = None;
    }
}

pub(crate) fn surface_to_wit(surface: Surface) -> wit::Surface {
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

pub(crate) fn provider_error(error: wit::ProviderError) -> HostError {
    HostError::Provider {
        status: error.status,
        code: error.code,
        message: error.message,
    }
}

fn build_linker(
    engine: &wasmtime::Engine,
) -> Result<wasmtime::component::Linker<HostState>, String> {
    let mut linker = wasmtime::component::Linker::new(engine);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|error| error.to_string())?;
    wasmtime_wasi::p3::add_to_linker(&mut linker).map_err(|error| error.to_string())?;
    crate::bindings::atomic_router::provider::host_api::add_to_linker::<
        _,
        wasmtime::component::HasSelf<_>,
    >(&mut linker, |state| state)
    .map_err(|error| error.to_string())?;
    crate::bindings::atomic_router::provider::http_stream::add_to_linker::<
        _,
        wasmtime::component::HasSelf<_>,
    >(&mut linker, |state| state)
    .map_err(|error| error.to_string())?;
    Ok(linker)
}

impl ProviderHost {
    /// Actionable `status_error` for a module built against a pre-0.4.0 provider contract
    /// (the D248 record-shape change): the type check or instantiation fails before
    /// `describe()` can run.
    pub const fn old_contract_message() -> &'static str {
        "built for an older provider contract (expected atomic-router:provider@0.4.0); reinstall the plugin from a v0.5.0 release asset"
    }

    /// Compiles the component (or reuses the cached one for the same sha256) and performs
    /// the authoritative component-type check against `atomic-router:provider@0.4.0`.
    /// Synchronous helper for constructors/tests; the async paths use [`Self::compile_async`].
    #[allow(dead_code)]
    pub(crate) fn compile(
        &self,
        plugin_key: &str,
        wasm: &[u8],
    ) -> Result<std::sync::Arc<Compiled>, HostError> {
        let sha256 = match self.wasm.sha_for(plugin_key, wasm) {
            Some(sha256) => sha256,
            None => atomic_router_shared::naming::sha256_hex(wasm),
        };
        if let Some(compiled) = self.components.get(plugin_key, &sha256) {
            return Ok(compiled);
        }
        self.components.record_request();
        self.components.record_miss();
        let precompiled = crate::engine::precompiled_cache().is_some();
        match self.compile_blocking(plugin_key, sha256, wasm, precompiled) {
            Ok(compiled) => {
                self.components
                    .insert(plugin_key.to_string(), compiled.clone());
                Ok(compiled)
            }
            Err(error) => {
                self.components.record_error();
                Err(error)
            }
        }
    }

    /// Async compile path (D267): cache check → per-`(plugin_key, sha256)` single-flight
    /// gate → `spawn_blocking` compile (consults the Wasmtime on-disk cache) → bounded
    /// LRU insert. Returns the cached compiled component when present.
    pub async fn compile_async(
        &self,
        plugin_key: &str,
        sha256: Option<&str>,
        wasm: Arc<[u8]>,
    ) -> Result<std::sync::Arc<Compiled>, HostError> {
        let sha256 = match sha256.filter(|value| !value.is_empty()) {
            Some(sha256) => sha256.to_string(),
            None => self
                .wasm
                .sha_for(plugin_key, &wasm)
                .unwrap_or_else(|| atomic_router_shared::naming::sha256_hex(&wasm)),
        };
        self.components.record_request();
        if let Some(compiled) = self.components.get(plugin_key, &sha256) {
            return Ok(compiled);
        }
        let gate = self.components.inflight(plugin_key, &sha256);
        let guard = gate.lock().await;
        if let Some(compiled) = self.components.get(plugin_key, &sha256) {
            drop(guard);
            self.components.release_inflight(plugin_key, &sha256);
            return Ok(compiled);
        }
        self.components.record_miss();
        let host = self.clone();
        let key = plugin_key.to_string();
        let sha = sha256.clone();
        let precompiled = crate::engine::precompiled_cache().is_some();
        let result = tokio::task::spawn_blocking(move || {
            host.compile_blocking(&key, sha, &wasm, precompiled)
        })
        .await;
        drop(guard);
        self.components.release_inflight(plugin_key, &sha256);
        let compiled = match result {
            Ok(Ok(compiled)) => compiled,
            Ok(Err(error)) => {
                self.components.record_error();
                return Err(error);
            }
            Err(error) => {
                self.components.record_error();
                return Err(HostError::Protocol(format!("compile task: {error}")));
            }
        };
        self.components
            .insert(plugin_key.to_string(), compiled.clone());
        Ok(compiled)
    }

    /// Compiles `wasm` (or returns the cached entry) before acquiring an instance permit;
    /// the `&[u8]` entry point used by `describe`, `install`, `sync` and `invoke`.
    pub(crate) async fn compile_bytes(
        &self,
        plugin_key: &str,
        wasm: &[u8],
    ) -> Result<std::sync::Arc<Compiled>, HostError> {
        let sha256 = self
            .wasm
            .sha_for(plugin_key, wasm)
            .unwrap_or_else(|| atomic_router_shared::naming::sha256_hex(wasm));
        if let Some(compiled) = self.components.get(plugin_key, &sha256) {
            return Ok(compiled);
        }
        let bytes: Arc<[u8]> = Arc::from(wasm);
        self.compile_async(plugin_key, Some(&sha256), bytes).await
    }

    fn compile_blocking(
        &self,
        plugin_key: &str,
        sha256: String,
        wasm: &[u8],
        precompiled: bool,
    ) -> Result<std::sync::Arc<Compiled>, HostError> {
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
        // D267: serialize once after compile when the precompiled cache is enabled and use
        // the artifact length; otherwise the documented `wasm.len() * 4` estimate.
        let size_bytes = if precompiled {
            component
                .serialize()
                .map(|bytes| bytes.len())
                .unwrap_or_else(|_| wasm.len().saturating_mul(4))
        } else {
            wasm.len().saturating_mul(4)
        };
        let compiled_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let _ = plugin_key;
        Ok(std::sync::Arc::new(Compiled {
            sha256,
            component,
            pre,
            type_error,
            size_bytes,
            compiled_at_ms,
        }))
    }

    /// Creates a fresh store for one call: settings snapshot, `/data` preopen, memory limit
    /// and the cooperative CPU-budget epoch deadline.
    pub(crate) fn make_store(
        &self,
        plugin_key: &str,
        hosts: &[String],
        data_dir: &Path,
        snapshot: SettingsSnapshot,
        call: CallContext,
        cpu_budget_ms: u64,
    ) -> Result<Store<HostState>, HostError> {
        let mut builder = WasiCtxBuilder::new();
        builder
            .preopened_dir(data_dir, "/data", FsPerms::ReadWrite)
            .map_err(|error| {
                HostError::Protocol(format!("preopen {} failed: {error}", data_dir.display()))
            })?;
        let memory_bytes = (self.config.memory_mib as usize).saturating_mul(1024 * 1024);
        // S-04: the guest linear-memory cap is paired with explicit table/instance limits
        // so table growth cannot allocate unbounded host memory outside `memory_mib`.
        let limits = StoreLimitsBuilder::new()
            .memory_size(memory_bytes)
            .table_elements(
                (self.config.memory_mib as usize)
                    .saturating_mul(1024)
                    .max(1024),
            )
            .instances(16)
            .tables(16)
            .memories(8)
            .trap_on_grow_failure(true)
            .build();
        let state = HostState {
            ctx: builder.build(),
            table: wasmtime::component::ResourceTable::new(),
            settings: snapshot,
            plugin_key: plugin_key.to_string(),
            hosts: hosts.to_vec(),
            limits,
            host: self.clone(),
            call,
            cpu_remaining: Arc::new(AtomicU64::new(cpu_ticks(cpu_budget_ms))),
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|state| &mut state.limits);
        arm_cpu_budget(&mut store, cpu_budget_ms);
        Ok(store)
    }

    /// CPU tick budget for `describe()` (D297): `max(cpu_budget_ms, describe_ms)` so a
    /// large snapshot parse is not trapped by the shorter CPU budget; the wall deadline
    /// (`describe_ms`) still bounds the call.
    pub(crate) fn describe_cpu_budget_ms(&self) -> u64 {
        op_cpu_budget_ms(self.config.cpu_budget_ms, self.config.describe_ms)
    }

    /// CPU tick budget for `sync()` (D297): `max(cpu_budget_ms, sync_ms)`.
    pub(crate) fn sync_cpu_budget_ms(&self) -> u64 {
        op_cpu_budget_ms(self.config.cpu_budget_ms, self.config.sync_ms)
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
        let compiled = self.compile_bytes(plugin_key, wasm).await?;
        let Some(pre) = compiled.pre.clone() else {
            let detail = compiled
                .type_error
                .clone()
                .unwrap_or_else(|| "component type check failed".to_string());
            return Ok(DescribeResult::Incompatible {
                contract: String::new(),
                message: format!("{} ({detail})", Self::old_contract_message()),
            });
        };
        // D102: one settings snapshot per call, taken before queueing.
        let snapshot = self.snapshot_with_oauth(plugin_key).await;
        let _permit = self.pool.acquire().await;
        let mut store = self.make_store(
            plugin_key,
            hosts,
            data_dir,
            snapshot,
            CallContext::default(),
            self.describe_cpu_budget_ms(),
        )?;
        let deadline = self.config.describe_budget();
        let outcome = tokio::time::timeout(deadline, async {
            let bindings = match pre.instantiate_async(&mut store).await {
                Ok(bindings) => bindings,
                Err(error) => {
                    let text = error.to_string();
                    // D248 record-shape change: a module built against the old WIT traps
                    // at instantiation ("failed to convert function to given type"). Treat
                    // a type/instantiation mismatch as the incompatible outcome with an
                    // actionable message instead of a generic install failure/502.
                    if is_old_contract_trap(&text) {
                        return Ok(DescribeResult::Incompatible {
                            contract: String::new(),
                            message: format!("{} ({text})", Self::old_contract_message()),
                        });
                    }
                    return Err(HostError::Trap(text));
                }
            };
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
                                "contract mismatch: expected {CONTRACT}, got {}; built for an older provider contract (expected {CONTRACT}); reinstall the plugin from a v0.5.0 release asset",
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
        let compiled = self.compile_bytes(plugin_key, wasm).await?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        let snapshot = self.snapshot_with_oauth(plugin_key).await;
        let _permit = self.pool.acquire().await;
        let mut store = self.make_store(
            plugin_key,
            hosts,
            data_dir,
            snapshot,
            CallContext::default(),
            self.config.cpu_budget_ms,
        )?;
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

    /// Runs `sync()` within `sync_ms` (one dynamic-catalog refresh call, D147).
    pub async fn sync(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
    ) -> Result<(), HostError> {
        let compiled = self.compile_bytes(plugin_key, wasm).await?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        let snapshot = self.snapshot_with_oauth(plugin_key).await;
        let _permit = self.pool.acquire().await;
        let mut store = self.make_store(
            plugin_key,
            hosts,
            data_dir,
            snapshot,
            CallContext::default(),
            self.sync_cpu_budget_ms(),
        )?;
        let deadline = self.config.sync_budget();
        let outcome = tokio::time::timeout(deadline, async {
            let bindings = pre
                .instantiate_async(&mut store)
                .await
                .map_err(|error| HostError::Trap(error.to_string()))?;
            let guest = bindings.atomic_router_provider_provider();
            let (result,) = guest
                .func_sync()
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

    /// Generic invoke: one call bounded by `deadline` (the attempt deadline, starting when
    /// the invocation acquires an instance — D82) and the standard CPU/memory budget,
    /// returning the module's `complete`, `stream` or `session` result. For a stream the
    /// attempt deadline also covers the first stream item (the first response event,
    /// D59/D82); that item is returned first by [`InvokeStream::next_item`].
    pub async fn invoke(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
        invocation: &HostInvocation,
        deadline: Duration,
    ) -> Result<CallOutcome, HostError> {
        self.invoke_with_deadline(
            plugin_key,
            wasm,
            data_dir,
            hosts,
            invocation,
            Some(deadline),
        )
        .await
    }

    /// [`Self::invoke`] with an optional attempt deadline (`None` = no attempt deadline,
    /// D248: the config key is `0`/disabled).
    pub async fn invoke_with_deadline(
        &self,
        plugin_key: &str,
        wasm: &[u8],
        data_dir: &Path,
        hosts: &[String],
        invocation: &HostInvocation,
        deadline: Option<Duration>,
    ) -> Result<CallOutcome, HostError> {
        let compiled = self.compile_bytes(plugin_key, wasm).await?;
        let pre = compiled.pre.clone().ok_or_else(|| {
            HostError::Protocol("component is not typed by the provider contract".to_string())
        })?;
        // D102: the settings snapshot is taken when the invocation starts, before queueing.
        let snapshot = self.snapshot_with_oauth(plugin_key).await;
        // H-1: a nested `call-plugin` invocation (depth > 0) runs under the outer
        // invocation's pool permit instead of acquiring a second one, so a nested call
        // can never double-hold the pool or starve it by queueing behind callers that
        // themselves hold a permit. Top-level calls acquire one global FIFO permit.
        let permit = if invocation.context.depth == 0 {
            match invocation.context.outer_deadline {
                Some(outer) => match tokio::time::timeout_at(outer, self.pool.acquire()).await {
                    Ok(permit) => Some(permit),
                    Err(_) => return Err(HostError::Timeout),
                },
                None => Some(self.pool.acquire().await),
            }
        } else {
            None
        };
        let attempt_deadline = deadline.map(|deadline| tokio::time::Instant::now() + deadline);
        let mut context = invocation.context.clone();
        context.outer_deadline = match (context.outer_deadline, attempt_deadline) {
            (Some(outer), Some(attempt)) => Some(outer.min(attempt)),
            (Some(outer), None) => Some(outer),
            (None, Some(attempt)) => Some(attempt),
            (None, None) => None,
        };
        let mut store = self.make_store(
            plugin_key,
            hosts,
            data_dir,
            snapshot,
            context,
            self.config.cpu_budget_ms,
        )?;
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
        let call_future = async {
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
        };
        let outcome = match attempt_deadline {
            Some(attempt_deadline) => {
                match tokio::time::timeout_at(attempt_deadline, call_future).await {
                    Ok(result) => result,
                    Err(_) => return Err(HostError::Timeout),
                }
            }
            None => call_future.await,
        };
        let raw = match outcome {
            Ok(raw) => raw,
            Err(error) => return Err(error),
        };
        match raw {
            Raw::Complete(bytes) => Ok(CallOutcome::Complete(bytes)),
            Raw::Stream(reader) => {
                // Pipe the guest's returned stream into a bounded host channel and peek the
                // first item within the same attempt deadline (D59/D82, S-04/M-6).
                let (consumer, rx, waker) = ChannelConsumer::channel();
                reader
                    .pipe(&mut store, consumer)
                    .map_err(|error| HostError::Protocol(error.to_string()))?;
                let mut stream = InvokeStream {
                    store,
                    rx,
                    waker,
                    first: None,
                    eof: false,
                    _permit: permit,
                };
                let first = match attempt_deadline {
                    Some(attempt_deadline) => {
                        match tokio::time::timeout_at(attempt_deadline, stream.next_item()).await {
                            Ok(result) => result,
                            Err(_) => Err(HostError::Timeout),
                        }
                    }
                    None => stream.next_item().await,
                };
                match first {
                    Ok(Some(item)) => {
                        stream.first = Some(item);
                        Ok(CallOutcome::Stream(stream))
                    }
                    Ok(None) => Ok(CallOutcome::Stream(stream)),
                    Err(error) => Err(error),
                }
            }
            Raw::Session(outbound) => {
                // P5 re-arms a fresh CPU budget per event dispatch; the returned store
                // must not trap on the invoke's leftover epoch budget (P1 behavior).
                store.set_epoch_deadline(u64::MAX);
                Ok(CallOutcome::Session(InvokeSession {
                    store,
                    outbound,
                    permit: permit.expect("a session invoke is top-level"),
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostConfig;
    use std::sync::Arc;

    struct NoSettings;
    impl atomic_router_shared::settings::SettingsSource for NoSettings {
        fn snapshot(&self, _plugin_key: &str) -> atomic_router_shared::settings::SettingsSnapshot {
            atomic_router_shared::settings::SettingsSnapshot::default()
        }
    }

    fn host(cpu_budget_ms: u64, describe_ms: u64, sync_ms: u64) -> ProviderHost {
        ProviderHost::new(
            HostConfig {
                cpu_budget_ms,
                memory_mib: 512,
                max_instances: 4,
                describe_ms,
                install_ms: 30_000,
                sync_ms,
                tool_run_ms: 60_000,
                media_ms: 300_000,
                decision_ms: 30_000,
                audio_ms: 300_000,
                embedding_ms: 30_000,
                total_ms: 0,
            },
            Arc::new(NoSettings),
        )
        .expect("host")
    }

    #[test]
    fn describe_and_sync_arm_the_op_deadline_cpu_budget() {
        // D297 defaults: CPU budget 120 s covers 30 s describe; a shorter CPU budget
        // must still be raised to the 45 min sync deadline.
        let defaults = host(120_000, 30_000, 2_700_000);
        assert_eq!(defaults.describe_cpu_budget_ms(), 120_000);
        assert_eq!(defaults.sync_cpu_budget_ms(), 2_700_000);

        let short = host(5_000, 30_000, 180_000);
        assert_eq!(short.describe_cpu_budget_ms(), 30_000);
        assert_eq!(short.sync_cpu_budget_ms(), 180_000);

        // install/invoke keep the plain CPU budget.
        assert_eq!(op_cpu_budget_ms(120_000, 120_000), 120_000);
    }

    #[test]
    fn missing_setting_from_a_dependency_names_the_dependency() {
        let (error, _, code, message) = map_nested_error(
            HostError::Provider {
                status: 400,
                code: "missing_setting".to_string(),
                message: "api_key".to_string(),
            },
            "github:org/repo:atomic_router_provider_apollo.wasm",
        );
        assert_eq!(code, "missing_setting");
        assert_eq!(
            message,
            "api_key (dependency github:org/repo:atomic_router_provider_apollo.wasm)"
        );
        assert_eq!(error.message, message);
        // Other dependency provider errors pass through verbatim.
        let (_, _, _, other) = map_nested_error(
            HostError::Provider {
                status: 500,
                code: "upstream_error".to_string(),
                message: "boom".to_string(),
            },
            "dep",
        );
        assert_eq!(other, "boom");
    }

    #[test]
    fn timeout_errors_are_classified_for_both_canonical_and_legacy_codes() {
        let error = |code: &str| wit::ProviderError {
            status: 504,
            code: code.to_string(),
            message: "timed out".to_string(),
        };
        assert_eq!(provider_error_status(&error("upstream_timeout")), None);
        assert_eq!(provider_error_status(&error("timeout")), None);
        assert_eq!(provider_error_status(&error("upstream_error")), Some(504));
        let other = wit::ProviderError {
            status: 500,
            code: "upstream_timeout".to_string(),
            message: "boom".to_string(),
        };
        assert_eq!(provider_error_status(&other), Some(500));
    }
}
