//! Three chat wire formats and router-side tool resolution (P3: D56, D59, D60, D61, D88,
//! D90, D103). Decode → catalog tool merge → plan (+ one lazy refresh on a miss) → the
//! attempt loop with commit point → tool-resolution rounds (at most `tool_rounds`) → final
//! encoding → request/attempt records.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use atomic_router_catalog::ToolEntry;
use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_provider_host::{CallOutcome, HostError, HostInvocation, InvokeStream};
use atomic_router_routing::Target;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, EntryKind, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, PromptBreakdown, RequestDraft, Usage};
use atomic_router_translation::{
    CatalogTool, ChatStreamEncoder, DecodedChat, Extensions, ToolCall, ToolCallCollector,
    apply_catalog_tools, assistant_message, assistant_message_from_content, complete_tool_calls,
    decode_chat_request, decode_chat_response, encode_chat_response, estimate_prompt_tokens,
    inject_system_prompt, opaque_error_text, opaque_request, parse_chat_event, request_text,
    select_catalog_tool_indices, tool_result_content, tool_result_message, usage_json,
};
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};

use crate::attempts::{self, AttemptFailure};
use crate::{IngressState, errors, now_ms, opt_ms, routes};

/// Per-request timeout overrides resolved from the opt-in headers (D248).
#[derive(Debug, Clone, Copy, Default)]
struct RequestTimeouts {
    first_event: Option<Duration>,
    idle: Option<Duration>,
    keepalive: Option<Duration>,
}

const HEADER_TIMEOUT_MS: &str = "x-atomic-router-timeout-ms";
const HEADER_FIRST_EVENT_MS: &str = "x-atomic-router-first-event-ms";
const HEADER_IDLE_MS: &str = "x-atomic-router-idle-ms";
const HEADER_KEEPALIVE_MS: &str = "x-atomic-router-keepalive-ms";

fn header_u64(headers: &axum::http::HeaderMap, name: &str) -> Option<u64> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// Resolves the streaming timeout keys from config plus the opt-in request headers
/// (D248, L1): a `0` header disables that deadline for this request (all four headers);
/// a nonzero header is clamped to 30 days and to the config value when it is > 0 (the
/// config max). Malformed headers are ignored. Keepalive clamps to 1000..=300000 ms.
fn request_timeouts(
    config: &crate::IngressConfig,
    headers: &axum::http::HeaderMap,
) -> RequestTimeouts {
    let max = atomic_router_shared::validate::MAX_TIMEOUT_MS;
    let clamp_override = |name: &str, config_ms: u64, max_ms: u64| -> Option<Option<Duration>> {
        if !config.allow_request_override {
            return None;
        }
        header_u64(headers, name).map(|value| match value {
            0 => None,
            value => {
                let mut ms = value.min(max).min(max_ms);
                if config_ms > 0 {
                    ms = ms.min(config_ms);
                }
                Some(Duration::from_millis(ms))
            }
        })
    };
    let first_event = match clamp_override(HEADER_FIRST_EVENT_MS, config.first_event_ms, max) {
        Some(value) => value,
        None => opt_ms(config.first_event_ms),
    };
    let idle = match clamp_override(HEADER_IDLE_MS, config.idle_ms, max) {
        Some(value) => value,
        None => opt_ms(config.idle_ms),
    };
    let keepalive = match clamp_override(HEADER_KEEPALIVE_MS, config.keepalive_ms, 300_000) {
        Some(value) => value.map(|duration| {
            Duration::from_millis((duration.as_millis() as u64).clamp(1000, 300_000))
        }),
        None => opt_ms(config.keepalive_ms),
    };
    RequestTimeouts {
        first_event,
        idle,
        keepalive,
    }
}

/// Resolves the request-level `total_ms` deadline (config plus the opt-in
/// `x-atomic-router-timeout-ms` cap, D248; L1: `0` disables for this request and a
/// nonzero header is clamped to 30 days and to the config `total_ms` when > 0).
fn total_deadline(
    config: &crate::IngressConfig,
    headers: &axum::http::HeaderMap,
) -> Option<tokio::time::Instant> {
    let max = atomic_router_shared::validate::MAX_TIMEOUT_MS;
    let duration = if config.allow_request_override
        && let Some(value) = header_u64(headers, HEADER_TIMEOUT_MS)
    {
        match value {
            0 => None,
            value => {
                let mut ms = value.min(max);
                if config.total_ms > 0 {
                    ms = ms.min(config.total_ms);
                }
                Some(Duration::from_millis(ms))
            }
        }
    } else {
        opt_ms(config.total_ms)
    };
    duration.map(|duration| tokio::time::Instant::now() + duration)
}

/// The chat entry point for one wire format: maps early errors to the route's envelope.
pub(crate) async fn handle(
    state: std::sync::Arc<IngressState>,
    request_id: String,
    request: Request,
    wire_format: WireFormat,
) -> Response {
    let started_at = now_ms();
    let timeouts = request_timeouts(&state.config, request.headers());
    let total_deadline = total_deadline(&state.config, request.headers());
    match run(
        state.clone(),
        request_id.clone(),
        request,
        wire_format,
        started_at,
        total_deadline,
        timeouts,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => routes::wire_error_response(wire_format, &error, &request_id),
    }
}

fn elapsed_ms(started: Instant) -> i64 {
    started.elapsed().as_millis() as i64
}

fn internal(message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::Internal, message)
}

/// The `total_ms` expiry outcome (D81, D105).
fn total_timeout_error() -> RouterError {
    AttemptFailure::Timeout {
        deadline: "total_ms",
    }
    .to_router_error()
}

fn add_usage(total: &mut Usage, usage: &Usage) {
    total.input_tokens += usage.input_tokens;
    total.output_tokens += usage.output_tokens;
    total.cached_tokens_in += usage.cached_tokens_in;
    for (name, quantity) in &usage.measures {
        *total.measures.entry(name.clone()).or_insert(0.0) += *quantity;
    }
}

/// The summed usage as a `chat.event/v1` `usage` event.
fn usage_event(usage: &Usage) -> Value {
    let mut value = usage_json(
        usage.input_tokens,
        usage.output_tokens,
        usage.cached_tokens_in,
        &usage.measures,
    );
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "schema".to_string(),
            Value::String("atomic-router.chat.event/v1".to_string()),
        );
        object.insert("type".to_string(), Value::String("usage".to_string()));
    }
    value
}

/// The decoded, tool-merged request after planning.
struct Prepared {
    model: String,
    stream: bool,
    extensions: Extensions,
    normalized: Value,
    client_tools: HashSet<String>,
    canonical_model: String,
    prompt_breakdown: PromptBreakdown,
    merged_tools_count: usize,
}

/// Response header carrying the number of catalog tools merged into this chat request
/// (D205).
pub const MERGED_TOOLS_HEADER: &str = "x-atomic-router-merged-tools";

