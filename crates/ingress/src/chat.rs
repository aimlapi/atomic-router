//! `POST /v1/chat/completions` (P2: OpenAI Chat Completions, streaming and non-streaming):
//! decode → catalog tool merge → plan (+ one lazy refresh) → attempt loop with commit
//! point (D56, D81, D82) → SSE or JSON response → request + attempt records (D68, D105).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_provider_host::{CallOutcome, HostInvocation, InvokeStream};
use atomic_router_routing::Target;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, RequestDraft, Usage};
use atomic_router_translation::{CatalogTool, ChatStreamEncoder, merge_catalog_tools};
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde_json::Value;

use crate::attempts::{self, AttemptFailure};
use crate::{IngressState, errors, now_ms, routes};

/// The streaming chat handler entry point: maps early errors to the OpenAI envelope.
pub(crate) async fn handle(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
) -> Response {
    let total_deadline = tokio::time::Instant::now() + Duration::from_millis(state.config.total_ms);
    match run(state.clone(), request_id.clone(), request, total_deadline).await {
        Ok(response) => response,
        Err(error) => errors::error_response(&error, &request_id),
    }
}

fn elapsed_ms(started: Instant) -> i64 {
    started.elapsed().as_millis() as i64
}

/// The `total_ms` expiry outcome before commit (D81, D105).
fn total_timeout_error() -> RouterError {
    AttemptFailure::Timeout {
        deadline: "total_ms",
    }
    .to_router_error()
}

/// One attempt in progress after commit.
struct CurrentAttempt {
    plugin_id: String,
    declared_name: String,
    started_at: i64,
    started: Instant,
    usage: Option<Usage>,
    price: Option<Price>,
}