async fn prepare(
    state: &std::sync::Arc<IngressState>,
    request: Request,
    wire_format: WireFormat,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<Prepared, RouterError> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if !media_type.eq_ignore_ascii_case("application/json") {
        return Err(RouterError::new(
            ErrorKind::UnsupportedMediaType,
            "chat requests must use Content-Type: application/json",
        ));
    }
    let raw_body = match crate::timeout_opt(
        total_deadline,
        routes::read_body(request, state.config.body_limit_bytes),
    )
    .await
    {
        Ok(result) => result?,
        Err(()) => return Err(total_timeout_error()),
    };
    let body: Value = serde_json::from_slice(&raw_body).map_err(|error| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            format!("body is not valid JSON: {error}"),
        )
    })?;
    let DecodedChat {
        mut normalized,
        model,
        stream,
        extensions,
    } = decode_chat_request(wire_format, &body)?;
    // Prompt-breakdown inputs (D140): the client payload before any router addition, and
    // the client message text used by `[tools] merge = "matching"`.
    let client_payload = normalized.clone();
    let matching_text = request_text(&client_payload);
    // System-prompt injection (D129): prepend the router instruction once, before any
    // client-provided system/developer message; every tool-loop round reuses `normalized`.
    let injected = match state.config.system_prompt.as_deref() {
        Some(instruction) => inject_system_prompt(&mut normalized, instruction),
        None => false,
    };
    // Client-declared tools are captured before the catalog merge: they shadow the catalog.
    let client_tools: HashSet<String> = normalized
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // H-2: select matching entries from the cached entry metadata (no schema JSON parsed),
    // then load `input_schema` only for the selected entries (<= merge_max).
    let meta = state.catalog.entry_meta()?;
    // D268: borrow the cached `EntryMeta` rows for selection (no per-entry String clones),
    // then load `input_schema` and clone only the selected entries (<= merge_max).
    let refs: Vec<atomic_router_translation::CatalogToolRef<'_>> = meta
        .iter()
        .map(|entry| atomic_router_translation::CatalogToolRef {
            mcp_name: &entry.mcp_name,
            local_name: &entry.local_name,
            description: &entry.description,
            tags: &entry.tags,
        })
        .collect();
    let indices = select_catalog_tool_indices(
        &normalized,
        &refs,
        state.config.tools_merge,
        &matching_text,
        state.config.tools_merge_max,
    );
    let mut selected: Vec<CatalogTool> = Vec::with_capacity(indices.len());
    for index in indices {
        let entry = &meta[index];
        let input_schema = match state
            .catalog
            .db()
            .get_entry_by_mcp_name(&entry.mcp_name)
            .map_err(|error| {
                atomic_router_shared::error::RouterError::new(
                    atomic_router_shared::error::ErrorKind::Internal,
                    format!("store: {error}"),
                )
            })? {
            Some(row) => row.input_schema,
            None => serde_json::json!({"type": "object"}),
        };
        selected.push(CatalogTool {
            mcp_name: entry.mcp_name.clone(),
            local_name: entry.local_name.clone(),
            description: entry.description.clone(),
            input_schema,
            tags: entry.tags.clone(),
        });
    }
    let merged_tools_count = apply_catalog_tools(&mut normalized, &selected);
    // Prompt breakdown (D140): estimated tokens over the serialized JSON of each part;
    // not upstream tokenizer counts.
    let router_prompt = if injected {
        // The injection inserts the instruction at messages[0] and never removes messages.
        normalized
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|messages| messages.first())
            .map(estimate_prompt_tokens)
            .unwrap_or(0)
    } else {
        0
    };
    let before_names: HashSet<String> = client_tools.clone();
    let merged_tools: u64 = normalized
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter(|tool| {
                    !tool
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|name| before_names.contains(name))
                })
                .map(estimate_prompt_tokens)
                .sum()
        })
        .unwrap_or(0);
    let prompt_breakdown = PromptBreakdown {
        router_prompt: router_prompt as i64,
        merged_tools: merged_tools as i64,
        client: estimate_prompt_tokens(&client_payload) as i64,
    };

    // Plan: alias → canonical chain; on an unknown model run one lazy refresh and retry
    // (D77, D99).
    let plan = match atomic_router_routing::plan(state.catalog.as_ref(), Surface::Chat, &model) {
        Ok(plan) => plan,
        Err(error) if error.kind == ErrorKind::UnknownModel => {
            let refreshed = crate::timeout_opt(
                total_deadline,
                lazy_refresh(
                    state.catalog.db(),
                    &state.host,
                    &state.managed_dir,
                    state.config.refresh_min_interval_ms,
                    now_ms(),
                ),
            )
            .await;
            match refreshed {
                Ok(result) => {
                    result?;
                }
                Err(()) => return Err(total_timeout_error()),
            }
            atomic_router_routing::plan(state.catalog.as_ref(), Surface::Chat, &model)?
        }
        Err(error) => return Err(error),
    };
    let canonical_model = plan.canonical_model.clone();
    normalized["model"] = Value::String(canonical_model.clone());
    Ok(Prepared {
        model,
        stream,
        extensions,
        normalized,
        client_tools,
        canonical_model,
        prompt_breakdown,
        merged_tools_count,
    })
}

async fn run(
    state: std::sync::Arc<IngressState>,
    request_id: String,
    request: Request,
    wire_format: WireFormat,
    started_at: i64,
    total_deadline: Option<tokio::time::Instant>,
    timeouts: RequestTimeouts,
) -> Result<Response, RouterError> {
    let prepared = prepare(&state, request, wire_format, total_deadline).await?;
    let merged_tools = prepared.merged_tools_count;
    let response = if prepared.stream {
        run_stream(
            state,
            request_id,
            wire_format,
            prepared,
            started_at,
            total_deadline,
            timeouts,
        )
        .await?
    } else {
        run_complete(
            state,
            request_id,
            wire_format,
            prepared,
            started_at,
            total_deadline,
        )
        .await?
    };
    let mut response = response;
    if let Ok(value) = header::HeaderValue::from_str(&merged_tools.to_string()) {
        response
            .headers_mut()
            .insert(header::HeaderName::from_static(MERGED_TOOLS_HEADER), value);
    }
    Ok(response)
}

/// An attempt that started but has not produced its final attempt row yet.
enum PendingAttempt {
    Model {
        meta: InvokeMeta,
        usage: Option<Usage>,
    },
    Tool {
        entry: ToolEntry,
        attempt_index: i64,
        started_at: i64,
        started: Instant,
    },
}

/// Request recorder with a disconnect drop guard: an unfinished request is recorded as
/// `cancelled` 499 with the attempts gathered so far, including the in-flight attempt
/// (D68, D105).
struct Recorder {
    state: std::sync::Arc<IngressState>,
    tracker: attempts::CallTracker,
    request_id: String,
    requested_model: String,
    wire_format: WireFormat,
    started_at: i64,
    drafts: Vec<AttemptDraft>,
    tool_rounds: i64,
    prompt_breakdown: PromptBreakdown,
    media_output: Option<Value>,
    finished: bool,
    pending: Option<PendingAttempt>,
}

impl Recorder {
    fn new(
        state: std::sync::Arc<IngressState>,
        tracker: attempts::CallTracker,
        request_id: String,
        requested_model: String,
        wire_format: WireFormat,
        started_at: i64,
        prompt_breakdown: PromptBreakdown,
    ) -> Self {
        Self {
            state,
            tracker,
            request_id,
            requested_model,
            wire_format,
            started_at,
            drafts: Vec::new(),
            tool_rounds: 0,
            prompt_breakdown,
            media_output: None,
            finished: false,
            pending: None,
        }
    }

    fn push_attempt(&mut self, draft: AttemptDraft) {
        self.drafts.push(draft);
    }

    fn set_media_output(&mut self, output: Option<Value>) {
        if output.is_some() {
            self.media_output = output;
        }
    }

    fn set_pending_model(&mut self, meta: InvokeMeta) {
        self.pending = Some(PendingAttempt::Model { meta, usage: None });
    }

    fn set_pending_tool(&mut self, entry: &ToolEntry, started_at: i64, started: Instant) -> i64 {
        let attempt_index = self.tracker.next_attempt_index();
        self.pending = Some(PendingAttempt::Tool {
            entry: entry.clone(),
            attempt_index,
            started_at,
            started,
        });
        attempt_index
    }

    fn set_pending_usage(&mut self, usage: &Usage) {
        if let Some(PendingAttempt::Model { usage: slot, .. }) = &mut self.pending {
            *slot = Some(usage.clone());
        }
    }

    fn clear_pending(&mut self) {
        self.pending = None;
    }

    fn finish(
        &mut self,
        status: RequestStatus,
        http_status: Option<i64>,
        error_code: Option<String>,
        error_message: Option<String>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        if let Some(pending) = self.pending.take() {
            self.drafts.push(match pending {
                PendingAttempt::Model { meta, usage } => model_attempt_draft(
                    &meta,
                    usage,
                    AttemptStatus::Cancelled,
                    Some("cancelled".to_string()),
                    Some("client disconnected".to_string()),
                ),
                PendingAttempt::Tool {
                    entry,
                    attempt_index,
                    started_at,
                    started,
                } => tool_attempt_draft(
                    &entry,
                    attempt_index,
                    started_at,
                    started,
                    AttemptStatus::Cancelled,
                    None,
                    None,
                    Some("cancelled".to_string()),
                    Some("client disconnected".to_string()),
                ),
            });
        }
        self.drafts.extend(self.tracker.take_nested());
        let draft = RequestDraft {
            id: self.request_id.clone(),
            started_at: self.started_at,
            finished_at: now_ms(),
            kind: RequestKind::Chat,
            wire_format: self.wire_format,
            model: Some(self.requested_model.clone()),
            status,
            http_status,
            error_code,
            error_message,
            tool_rounds: self.tool_rounds,
            prompt_breakdown: Some(self.prompt_breakdown),
            media_output: self.media_output.take(),
            attempts: std::mem::take(&mut self.drafts),
        };
        self.state.telemetry.record(&draft);
    }

    fn finish_error(&mut self, error: &RouterError, http_status: i64) {
        self.finish(
            RequestStatus::Error,
            Some(http_status),
            Some(error.code.clone()),
            Some(error.message.clone()),
        );
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(
                RequestStatus::Cancelled,
                Some(499),
                Some("cancelled".to_string()),
                Some("client disconnected".to_string()),
            );
        }
    }
}

/// Per-attempt metadata kept while a model attempt is in flight.
#[derive(Clone)]
struct InvokeMeta {
    attempt_index: i64,
    tracker: attempts::CallTracker,
    plugin_id: String,
    declared_name: String,
    price: Option<Price>,
    started_at: i64,
    started: Instant,
}

enum ModelInvoke {
    Complete {
        bytes: Vec<u8>,
    },
    Stream {
        stream: InvokeStream,
    },
    Failed {
        failure: AttemptFailure,
        draft: AttemptDraft,
    },
    TimedOutTotal {
        failure: AttemptFailure,
        draft: AttemptDraft,
    },
}

fn model_attempt_draft(
    meta: &InvokeMeta,
    usage: Option<Usage>,
    status: AttemptStatus,
    error_code: Option<String>,
    error_message: Option<String>,
) -> AttemptDraft {
    AttemptDraft {
        attempt_index: meta.attempt_index,
        kind: AttemptKind::Model,
        plugin_id: Some(meta.plugin_id.clone()),
        provider_model: Some(meta.declared_name.clone()),
        entry: None,
        status,
        http_status: None,
        latency_ms: elapsed_ms(meta.started),
        usage,
        price: meta.price.clone(),
        error_code,
        error_message,
        started_at: meta.started_at,
    }
}

fn model_ok_draft(meta: &InvokeMeta, usage: Option<Usage>) -> AttemptDraft {
    model_attempt_draft(meta, usage, AttemptStatus::Ok, None, None)
}

fn model_error_draft(
    meta: &InvokeMeta,
    usage: Option<Usage>,
    code: String,
    message: String,
) -> AttemptDraft {
    model_attempt_draft(meta, usage, AttemptStatus::Error, Some(code), Some(message))
}

fn model_failure_draft(
    meta: &InvokeMeta,
    failure: &AttemptFailure,
    usage: Option<Usage>,
) -> AttemptDraft {
    AttemptDraft {
        attempt_index: meta.attempt_index,
        kind: AttemptKind::Model,
        plugin_id: Some(meta.plugin_id.clone()),
        provider_model: Some(meta.declared_name.clone()),
        entry: None,
        status: failure.status(),
        http_status: failure.http_status(),
        latency_ms: elapsed_ms(meta.started),
        usage,
        price: meta.price.clone(),
        error_code: Some(failure.error_code()),
        error_message: Some(failure.error_message()),
        started_at: meta.started_at,
    }
}

/// Builds the per-attempt metadata (price row, timestamps) before the invocation starts,
/// so the in-flight attempt can be recorded on a client disconnect.
fn model_meta(
    state: &IngressState,
    target: &Target,
    tracker: &attempts::CallTracker,
) -> Result<InvokeMeta, RouterError> {
    let price =
        state
            .catalog
            .model_price(&target.plugin_key, Surface::Chat, &target.declared_name)?;
    Ok(InvokeMeta {
        attempt_index: tracker.next_attempt_index(),
        tracker: tracker.clone(),
        plugin_id: target.plugin_id.clone(),
        declared_name: target.declared_name.clone(),
        price,
        started_at: now_ms(),
        started: Instant::now(),
    })
}

/// The attempt deadline for one chat model target (D248): a descriptor `timeout_ms`
/// override replaces the surface key (`0` = no deadline, clamped to 30 days); absent
/// uses `first_event_ms` (streaming) or `nonstream_ms` (non-streaming).
fn model_attempt_deadline(
    config_first_event: Option<Duration>,
    config_nonstream: Option<Duration>,
    target: &Target,
    stream: bool,
) -> Option<Duration> {
    match target.timeout_ms {
        Some(0) => None,
        Some(value) => Some(Duration::from_millis(
            (value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS),
        )),
        None => {
            if stream {
                config_first_event
            } else {
                config_nonstream
            }
        }
    }
}

/// The attempt deadline for one opaque tool/media entry (D248): an entry `timeout_ms`
/// override replaces `tool_run_ms` / `media_ms` (`0` = no deadline, clamped to 30 days).
fn entry_attempt_deadline(entry: &ToolEntry, global_ms: u64) -> Option<Duration> {
    match entry.timeout_ms {
        Some(0) => None,
        Some(value) => Some(Duration::from_millis(
            (value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS),
        )),
        None => opt_ms(global_ms),
    }
}