async fn run(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
    total_deadline: tokio::time::Instant,
) -> Result<Response, RouterError> {
    let started_at = now_ms();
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
    let raw_body = match tokio::time::timeout_at(
        total_deadline,
        routes::read_body(request, state.config.body_limit_bytes),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => return Err(total_timeout_error()),
    };
    let body: Value = serde_json::from_slice(&raw_body).map_err(|error| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            format!("body is not valid JSON: {error}"),
        )
    })?;
    let decoded = atomic_router_translation::decode_chat_request(WireFormat::OpenaiChat, &body)?;
    let mut normalized = decoded.normalized;
    let catalog_tools: Vec<CatalogTool> = state
        .catalog
        .tools_for_merge()?
        .into_iter()
        .map(|tool| CatalogTool {
            mcp_name: tool.mcp_name,
            description: tool.description,
            input_schema: tool.input_schema,
        })
        .collect();
    merge_catalog_tools(&mut normalized, &catalog_tools);

    // Plan: alias → canonical chain; on an unknown model run one lazy refresh and retry
    // (D77, D99).
    let plan =
        match atomic_router_routing::plan(state.catalog.as_ref(), Surface::Chat, &decoded.model) {
            Ok(plan) => plan,
            Err(error) if error.kind == ErrorKind::UnknownModel => {
                let refreshed = tokio::time::timeout_at(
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
                    Err(_) => return Err(total_timeout_error()),
                }
                atomic_router_routing::plan(state.catalog.as_ref(), Surface::Chat, &decoded.model)?
            }
            Err(error) => return Err(error),
        };
    normalized["model"] = Value::String(plan.canonical_model.clone());
    let payload = serde_json::to_vec(&normalized).map_err(|error| {
        RouterError::new(
            ErrorKind::Internal,
            format!("serialize chat request: {error}"),
        )
    })?;

    let mut drafts: Vec<AttemptDraft> = Vec::new();
    let mut last_failure: Option<AttemptFailure> = None;
    let mut complete: Option<Value> = None;
    let mut committed: Option<StreamingState> = None;

    for target in &plan.targets {
        if tokio::time::Instant::now() >= total_deadline {
            last_failure = Some(AttemptFailure::Timeout {
                deadline: "total_ms",
            });
            break;
        }
        let attempt_started_at = now_ms();
        let attempt_start = Instant::now();
        let slug = naming::slug(&target.plugin_key);
        let module_path = state
            .managed_dir
            .join("plugins")
            .join(&slug)
            .join("module.wasm");
        let wasm = match std::fs::read(&module_path) {
            Ok(wasm) => wasm,
            Err(error) => {
                let failure =
                    AttemptFailure::Protocol(format!("read {}: {error}", module_path.display()));
                drafts.push(failure_draft(
                    target,
                    attempt_started_at,
                    attempt_start,
                    &failure,
                    None,
                ));
                last_failure = Some(failure);
                continue;
            }
        };
        let hosts = state
            .catalog
            .plugin_hosts(&target.plugin_key)?
            .unwrap_or_default();
        let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
        let price =
            state
                .catalog
                .model_price(&target.plugin_key, Surface::Chat, &target.declared_name)?;
        let invocation = HostInvocation {
            surface: Surface::Chat,
            model: Some(target.declared_name.clone()),
            entry: None,
            payload: payload.clone(),
        };
        let attempt_deadline = Duration::from_millis(state.config.first_event_ms);
        let outcome = tokio::time::timeout_at(
            total_deadline,
            state.host.invoke(
                &target.plugin_key,
                &wasm,
                &data_dir,
                &hosts,
                &invocation,
                attempt_deadline,
            ),
        )
        .await;
        match outcome {
            Err(_elapsed) => {
                // `total_ms` expired while the attempt was running (D81).
                let failure = AttemptFailure::Timeout {
                    deadline: "total_ms",
                };
                drafts.push(failure_draft(
                    target,
                    attempt_started_at,
                    attempt_start,
                    &failure,
                    price,
                ));
                last_failure = Some(failure);
                break;
            }
            Ok(Err(host_error)) => {
                let failure = attempts::classify_host_error(&target.plugin_id, host_error);
                drafts.push(failure_draft(
                    target,
                    attempt_started_at,
                    attempt_start,
                    &failure,
                    price,
                ));
                last_failure = Some(failure);
            }
            Ok(Ok(CallOutcome::Complete(bytes))) => {
                if decoded.stream {
                    let failure = AttemptFailure::Protocol(
                        "module returned a complete response for a streaming request".to_string(),
                    );
                    drafts.push(failure_draft(
                        target,
                        attempt_started_at,
                        attempt_start,
                        &failure,
                        price,
                    ));
                    last_failure = Some(failure);
                    continue;
                }
                match atomic_router_translation::decode_chat_response(&bytes) {
                    Err(error) => {
                        let failure = AttemptFailure::Protocol(error.message);
                        drafts.push(failure_draft(
                            target,
                            attempt_started_at,
                            attempt_start,
                            &failure,
                            price,
                        ));
                        last_failure = Some(failure);
                    }
                    Ok(response) => {
                        let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
                        drafts.push(AttemptDraft {
                            kind: AttemptKind::Model,
                            plugin_id: Some(target.plugin_id.clone()),
                            provider_model: Some(target.declared_name.clone()),
                            entry: None,
                            status: AttemptStatus::Ok,
                            http_status: None,
                            latency_ms: elapsed_ms(attempt_start),
                            usage: Some(usage),
                            price,
                            error_code: None,
                            error_message: None,
                            started_at: attempt_started_at,
                        });
                        complete = Some(response);
                        break;
                    }
                }
            }
            Ok(Ok(CallOutcome::Stream(mut stream))) => {
                if !decoded.stream {
                    let failure = AttemptFailure::Protocol(
                        "module returned a stream for a non-streaming request".to_string(),
                    );
                    drafts.push(failure_draft(
                        target,
                        attempt_started_at,
                        attempt_start,
                        &failure,
                        price,
                    ));
                    last_failure = Some(failure);
                    continue;
                }
                // The first event was peeked inside `first_event_ms` by `invoke`.
                let mut encoder = ChatStreamEncoder::new(
                    WireFormat::OpenaiChat,
                    &plan.canonical_model,
                    decoded.extensions.clone(),
                );
                let mut usage: Option<Usage> = None;
                let mut finish_event: Option<Value> = None;
                let mut frames: Vec<u8> = Vec::new();
                let mut failure: Option<AttemptFailure> = None;
                let attempt_deadline_at = tokio::time::Instant::now() + attempt_deadline;
                let mut first_item = true;
                loop {
                    let next = if first_item {
                        first_item = false;
                        stream.next_item().await
                    } else {
                        match tokio::time::timeout_at(
                            total_deadline.min(attempt_deadline_at),
                            stream.next_item(),
                        )
                        .await
                        {
                            Ok(result) => result,
                            Err(_) => {
                                let deadline = if attempt_deadline_at <= total_deadline {
                                    "first_event_ms"
                                } else {
                                    "total_ms"
                                };
                                failure = Some(AttemptFailure::Timeout { deadline });
                                break;
                            }
                        }
                    };
                    let bytes = match next {
                        Ok(Some(bytes)) => bytes,
                        Ok(None) => {
                            failure = Some(AttemptFailure::Protocol(
                                "empty chat event stream".to_string(),
                            ));
                            break;
                        }
                        Err(host_error) => {
                            failure =
                                Some(attempts::classify_host_error(&target.plugin_id, host_error));
                            break;
                        }
                    };
                    let event = match atomic_router_translation::parse_chat_event(&bytes) {
                        Ok(event) => event,
                        Err(error) => {
                            failure = Some(AttemptFailure::Protocol(error.message));
                            break;
                        }
                    };
                    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "usage" {
                        usage = Some(Usage::from_json(&event));
                    }
                    frames = encoder.push(&event);
                    if kind == "finish" {
                        finish_event = Some(event);
                    }
                    // Commit point = first response event written (D56): zero-frame events
                    // (`start`, `usage`) keep the attempt uncommitted until a frame exists.
                    if !frames.is_empty() || finish_event.is_some() {
                        break;
                    }
                }
                if let Some(failure) = failure {
                    drafts.push(failure_draft(
                        target,
                        attempt_started_at,
                        attempt_start,
                        &failure,
                        price,
                    ));
                    last_failure = Some(failure);
                    continue;
                }
                let mut streaming = StreamingState {
                    state: state.clone(),
                    request_id: request_id.clone(),
                    requested_model: decoded.model.clone(),
                    started_at,
                    total_deadline,
                    idle_ms: state.config.idle_ms,
                    stream,
                    encoder,
                    frames: VecDeque::new(),
                    drafts: std::mem::take(&mut drafts),
                    current: CurrentAttempt {
                        plugin_id: target.plugin_id.clone(),
                        declared_name: target.declared_name.clone(),
                        started_at: attempt_started_at,
                        started: attempt_start,
                        usage,
                        price,
                    },
                    finished: false,
                };
                if !frames.is_empty() {
                    streaming.frames.push_back(Bytes::from(frames));
                }
                if let Some(event) = finish_event {
                    streaming.finish_from_finish_event(&event);
                }
                committed = Some(streaming);
                break;
            }
            Ok(Ok(CallOutcome::Session(_))) => {
                let failure =
                    AttemptFailure::Protocol("chat invoke returned a realtime session".to_string());
                drafts.push(failure_draft(
                    target,
                    attempt_started_at,
                    attempt_start,
                    &failure,
                    price,
                ));
                last_failure = Some(failure);
            }
        }
    }

    if let Some(response) = complete {
        let body = atomic_router_translation::encode_chat_response(
            WireFormat::OpenaiChat,
            &plan.canonical_model,
            &response,
            &decoded.extensions,
        )?;
        let draft = RequestDraft {
            id: request_id.clone(),
            started_at,
            finished_at: now_ms(),
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some(decoded.model.clone()),
            status: RequestStatus::Ok,
            http_status: Some(200),
            error_code: None,
            error_message: None,
            tool_rounds: 0,
            attempts: drafts,
        };
        state.telemetry.record(&draft);
        return Ok(errors::json_ok(body, &request_id));
    }

    if let Some(streaming) = committed {
        let body_stream = futures_util::stream::unfold(streaming, |mut state| async move {
            loop {
                if let Some(chunk) = state.frames.pop_front() {
                    return Some((Ok::<Bytes, std::io::Error>(chunk), state));
                }
                if state.finished {
                    return None;
                }
                state.step().await;
            }
        });
        let response = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from_stream(body_stream))
            .map_err(|error| {
                RouterError::new(
                    ErrorKind::Internal,
                    format!("build stream response: {error}"),
                )
            })?;
        return Ok(errors::with_request_id(response, &request_id));
    }

    // Chain exhausted before commit: last failure wins (D81).
    let failure = last_failure.unwrap_or(AttemptFailure::Timeout {
        deadline: "total_ms",
    });
    let error = failure.to_router_error();
    if !drafts.is_empty() {
        let draft = RequestDraft {
            id: request_id.clone(),
            started_at,
            finished_at: now_ms(),
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some(decoded.model.clone()),
            status: RequestStatus::Error,
            http_status: Some(error.status as i64),
            error_code: Some(error.code.clone()),
            error_message: Some(error.message.clone()),
            tool_rounds: 0,
            attempts: drafts,
        };
        state.telemetry.record(&draft);
    }
    Err(error)
}