/// Invokes one chat target within `attempt_deadline` and `total_deadline` (D56, D59, D82).
#[allow(clippy::too_many_arguments)]
async fn invoke_model(
    state: &std::sync::Arc<IngressState>,
    target: &Target,
    meta: &InvokeMeta,
    payload: &[u8],
    attempt_deadline: Option<Duration>,
    total_deadline: Option<tokio::time::Instant>,
    expect_stream: bool,
    deadline_label: &'static str,
) -> Result<ModelInvoke, RouterError> {
    let slug = naming::slug(&target.plugin_key);
    let module_path = state
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("module.wasm");
    let wasm = match state
        .host
        .load_module_async(&target.plugin_key, &module_path)
        .await
    {
        Ok(wasm) => wasm,
        Err(error) => {
            let failure = AttemptFailure::Protocol(error);
            let draft = model_failure_draft(meta, &failure, None);
            return Ok(ModelInvoke::Failed { failure, draft });
        }
    };
    let hosts = state
        .catalog
        .plugin_hosts(&target.plugin_key)?
        .unwrap_or_default();
    let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
    let invocation = HostInvocation {
        surface: Surface::Chat,
        model: Some(target.declared_name.clone()),
        entry: None,
        payload: payload.to_vec(),
        context: meta.tracker.context.clone(),
    };
    let outcome = crate::timeout_opt(
        total_deadline,
        state.host.invoke_with_deadline(
            &target.plugin_key,
            &wasm.bytes,
            &data_dir,
            &hosts,
            &invocation,
            attempt_deadline,
        ),
    )
    .await;
    match outcome {
        Err(()) => {
            let failure = AttemptFailure::Timeout {
                deadline: "total_ms",
            };
            let draft = model_failure_draft(meta, &failure, None);
            Ok(ModelInvoke::TimedOutTotal { failure, draft })
        }
        Ok(Err(host_error)) => {
            let failure = attempts::classify_host_error_with_deadline(
                &target.plugin_id,
                host_error,
                deadline_label,
            );
            let draft = model_failure_draft(meta, &failure, None);
            Ok(ModelInvoke::Failed { failure, draft })
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => {
            if expect_stream {
                let failure = AttemptFailure::Protocol(
                    "module returned a complete response for a streaming request".to_string(),
                );
                let draft = model_failure_draft(meta, &failure, None);
                Ok(ModelInvoke::Failed { failure, draft })
            } else {
                Ok(ModelInvoke::Complete { bytes })
            }
        }
        Ok(Ok(CallOutcome::Stream(stream))) => {
            if expect_stream {
                Ok(ModelInvoke::Stream { stream })
            } else {
                let failure = AttemptFailure::Protocol(
                    "module returned a stream for a non-streaming request".to_string(),
                );
                let draft = model_failure_draft(meta, &failure, None);
                Ok(ModelInvoke::Failed { failure, draft })
            }
        }
        Ok(Ok(CallOutcome::Session(_))) => {
            let failure =
                AttemptFailure::Protocol("chat invoke returned a realtime session".to_string());
            let draft = model_failure_draft(meta, &failure, None);
            Ok(ModelInvoke::Failed { failure, draft })
        }
    }
}

fn tool_attempt_kind(entry: &ToolEntry) -> AttemptKind {
    match entry.kind {
        EntryKind::Tool => AttemptKind::Tool,
        EntryKind::Media => AttemptKind::Media,
    }
}

#[allow(clippy::too_many_arguments)]
fn tool_attempt_draft(
    entry: &ToolEntry,
    attempt_index: i64,
    started_at: i64,
    started: Instant,
    status: AttemptStatus,
    http_status: Option<i64>,
    usage: Option<Usage>,
    error_code: Option<String>,
    error_message: Option<String>,
) -> AttemptDraft {
    AttemptDraft {
        attempt_index,
        kind: tool_attempt_kind(entry),
        plugin_id: Some(entry.plugin_id.clone()),
        provider_model: None,
        entry: Some(entry.local_name.clone()),
        status,
        http_status,
        latency_ms: elapsed_ms(started),
        usage,
        price: Some(entry.price.clone()),
        error_code,
        error_message,
        started_at,
    }
}

struct ToolRun {
    draft: AttemptDraft,
    content: Vec<Value>,
    is_error: bool,
    media_output: Option<Value>,
}

enum ToolInvoke {
    Done(ToolRun),
    TotalTimeout {
        failure: AttemptFailure,
        draft: AttemptDraft,
    },
}

fn tool_error_run(
    entry: &ToolEntry,
    attempt_index: i64,
    started_at: i64,
    started: Instant,
    failure: &AttemptFailure,
) -> ToolRun {
    let code = failure.error_code();
    let message = failure.error_message();
    ToolRun {
        draft: tool_attempt_draft(
            entry,
            attempt_index,
            started_at,
            started,
            failure.status(),
            failure.http_status(),
            None,
            Some(code.clone()),
            Some(message.clone()),
        ),
        content: vec![json!({
            "type": "text",
            "text": opaque_error_text(&code, &message),
        })],
        is_error: true,
        media_output: None,
    }
}

/// Runs one catalog entry for a resolved tool call (D61, D90): `surface = entry.kind`,
/// `entry = manifest.name`, full opaque request envelope, `tool_run_ms`/`media_ms`.
/// Failures become an error result fed back to the model; only `total_ms` aborts.
async fn run_tool(
    state: &std::sync::Arc<IngressState>,
    entry: &ToolEntry,
    call: &ToolCall,
    total_deadline: Option<tokio::time::Instant>,
    attempt_index: i64,
    tracker: &attempts::CallTracker,
) -> Result<ToolInvoke, RouterError> {
    let started_at = now_ms();
    let started = Instant::now();
    let (surface, deadline_key, deadline_ms) = match entry.kind {
        EntryKind::Tool => (Surface::Tool, "tool_run_ms", state.config.tool_run_ms),
        EntryKind::Media => (Surface::Media, "media_ms", state.config.media_ms),
    };
    let attempt_deadline = entry_attempt_deadline(entry, deadline_ms);
    let slug = naming::slug(&entry.plugin_key);
    let module_path = state
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("module.wasm");
    let wasm = match state
        .host
        .load_module_async(&entry.plugin_key, &module_path)
        .await
    {
        Ok(wasm) => wasm,
        Err(error) => {
            let failure = AttemptFailure::Protocol(error);
            return Ok(ToolInvoke::Done(tool_error_run(
                entry,
                attempt_index,
                started_at,
                started,
                &failure,
            )));
        }
    };
    let hosts = state
        .catalog
        .plugin_hosts(&entry.plugin_key)?
        .unwrap_or_default();
    let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
    let payload = serde_json::to_vec(&opaque_request(call.arguments_value()))
        .map_err(|error| internal(format!("serialize opaque request: {error}")))?;
    let invocation = HostInvocation {
        surface,
        model: None,
        entry: Some(entry.local_name.clone()),
        payload,
        context: tracker.context.clone(),
    };
    let outcome = crate::timeout_opt(
        total_deadline,
        state.host.invoke_with_deadline(
            &entry.plugin_key,
            &wasm.bytes,
            &data_dir,
            &hosts,
            &invocation,
            attempt_deadline,
        ),
    )
    .await;
    match outcome {
        Err(()) => {
            let failure = AttemptFailure::Timeout {
                deadline: "total_ms",
            };
            let draft = tool_attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                failure.status(),
                failure.http_status(),
                None,
                Some(failure.error_code()),
                Some(failure.error_message()),
            );
            Ok(ToolInvoke::TotalTimeout { failure, draft })
        }
        Ok(Err(host_error)) => {
            let failure = match host_error {
                HostError::Timeout => AttemptFailure::Timeout {
                    deadline: deadline_key,
                },
                other => attempts::classify_host_error_with_deadline(
                    &entry.plugin_id,
                    other,
                    deadline_key,
                ),
            };
            Ok(ToolInvoke::Done(tool_error_run(
                entry,
                attempt_index,
                started_at,
                started,
                &failure,
            )))
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => {
            let response = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .filter(|value| {
                    value.get("schema").and_then(Value::as_str)
                        == Some("atomic-router.opaque.response/v1")
                });
            let Some(response) = response else {
                let failure =
                    AttemptFailure::Protocol("invalid opaque response envelope".to_string());
                return Ok(ToolInvoke::Done(tool_error_run(
                    entry,
                    attempt_index,
                    started_at,
                    started,
                    &failure,
                )));
            };
            let blocks = response
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let content = tool_result_content(&blocks);
            let is_error = response
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let media_output = if entry.kind == EntryKind::Media {
                atomic_router_shared::media::media_output_json(&blocks)
            } else {
                None
            };
            let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
            let draft = tool_attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                AttemptStatus::Ok,
                None,
                Some(usage),
                None,
                None,
            );
            Ok(ToolInvoke::Done(ToolRun {
                draft,
                content,
                is_error,
                media_output,
            }))
        }
        Ok(Ok(CallOutcome::Stream(_))) | Ok(Ok(CallOutcome::Session(_))) => {
            let failure =
                AttemptFailure::Protocol("tool invoke returned a non-complete result".to_string());
            Ok(ToolInvoke::Done(tool_error_run(
                entry,
                attempt_index,
                started_at,
                started,
                &failure,
            )))
        }
    }
}