fn failure_draft(
    target: &Target,
    started_at: i64,
    started: Instant,
    failure: &AttemptFailure,
    price: Option<Price>,
) -> AttemptDraft {
    AttemptDraft {
        kind: AttemptKind::Model,
        plugin_id: Some(target.plugin_id.clone()),
        provider_model: Some(target.declared_name.clone()),
        entry: None,
        status: failure.status(),
        http_status: failure.http_status(),
        latency_ms: elapsed_ms(started),
        usage: None,
        price,
        error_code: Some(failure.error_code()),
        error_message: Some(failure.error_message()),
        started_at,
    }
}

/// The committed-stream body state: reads further normalized events under `idle_ms` and
/// the remaining `total_ms`, encodes SSE frames, and records the request when it ends or
/// is dropped by a client disconnect (status cancelled, 499).
struct StreamingState {
    state: Arc<IngressState>,
    request_id: String,
    requested_model: String,
    started_at: i64,
    total_deadline: tokio::time::Instant,
    idle_ms: u64,
    stream: InvokeStream,
    encoder: ChatStreamEncoder,
    frames: VecDeque<Bytes>,
    drafts: Vec<AttemptDraft>,
    current: CurrentAttempt,
    finished: bool,
}

/// Terminal outcome of a committed stream.
struct Outcome {
    status: RequestStatus,
    http_status: Option<i64>,
    error_code: Option<String>,
    error_message: Option<String>,
    attempt_status: AttemptStatus,
    attempt_code: Option<String>,
    attempt_message: Option<String>,
}