fn resolve_tool_entries(
    state: &IngressState,
    calls: &[ToolCall],
    client_tools: &HashSet<String>,
) -> Result<Option<Vec<ToolEntry>>, RouterError> {
    let mut entries = Vec::with_capacity(calls.len());
    for call in calls {
        if client_tools.contains(&call.name) {
            return Ok(None);
        }
        match state.catalog.tool_entry_by_mcp_name(&call.name)? {
            Some(entry) => entries.push(entry),
            None => return Ok(None),
        }
    }
    Ok(Some(entries))
}

// ---------------------------------------------------------------------------------------
// Non-streaming chat: one complete response in the client wire format.
// ---------------------------------------------------------------------------------------

async fn run_complete(
    state: std::sync::Arc<IngressState>,
    request_id: String,
    wire_format: WireFormat,
    prepared: Prepared,
    started_at: i64,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<Response, RouterError> {
    let Prepared {
        model,
        extensions,
        mut normalized,
        client_tools,
        prompt_breakdown,
        ..
    } = prepared;
    let requested_model = model.clone();
    let tracker = attempts::CallTracker::new(&request_id, crate::tracker_deadline(total_deadline));
    let mut recorder = Recorder::new(
        state.clone(),
        tracker,
        request_id.clone(),
        model,
        wire_format,
        started_at,
        prompt_breakdown,
    );
    let mut total_usage = Usage::default();
    loop {
        // The chain is ordered once per round (architecture §7).
        let plan = match atomic_router_routing::plan(
            state.catalog.as_ref(),
            Surface::Chat,
            &requested_model,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
        };
        normalized["model"] = Value::String(plan.canonical_model.clone());
        let payload = match serde_json::to_vec(&normalized) {
            Ok(payload) => payload,
            Err(error) => {
                let error = internal(format!("serialize chat request: {error}"));
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
        };
        let mut complete: Option<Value> = None;
        let mut last_failure: Option<AttemptFailure> = None;
        for target in &plan.targets {
            if crate::past(total_deadline) {
                last_failure = Some(AttemptFailure::Timeout {
                    deadline: "total_ms",
                });
                break;
            }
            let meta = match model_meta(&state, target, &recorder.tracker) {
                Ok(meta) => meta,
                Err(error) => {
                    recorder.finish_error(&error, error.status as i64);
                    return Err(error);
                }
            };
            recorder.set_pending_model(meta.clone());
            let deadline = model_attempt_deadline(
                opt_ms(state.config.first_event_ms),
                opt_ms(state.config.nonstream_ms),
                target,
                false,
            );
            let outcome = match invoke_model(
                &state,
                target,
                &meta,
                &payload,
                deadline,
                total_deadline,
                false,
                "nonstream_ms",
            )
            .await
            {
                Ok(outcome) => {
                    recorder.clear_pending();
                    outcome
                }
                Err(error) => {
                    recorder.clear_pending();
                    recorder.finish_error(&error, error.status as i64);
                    return Err(error);
                }
            };
            match outcome {
                ModelInvoke::Complete { bytes } => match decode_chat_response(&bytes) {
                    Ok(response) => {
                        let round_usage =
                            Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
                        add_usage(&mut total_usage, &round_usage);
                        recorder.push_attempt(model_ok_draft(&meta, Some(round_usage)));
                        complete = Some(response);
                        break;
                    }
                    Err(error) => {
                        let failure = AttemptFailure::Protocol(error.message);
                        recorder.push_attempt(model_failure_draft(&meta, &failure, None));
                        last_failure = Some(failure);
                    }
                },
                ModelInvoke::Failed { failure, draft } => {
                    recorder.push_attempt(draft);
                    last_failure = Some(failure);
                }
                ModelInvoke::TimedOutTotal { failure, draft } => {
                    recorder.push_attempt(draft);
                    last_failure = Some(failure);
                    break;
                }
                ModelInvoke::Stream { .. } => unreachable!("complete expected"),
            }
        }
        let Some(mut response) = complete else {
            let failure = last_failure.unwrap_or(AttemptFailure::Timeout {
                deadline: "total_ms",
            });
            let error = failure.to_router_error();
            recorder.finish_error(&error, error.status as i64);
            return Err(error);
        };

        let calls = complete_tool_calls(&response);
        let mut resolved_entries: Option<Vec<ToolEntry>> = None;
        if !calls.is_empty() && (recorder.tool_rounds.max(0) as usize) < state.config.tool_rounds {
            match resolve_tool_entries(&state, &calls, &client_tools) {
                Ok(entries) => resolved_entries = entries,
                Err(error) => {
                    recorder.finish_error(&error, error.status as i64);
                    return Err(error);
                }
            }
        }
        if let Some(entries) = resolved_entries {
            let blocks = response
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let assistant = assistant_message_from_content(&blocks);
            let mut tool_messages = Vec::new();
            let mut aborted: Option<RouterError> = None;
            for (call, entry) in calls.iter().zip(entries.iter()) {
                if crate::past(total_deadline) {
                    aborted = Some(total_timeout_error());
                    break;
                }
                let attempt_index = recorder.set_pending_tool(entry, now_ms(), Instant::now());
                let outcome = match run_tool(
                    &state,
                    entry,
                    call,
                    total_deadline,
                    attempt_index,
                    &recorder.tracker,
                )
                .await
                {
                    Ok(outcome) => {
                        recorder.clear_pending();
                        outcome
                    }
                    Err(error) => {
                        recorder.clear_pending();
                        aborted = Some(error);
                        break;
                    }
                };
                match outcome {
                    ToolInvoke::TotalTimeout { failure, draft } => {
                        recorder.push_attempt(draft);
                        aborted = Some(failure.to_router_error());
                        break;
                    }
                    ToolInvoke::Done(run) => {
                        recorder.push_attempt(run.draft);
                        recorder.set_media_output(run.media_output);
                        tool_messages.push(tool_result_message(
                            &call.id,
                            run.content,
                            run.is_error,
                        ));
                    }
                }
            }
            if let Some(error) = aborted {
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
            if let Some(messages) = normalized.get_mut("messages").and_then(Value::as_array_mut) {
                messages.push(assistant);
                messages.extend(tool_messages);
            }
            recorder.tool_rounds += 1;
            continue;
        }

        response["usage"] = usage_json(
            total_usage.input_tokens,
            total_usage.output_tokens,
            total_usage.cached_tokens_in,
            &total_usage.measures,
        );
        let body = match encode_chat_response(
            wire_format,
            &plan.canonical_model,
            &response,
            &extensions,
        ) {
            Ok(body) => body,
            Err(error) => {
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
        };
        recorder.finish(RequestStatus::Ok, Some(200), None, None);
        return Ok(errors::json_ok(body, &request_id));
    }
}

// ---------------------------------------------------------------------------------------
// Streaming chat: a state machine that drives rounds and tool runs while emitting SSE.
// ---------------------------------------------------------------------------------------

enum Stage {
    StartRound,
    Read,
    RunTools,
}

struct PendingTools {
    calls: Vec<ToolCall>,
    entries: Vec<ToolEntry>,
    text: String,
}

struct ChatSession {
    state: std::sync::Arc<IngressState>,
    recorder: Recorder,
    normalized: Value,
    client_tools: HashSet<String>,
    total_deadline: Option<tokio::time::Instant>,
    timeouts: RequestTimeouts,
    encoder: ChatStreamEncoder,
    frames: VecDeque<Bytes>,
    finished: bool,
    /// Wire commit (headers sent): the response was returned before the first frame (D248).
    wire_committed: bool,
    /// Content commit (failover boundary): a real client frame was queued (D248).
    content_committed: bool,
    total_usage: Usage,
    saw_usage: bool,
    stage: Stage,
    target_index: usize,
    last_failure: Option<AttemptFailure>,
    stream: Option<InvokeStream>,
    attempt_deadline_at: Option<tokio::time::Instant>,
    first_item: bool,
    current_meta: Option<InvokeMeta>,
    round_usage: Option<Usage>,
    collector: ToolCallCollector,
    held_tool_events: Vec<Value>,
    round_text: String,
    pending_tools: Option<PendingTools>,
    /// When the last real content/state frame was emitted (`idle_ms` anchor, D248).
    idle_reset_at: Option<tokio::time::Instant>,
}

/// The per-format SSE keepalive frame (D248, r2 R1).
pub(crate) fn keepalive_frame(wire_format: WireFormat) -> &'static [u8] {
    match wire_format {
        WireFormat::OpenaiResponses => b"event: keepalive\ndata: {\"type\":\"keepalive\"}\n\n",
        WireFormat::AnthropicMessages => b"event: ping\ndata: {\"type\":\"ping\"}\n\n",
        _ => b": keepalive\n\n",
    }
}

impl ChatSession {
    #[allow(clippy::too_many_arguments)]
    fn new(
        state: std::sync::Arc<IngressState>,
        request_id: String,
        wire_format: WireFormat,
        model: String,
        canonical_model: String,
        extensions: Extensions,
        normalized: Value,
        client_tools: HashSet<String>,
        started_at: i64,
        total_deadline: Option<tokio::time::Instant>,
        prompt_breakdown: PromptBreakdown,
        timeouts: RequestTimeouts,
    ) -> Self {
        let encoder = ChatStreamEncoder::new(wire_format, &canonical_model, extensions);
        let tracker =
            attempts::CallTracker::new(&request_id, crate::tracker_deadline(total_deadline));
        let recorder = Recorder::new(
            state.clone(),
            tracker,
            request_id,
            model,
            wire_format,
            started_at,
            prompt_breakdown,
        );
        Self {
            state,
            recorder,
            normalized,
            client_tools,
            total_deadline,
            timeouts,
            encoder,
            frames: VecDeque::new(),
            finished: false,
            wire_committed: true,
            content_committed: false,
            total_usage: Usage::default(),
            saw_usage: false,
            stage: Stage::StartRound,
            target_index: 0,
            last_failure: None,
            stream: None,
            attempt_deadline_at: None,
            first_item: false,
            current_meta: None,
            round_usage: None,
            collector: ToolCallCollector::new(),
            held_tool_events: Vec::new(),
            round_text: String::new(),
            pending_tools: None,
            idle_reset_at: None,
        }
    }

    /// Returns the next real SSE chunk, driving further rounds/tools as needed.
    async fn next_frame(&mut self) -> Option<Bytes> {
        loop {
            if let Some(frame) = self.frames.pop_front() {
                return Some(frame);
            }
            if self.finished {
                return None;
            }
            self.advance().await;
        }
    }

    async fn advance(&mut self) {
        while self.frames.is_empty() && !self.finished {
            match self.stage {
                Stage::StartRound => self.begin_round().await,
                Stage::Read => self.read_event().await,
                Stage::RunTools => self.run_tools().await,
            }
        }
    }

    fn push_frames(&mut self, frames: Vec<u8>) {
        if !frames.is_empty() {
            self.content_committed = true;
            self.idle_reset_at = Some(tokio::time::Instant::now());
            self.frames.push_back(Bytes::from(frames));
        }
    }

    fn emit_error_frame(&mut self, code: &str, message: &str) {
        let frame = self.encoder.error_frame(code, message);
        if !frame.is_empty() {
            self.frames.push_back(Bytes::from(frame));
        }
    }

    /// Fails the stream after the wire commit (headers already sent): in-protocol error
    /// frame on HTTP 200, no `[DONE]` (D248).
    fn fail_with_error(&mut self, error: RouterError) {
        self.stream = None;
        self.current_meta = None;
        self.recorder.clear_pending();
        self.emit_error_frame(&error.code, &error.message);
        self.recorder.finish(
            RequestStatus::Error,
            Some(200),
            Some(error.code.clone()),
            Some(error.message.clone()),
        );
        self.finished = true;
    }

    fn reset_round_accumulators(&mut self) {
        self.collector = ToolCallCollector::new();
        self.held_tool_events.clear();
        self.round_text.clear();
        self.round_usage = None;
        self.stream = None;
        self.current_meta = None;
    }

    fn abort_router_error(&mut self, error: RouterError) {
        if self.wire_committed {
            self.fail_with_error(error);
        } else {
            // Unreachable with headers sent immediately; retained for clarity.
            self.recorder.finish_error(&error, error.status as i64);
            self.finished = true;
        }
    }

    fn round_failure(&mut self, failure: AttemptFailure) {
        self.stream = None;
        self.current_meta = None;
        self.recorder.clear_pending();
        let error = failure.to_router_error();
        if self.wire_committed {
            self.fail_with_error(error);
        } else {
            self.recorder.finish_error(&error, error.status as i64);
            self.finished = true;
        }
    }

    fn round_attempt_failure(&mut self, failure: AttemptFailure) {
        let usage = self.round_usage.take();
        self.stream = None;
        if let Some(meta) = self.current_meta.take() {
            let draft = model_failure_draft(&meta, &failure, usage.clone());
            self.recorder.push_attempt(draft);
        }
        self.recorder.clear_pending();
        self.reset_round_accumulators();
        if let Some(usage) = &usage {
            self.saw_usage = true;
            add_usage(&mut self.total_usage, usage);
        }
        if self.content_committed {
            let error = failure.to_router_error();
            self.fail_with_error(error);
        } else {
            self.last_failure = Some(failure);
            self.target_index += 1;
            self.stage = Stage::StartRound;
        }
    }

    async fn begin_round(&mut self) {
        // The chain is ordered once per round (architecture §7).
        let plan = match atomic_router_routing::plan(
            self.state.catalog.as_ref(),
            Surface::Chat,
            &self.recorder.requested_model,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                self.abort_router_error(error);
                return;
            }
        };
        self.normalized["model"] = Value::String(plan.canonical_model.clone());
        let payload = match serde_json::to_vec(&self.normalized) {
            Ok(payload) => payload,
            Err(error) => {
                self.abort_router_error(internal(format!("serialize chat request: {error}")));
                return;
            }
        };
        while self.target_index < plan.targets.len() {
            if crate::past(self.total_deadline) {
                self.round_failure(AttemptFailure::Timeout {
                    deadline: "total_ms",
                });
                return;
            }
            let target = plan.targets[self.target_index].clone();
            let meta = match model_meta(&self.state, &target, &self.recorder.tracker) {
                Ok(meta) => meta,
                Err(error) => {
                    self.abort_router_error(error);
                    return;
                }
            };
            self.recorder.set_pending_model(meta.clone());
            let deadline = model_attempt_deadline(
                self.timeouts.first_event,
                opt_ms(self.state.config.nonstream_ms),
                &target,
                true,
            );
            let started = tokio::time::Instant::now();
            let outcome = invoke_model(
                &self.state,
                &target,
                &meta,
                &payload,
                deadline,
                self.total_deadline,
                true,
                "first_event_ms",
            )
            .await;
            match outcome {
                Err(error) => {
                    self.recorder.clear_pending();
                    self.abort_router_error(error);
                    return;
                }
                Ok(ModelInvoke::Failed { failure, draft }) => {
                    self.recorder.clear_pending();
                    self.recorder.push_attempt(draft);
                    self.last_failure = Some(failure);
                    self.target_index += 1;
                }
                Ok(ModelInvoke::TimedOutTotal { failure, draft }) => {
                    self.recorder.clear_pending();
                    self.recorder.push_attempt(draft);
                    self.last_failure = Some(failure.clone());
                    self.round_failure(failure);
                    return;
                }
                Ok(ModelInvoke::Stream { stream }) => {
                    self.stream = Some(stream);
                    self.current_meta = Some(meta);
                    self.attempt_deadline_at = deadline.map(|deadline| started + deadline);
                    self.first_item = true;
                    self.stage = Stage::Read;
                    return;
                }
                Ok(ModelInvoke::Complete { .. }) => unreachable!("stream expected"),
            }
        }
        let failure = self.last_failure.take().unwrap_or(AttemptFailure::Timeout {
            deadline: "total_ms",
        });
        self.round_failure(failure);
    }

    async fn read_event(&mut self) {
        let Some(mut stream) = self.stream.take() else {
            self.stage = Stage::StartRound;
            return;
        };
        let next = if self.first_item {
            self.first_item = false;
            stream.next_item().await
        } else {
            let (deadline, deadline_name) = if self.content_committed {
                let idle_at = self
                    .timeouts
                    .idle
                    .and_then(|idle| self.idle_reset_at.map(|at| at + idle));
                crate::earlier(idle_at, "idle_ms", self.total_deadline, "total_ms")
            } else {
                crate::earlier(
                    self.attempt_deadline_at,
                    "first_event_ms",
                    self.total_deadline,
                    "total_ms",
                )
            };
            match crate::timeout_opt(deadline, stream.next_item()).await {
                Ok(result) => result,
                Err(()) => {
                    self.round_attempt_failure(AttemptFailure::Timeout {
                        deadline: deadline_name,
                    });
                    return;
                }
            }
        };
        let bytes = match next {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.round_attempt_failure(AttemptFailure::Protocol(
                    "chat event stream ended before finish".to_string(),
                ));
                return;
            }
            Err(host_error) => {
                let deadline_name = if self.content_committed {
                    "idle_ms"
                } else {
                    "first_event_ms"
                };
                let failure = match self.current_meta.as_ref() {
                    Some(meta) => attempts::classify_host_error_with_deadline(
                        &meta.plugin_id,
                        host_error,
                        deadline_name,
                    ),
                    None => AttemptFailure::Protocol(host_error.to_string()),
                };
                self.round_attempt_failure(failure);
                return;
            }
        };
        self.stream = Some(stream);
        match parse_chat_event(&bytes) {
            Ok(event) => self.handle_event(event),
            Err(error) => self.round_attempt_failure(AttemptFailure::Protocol(error.message)),
        }
    }

    fn handle_event(&mut self, event: Value) {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match kind.as_str() {
            "start" => {}
            "text_delta" => {
                if let Some(text) = event.get("text").and_then(Value::as_str) {
                    self.round_text.push_str(text);
                }
                let frames = self.encoder.push(&event);
                self.push_frames(frames);
            }
            "reasoning_delta" => {
                let frames = self.encoder.push(&event);
                self.push_frames(frames);
            }
            "tool_call_start" | "tool_call_delta" => {
                self.collector.push_event(&event);
                self.held_tool_events.push(event);
            }
            "usage" => {
                let usage = Usage::from_json(&event);
                self.recorder.set_pending_usage(&usage);
                self.round_usage = Some(usage);
            }
            "finish" => self.handle_finish(&event),
            _ => {}
        }
    }

    fn handle_finish(&mut self, event: &Value) {
        let error_obj = event.get("error").filter(|error| !error.is_null());
        let reason = event
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("stop");
        let error = (error_obj.is_some() || reason == "error").then(|| match error_obj {
            Some(error) => (
                error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_string(),
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("provider stream error")
                    .to_string(),
            ),
            None => ("error".to_string(), "provider stream failed".to_string()),
        });
        if let Some((code, message)) = error {
            if !self.content_committed {
                // Nothing real reached the client yet (keepalives are not content): a
                // provider error event is a pre-commit failure, so discard the attempt and
                // fail over (D56, D188, D248).
                let provider = self
                    .current_meta
                    .as_ref()
                    .map(|meta| meta.plugin_id.clone());
                self.round_attempt_failure(AttemptFailure::ProviderEvent {
                    code,
                    message,
                    provider,
                });
                return;
            }
            self.stream = None;
            let meta = self.current_meta.take();
            self.recorder.clear_pending();
            let round_usage = self.round_usage.take();
            if let Some(usage) = &round_usage {
                self.saw_usage = true;
                add_usage(&mut self.total_usage, usage);
            }
            if let Some(meta) = &meta {
                self.recorder.push_attempt(model_error_draft(
                    meta,
                    round_usage,
                    code.clone(),
                    message.clone(),
                ));
            }
            let frames = self.encoder.push(event);
            self.push_frames(frames);
            self.recorder
                .finish(RequestStatus::Error, Some(200), Some(code), Some(message));
            self.finished = true;
            return;
        }
        self.stream = None;
        let meta = self.current_meta.take();
        self.recorder.clear_pending();
        let round_usage = self.round_usage.take();
        if let Some(usage) = &round_usage {
            self.saw_usage = true;
            add_usage(&mut self.total_usage, usage);
        }
        if let Some(meta) = &meta {
            self.recorder
                .push_attempt(model_ok_draft(meta, round_usage));
        }

        let calls = self.collector.calls();
        let can_resolve = !calls.is_empty()
            && (self.recorder.tool_rounds.max(0) as usize) < self.state.config.tool_rounds;
        if can_resolve {
            let mut entries = Vec::with_capacity(calls.len());
            let mut resolved = true;
            for call in &calls {
                if self.client_tools.contains(&call.name) {
                    resolved = false;
                    break;
                }
                match self.state.catalog.tool_entry_by_mcp_name(&call.name) {
                    Ok(Some(entry)) => entries.push(entry),
                    Ok(None) => {
                        resolved = false;
                        break;
                    }
                    Err(error) => {
                        self.abort_router_error(error);
                        return;
                    }
                }
            }
            if resolved {
                self.pending_tools = Some(PendingTools {
                    calls,
                    entries,
                    text: std::mem::take(&mut self.round_text),
                });
                self.collector = ToolCallCollector::new();
                self.held_tool_events.clear();
                self.stage = Stage::RunTools;
                return;
            }
        }

        // Final round: emit held tool-call events, the summed usage and the round finish.
        for held in std::mem::take(&mut self.held_tool_events) {
            let frames = self.encoder.push(&held);
            self.push_frames(frames);
        }
        if self.saw_usage {
            let usage_event = usage_event(&self.total_usage);
            let frames = self.encoder.push(&usage_event);
            self.push_frames(frames);
        }
        let frames = self.encoder.push(event);
        self.push_frames(frames);
        self.recorder
            .finish(RequestStatus::Ok, Some(200), None, None);
        self.finished = true;
    }

    async fn run_tools(&mut self) {
        let Some(pending) = self.pending_tools.take() else {
            self.stage = Stage::StartRound;
            return;
        };
        let PendingTools {
            calls,
            entries,
            text,
        } = pending;
        let assistant = assistant_message(
            if text.is_empty() {
                None
            } else {
                Some(text.as_str())
            },
            &calls,
        );
        let mut tool_messages = Vec::new();
        for (call, entry) in calls.iter().zip(entries.iter()) {
            if crate::past(self.total_deadline) {
                self.abort_router_error(total_timeout_error());
                return;
            }
            let attempt_index = self
                .recorder
                .set_pending_tool(entry, now_ms(), Instant::now());
            let outcome = match run_tool(
                &self.state,
                entry,
                call,
                self.total_deadline,
                attempt_index,
                &self.recorder.tracker,
            )
            .await
            {
                Ok(outcome) => {
                    self.recorder.clear_pending();
                    outcome
                }
                Err(error) => {
                    self.recorder.clear_pending();
                    self.abort_router_error(error);
                    return;
                }
            };
            match outcome {
                ToolInvoke::TotalTimeout { failure, draft } => {
                    self.recorder.push_attempt(draft);
                    self.abort_router_error(failure.to_router_error());
                    return;
                }
                ToolInvoke::Done(run) => {
                    self.recorder.push_attempt(run.draft);
                    self.recorder.set_media_output(run.media_output);
                    tool_messages.push(tool_result_message(&call.id, run.content, run.is_error));
                }
            }
        }
        if let Some(messages) = self
            .normalized
            .get_mut("messages")
            .and_then(Value::as_array_mut)
        {
            messages.push(assistant);
            messages.extend(tool_messages);
        }
        self.recorder.tool_rounds += 1;
        self.reset_round_accumulators();
        self.target_index = 0;
        self.last_failure = None;
        // Tool time is governed by the tool deadline, not `idle_ms` (D248).
        if self.content_committed {
            self.idle_reset_at = Some(tokio::time::Instant::now());
        }
        self.stage = Stage::StartRound;
    }
}

async fn run_stream(
    state: std::sync::Arc<IngressState>,
    request_id: String,
    wire_format: WireFormat,
    prepared: Prepared,
    started_at: i64,
    total_deadline: Option<tokio::time::Instant>,
    timeouts: RequestTimeouts,
) -> Result<Response, RouterError> {
    let Prepared {
        model,
        extensions,
        normalized,
        client_tools,
        canonical_model,
        prompt_breakdown,
        ..
    } = prepared;
    let session = ChatSession::new(
        state,
        request_id.clone(),
        wire_format,
        model,
        canonical_model,
        extensions,
        normalized,
        client_tools,
        started_at,
        total_deadline,
        prompt_breakdown,
        timeouts,
    );
    // Headers go out immediately (D248): the session task drives the attempt loop and
    // the body stream interleaves keepalive frames.
    let (tx, rx) = tokio::sync::mpsc::channel::<Option<Bytes>>(16);
    tokio::spawn(async move {
        let mut session = session;
        loop {
            tokio::select! {
                biased;
                _ = tx.closed() => break,
                frame = session.next_frame() => match frame {
                    Some(bytes) => {
                        if tx.send(Some(bytes)).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        let _ = tx.send(None).await;
                        break;
                    }
                }
            }
        }
    });
    let keepalive = timeouts.keepalive;
    let keepalive_bytes: &'static [u8] = keepalive_frame(wire_format);
    let body_stream = futures_util::stream::unfold(rx, move |mut rx| async move {
        match keepalive {
            Some(interval) => {
                let next = tokio::time::Instant::now() + interval;
                tokio::select! {
                    biased;
                    item = rx.recv() => match item {
                        Some(Some(bytes)) => Some((
                            Ok::<Bytes, std::io::Error>(bytes),
                            rx,
                        )),
                        _ => None,
                    },
                    _ = tokio::time::sleep_until(next) => Some((
                        Ok::<Bytes, std::io::Error>(Bytes::from_static(keepalive_bytes)),
                        rx,
                    )),
                }
            }
            None => match rx.recv().await {
                Some(Some(bytes)) => Some((Ok::<Bytes, std::io::Error>(bytes), rx)),
                _ => None,
            },
        }
    });
    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(body_stream))
        .map_err(|error| internal(format!("build stream response: {error}")))?;
    Ok(errors::with_request_id(response, &request_id))
}