impl Outcome {
    fn ok() -> Self {
        Self {
            status: RequestStatus::Ok,
            http_status: Some(200),
            error_code: None,
            error_message: None,
            attempt_status: AttemptStatus::Ok,
            attempt_code: None,
            attempt_message: None,
        }
    }

    fn failed(attempt_status: AttemptStatus, code: String, message: String) -> Self {
        Self {
            status: RequestStatus::Error,
            http_status: Some(200),
            error_code: Some(code.clone()),
            error_message: Some(message.clone()),
            attempt_status,
            attempt_code: Some(code),
            attempt_message: Some(message),
        }
    }
}

impl StreamingState {
    fn record(&mut self, outcome: Outcome) {
        if self.finished {
            return;
        }
        let mut attempts = std::mem::take(&mut self.drafts);
        attempts.push(AttemptDraft {
            kind: AttemptKind::Model,
            plugin_id: Some(self.current.plugin_id.clone()),
            provider_model: Some(self.current.declared_name.clone()),
            entry: None,
            status: outcome.attempt_status,
            http_status: None,
            latency_ms: elapsed_ms(self.current.started),
            usage: self.current.usage.clone(),
            price: self.current.price.clone(),
            error_code: outcome.attempt_code,
            error_message: outcome.attempt_message,
            started_at: self.current.started_at,
        });
        let draft = RequestDraft {
            id: self.request_id.clone(),
            started_at: self.started_at,
            finished_at: now_ms(),
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some(self.requested_model.clone()),
            status: outcome.status,
            http_status: outcome.http_status,
            error_code: outcome.error_code,
            error_message: outcome.error_message,
            tool_rounds: 0,
            attempts,
        };
        self.state.telemetry.record(&draft);
        self.finished = true;
    }

    fn finish_from_finish_event(&mut self, event: &Value) {
        let reason = event
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("stop");
        if let Some(error) = event.get("error").filter(|error| !error.is_null()) {
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_string();
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("provider stream error")
                .to_string();
            self.record(Outcome::failed(AttemptStatus::Error, code, message));
        } else if reason == "error" {
            self.record(Outcome::failed(
                AttemptStatus::Error,
                "error".to_string(),
                "provider stream failed".to_string(),
            ));
        } else {
            self.record(Outcome::ok());
        }
    }

    fn push_error_frame(&mut self, code: &str, message: &str) {
        let frame = self.encoder.error_frame(code, message);
        self.frames.push_back(Bytes::from(frame));
    }

    async fn step(&mut self) {
        let idle_deadline = tokio::time::Instant::now() + Duration::from_millis(self.idle_ms);
        let (deadline, deadline_name) = if self.total_deadline <= idle_deadline {
            (self.total_deadline, "total_ms")
        } else {
            (idle_deadline, "idle_ms")
        };
        match tokio::time::timeout_at(deadline, self.stream.next_item()).await {
            Err(_) => {
                let message = format!("stream timed out (deadline: {deadline_name})");
                self.push_error_frame("timeout", &message);
                self.record(Outcome::failed(
                    AttemptStatus::Timeout,
                    "timeout".to_string(),
                    message,
                ));
            }
            Ok(Err(host_error)) => {
                let failure = attempts::classify_host_error(&self.current.plugin_id, host_error);
                let error = failure.to_router_error();
                self.push_error_frame(&error.code, &error.message);
                self.record(Outcome::failed(
                    failure.status(),
                    failure.error_code(),
                    failure.error_message(),
                ));
            }
            Ok(Ok(None)) => {
                let message = "chat event stream ended before finish".to_string();
                self.push_error_frame("chain_exhausted", &message);
                self.record(Outcome::failed(
                    AttemptStatus::Error,
                    "chain_exhausted".to_string(),
                    message,
                ));
            }
            Ok(Ok(Some(bytes))) => match atomic_router_translation::parse_chat_event(&bytes) {
                Err(error) => {
                    self.push_error_frame(&error.code, &error.message);
                    self.record(Outcome::failed(
                        AttemptStatus::Error,
                        error.code,
                        error.message,
                    ));
                }
                Ok(event) => {
                    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "usage" {
                        self.current.usage = Some(Usage::from_json(&event));
                    }
                    let frames = self.encoder.push(&event);
                    if !frames.is_empty() {
                        self.frames.push_back(Bytes::from(frames));
                    }
                    if kind == "finish" {
                        self.finish_from_finish_event(&event);
                    }
                }
            },
        }
    }
}

impl Drop for StreamingState {
    fn drop(&mut self) {
        if !self.finished {
            self.record(Outcome {
                status: RequestStatus::Cancelled,
                http_status: Some(499),
                error_code: Some("cancelled".to_string()),
                error_message: Some("client disconnected".to_string()),
                attempt_status: AttemptStatus::Cancelled,
                attempt_code: Some("cancelled".to_string()),
                attempt_message: Some("client disconnected".to_string()),
            });
        }
    }
}