#[cfg(test)]
mod timeout_header_tests {
    use super::*;
    use axum::http::HeaderMap;

    fn config() -> crate::IngressConfig {
        crate::IngressConfig {
            body_limit_bytes: 1024,
            first_event_ms: 500,
            idle_ms: 1000,
            nonstream_ms: 0,
            total_ms: 2000,
            keepalive_ms: 15000,
            tool_run_ms: 0,
            media_ms: 0,
            decision_ms: 0,
            audio_ms: 0,
            embedding_ms: 0,
            realtime_idle_s: 0,
            realtime_max_s: 0,
            allow_request_override: true,
            max_realtime_sessions: 1,
            tool_rounds: 0,
            refresh_min_interval_ms: 0,
            system_prompt: None,
            tools_merge: atomic_router_translation::CatalogToolMode::Off,
            tools_merge_max: 0,
            budget_usd: 0.0,
            budget_period: String::new(),
            data_tokens: Vec::new(),
            allowed_origins: Vec::new(),
            rate_limit_rpm: 0,
        }
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        map
    }

    #[test]
    fn headers_clamp_to_config_and_zero_disables() {
        let cfg = config();
        let t = request_timeouts(
            &cfg,
            &headers(&[
                ("x-atomic-router-first-event-ms", "999999999999"),
                ("x-atomic-router-idle-ms", "50"),
                ("x-atomic-router-keepalive-ms", "10"),
            ]),
        );
        assert_eq!(t.first_event, Some(Duration::from_millis(500)));
        assert_eq!(t.idle, Some(Duration::from_millis(50)));
        assert_eq!(t.keepalive, Some(Duration::from_millis(1000)));
        let deadline = total_deadline(
            &cfg,
            &headers(&[("x-atomic-router-timeout-ms", "999999999999")]),
        );
        let now = tokio::time::Instant::now();
        assert!(deadline.unwrap() <= now + Duration::from_millis(2000));

        // 0 disables for the request for all four headers.
        let t = request_timeouts(
            &cfg,
            &headers(&[
                ("x-atomic-router-first-event-ms", "0"),
                ("x-atomic-router-idle-ms", "0"),
                ("x-atomic-router-keepalive-ms", "0"),
            ]),
        );
        assert!(t.first_event.is_none());
        assert!(t.idle.is_none());
        assert!(t.keepalive.is_none());
        assert!(total_deadline(&cfg, &headers(&[("x-atomic-router-timeout-ms", "0")])).is_none());
    }

    #[test]
    fn header_can_lower_but_not_raise_the_config_maximum() {
        let cfg = config();
        let t = request_timeouts(
            &cfg,
            &headers(&[
                ("x-atomic-router-first-event-ms", "10"),
                ("x-atomic-router-idle-ms", "10"),
            ]),
        );
        assert_eq!(t.first_event, Some(Duration::from_millis(10)));
        assert_eq!(t.idle, Some(Duration::from_millis(10)));
    }
}

#[cfg(test)]
mod merge_cap_tests {
    use super::*;

    #[test]
    fn chat_merge_cap_is_32_with_5000_entries() {
        let mcp_names: Vec<String> = (0..5000)
            .map(|index| format!("local_big_tool{index:05}"))
            .collect();
        let local_names: Vec<String> = (0..5000)
            .map(|index| format!("synthetic_entry_{index:05}"))
            .collect();
        let refs: Vec<atomic_router_translation::CatalogToolRef<'_>> = (0..5000)
            .map(|index| atomic_router_translation::CatalogToolRef {
                mcp_name: &mcp_names[index],
                local_name: &local_names[index],
                description: "synthetic entry",
                tags: &[],
            })
            .collect();
        let request = serde_json::json!({
            "messages": [{"role": "user", "content": "synthetic entry"}]
        });
        // The default `merge_max` is 32: `all` and `matching` both select at most 32.
        for mode in [
            atomic_router_translation::CatalogToolMode::All,
            atomic_router_translation::CatalogToolMode::Matching,
        ] {
            let selected =
                select_catalog_tool_indices(&request, &refs, mode, "synthetic entry", 32);
            assert_eq!(selected.len(), 32, "mode {mode:?}");
            assert_eq!(selected[0], 0);
            let mut sorted = selected.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, selected, "selected indices stay in mcp_name order");
        }
    }
}
