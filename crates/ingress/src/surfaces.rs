//! Complete-only standardized surfaces: `/v1/decisions`, `/v1/embeddings`,
//! `/v1/audio/speech` (TTS) and `/v1/audio/transcriptions` (STT, multipart).
//! Flow: decode → plan (+ one lazy refresh on a miss) → attempt loop with the surface
//! deadline (`decision_ms` / `audio_ms` / `embedding_ms`) and `total_ms` → encode →
//! request + attempt records (D56, D81, D82, D85, D92, D105).

use std::sync::Arc;
use std::time::{Duration, Instant};

use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_provider_host::{CallOutcome, HostError, HostInvocation};
use atomic_router_routing::Target;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, RequestDraft, Usage};
use atomic_router_translation::{
    DecodedAudioTtsResponse, Extensions, decode_audio_stt_response, decode_audio_tts_request,
    decode_audio_tts_response, decode_decision_request, decode_decision_response,
    decode_embedding_request, decode_embedding_response, encode_audio_stt_request,
    encode_audio_stt_response, encode_decision_response, encode_embedding_response,
};
use axum::body::Body;
use axum::extract::{FromRequest, Multipart, Request};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::attempts::{self, AttemptFailure};
use crate::{IngressState, errors, now_ms, opt_ms, routes};

/// Per-surface record and deadline constants (data-shapes §2, §5, §8).
#[derive(Clone, Copy)]
struct SurfaceProps {
    request_kind: RequestKind,
    wire_format: WireFormat,
    deadline_key: &'static str,
    deadline_ms: u64,
}

fn props(state: &IngressState, surface: Surface) -> SurfaceProps {
    match surface {
        Surface::Decision => SurfaceProps {
            request_kind: RequestKind::Decision,
            wire_format: WireFormat::Decisions,
            deadline_key: "decision_ms",
            deadline_ms: state.config.decision_ms,
        },
        Surface::Embedding => SurfaceProps {
            request_kind: RequestKind::Embedding,
            wire_format: WireFormat::OpenaiEmbeddings,
            deadline_key: "embedding_ms",
            deadline_ms: state.config.embedding_ms,
        },
        Surface::AudioTts => SurfaceProps {
            request_kind: RequestKind::AudioTts,
            wire_format: WireFormat::OpenaiAudio,
            deadline_key: "audio_ms",
            deadline_ms: state.config.audio_ms,
        },
        Surface::AudioStt => SurfaceProps {
            request_kind: RequestKind::AudioStt,
            wire_format: WireFormat::OpenaiAudio,
            deadline_key: "audio_ms",
            deadline_ms: state.config.audio_ms,
        },
        other => unreachable!("surfaces::handle does not serve {other}"),
    }
}

/// Entry point for one complete-only surface request; early errors use the surface's
/// wire-format envelope (Decisions for `/v1/decisions`, OpenAI otherwise).
pub(crate) async fn handle(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
    surface: Surface,
) -> Response {
    let props = props(&state, surface);
    let started_at = now_ms();
    let total_deadline =
        opt_ms(state.config.total_ms).map(|duration| tokio::time::Instant::now() + duration);
    match run(
        state,
        request_id.clone(),
        request,
        surface,
        props,
        started_at,
        total_deadline,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => routes::wire_error_response(props.wire_format, &error, &request_id),
    }
}

fn total_timeout_error() -> RouterError {
    AttemptFailure::Timeout {
        deadline: "total_ms",
    }
    .to_router_error()
}

fn internal(message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::Internal, message)
}

/// The decoded client request: model name as sent, normalized module payload and the
/// top-level extensions to re-emit (empty for multipart STT).
struct DecodedSurface {
    model: String,
    payload: Value,
    extensions: Extensions,
}

async fn decode_request(
    state: &IngressState,
    request: Request,
    surface: Surface,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<DecodedSurface, RouterError> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if surface == Surface::AudioStt {
        if media_type != "multipart/form-data" {
            return Err(RouterError::new(
                ErrorKind::UnsupportedMediaType,
                "audio transcriptions must use Content-Type: multipart/form-data",
            ));
        }
        let (parts, body) = request.into_parts();
        let bytes = match crate::timeout_opt(
            total_deadline,
            axum::body::to_bytes(body, state.config.body_limit_bytes),
        )
        .await
        {
            Ok(result) => result.map_err(|_| {
                RouterError::new(
                    ErrorKind::PayloadTooLarge,
                    format!(
                        "request body exceeds {} bytes",
                        state.config.body_limit_bytes
                    ),
                )
            })?,
            Err(()) => return Err(total_timeout_error()),
        };
        let rebuilt = Request::from_parts(parts, Body::from(bytes));
        let parsed = crate::timeout_opt(total_deadline, async {
            let mut multipart = Multipart::from_request(rebuilt, state)
                .await
                .map_err(|error| {
                    RouterError::new(
                        ErrorKind::InvalidRequest,
                        format!("invalid multipart body: {error}"),
                    )
                })?;
            let mut model = String::new();
            let mut audio: Option<(Vec<u8>, String)> = None;
            let mut language: Option<String> = None;
            let mut prompt: Option<String> = None;
            while let Some(field) = multipart.next_field().await.map_err(|error| {
                RouterError::new(
                    ErrorKind::InvalidRequest,
                    format!("invalid multipart field: {error}"),
                )
            })? {
                let name = field.name().unwrap_or("").to_string();
                match name.as_str() {
                    "file" => {
                        let mime = field
                            .content_type()
                            .map(str::to_string)
                            .unwrap_or_else(|| "application/octet-stream".to_string());
                        let bytes = field.bytes().await.map_err(|error| {
                            RouterError::new(
                                ErrorKind::InvalidRequest,
                                format!("invalid multipart file field: {error}"),
                            )
                        })?;
                        audio = Some((bytes.to_vec(), mime));
                    }
                    "model" | "language" | "prompt" => {
                        let text = field.text().await.map_err(|error| {
                            RouterError::new(
                                ErrorKind::InvalidRequest,
                                format!("invalid multipart `{name}` field: {error}"),
                            )
                        })?;
                        match name.as_str() {
                            "model" => model = text,
                            "language" => language = (!text.is_empty()).then_some(text),
                            _ => prompt = (!text.is_empty()).then_some(text),
                        }
                    }
                    _ => {
                        let _ = field.bytes().await;
                    }
                }
            }
            Ok::<_, RouterError>((model, audio, language, prompt))
        })
        .await;
        let (model, audio, language, prompt) = match parsed {
            Ok(result) => result?,
            Err(()) => return Err(total_timeout_error()),
        };
        if model.is_empty() {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "missing or empty `model` — pick one from /v1/models",
            )
            .with_field("model"));
        }
        let Some((audio_bytes, mime)) = audio else {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "missing `file` — send a multipart form with a \"file\" part",
            )
            .with_field("file"));
        };
        return Ok(DecodedSurface {
            model,
            payload: encode_audio_stt_request(
                &audio_bytes,
                &mime,
                language.as_deref(),
                prompt.as_deref(),
            ),
            extensions: Extensions::new(),
        });
    }
    if media_type != "application/json" {
        return Err(RouterError::new(
            ErrorKind::UnsupportedMediaType,
            format!("{surface} requests must use Content-Type: application/json"),
        ));
    }
    let raw = match crate::timeout_opt(
        total_deadline,
        routes::read_body(request, state.config.body_limit_bytes),
    )
    .await
    {
        Ok(result) => result?,
        Err(()) => return Err(total_timeout_error()),
    };
    let body: Value = serde_json::from_slice(&raw).map_err(|error| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            format!("body is not valid JSON: {error}"),
        )
    })?;
    match surface {
        Surface::Decision => {
            let decoded = decode_decision_request(&body)?;
            Ok(DecodedSurface {
                model: decoded.model,
                payload: decoded.normalized,
                extensions: decoded.extensions,
            })
        }
        Surface::Embedding => {
            let decoded = decode_embedding_request(&body)?;
            Ok(DecodedSurface {
                model: decoded.model,
                payload: decoded.normalized,
                extensions: decoded.extensions,
            })
        }
        Surface::AudioTts => {
            let decoded = decode_audio_tts_request(&body)?;
            Ok(DecodedSurface {
                model: decoded.model,
                payload: decoded.normalized,
                extensions: decoded.extensions,
            })
        }
        _ => unreachable!("non-JSON surface is AudioStt"),
    }
}

async fn plan_surface(
    state: &Arc<IngressState>,
    surface: Surface,
    model: &str,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<atomic_router_routing::Plan, RouterError> {
    match atomic_router_routing::plan(state.catalog.as_ref(), surface, model) {
        Ok(plan) => Ok(plan),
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
            atomic_router_routing::plan(state.catalog.as_ref(), surface, model)
        }
        Err(error) => Err(error),
    }
}

/// Per-attempt metadata kept while an attempt is in flight (also used for a cancelled
/// record on client disconnect).
#[derive(Clone)]
struct Meta {
    attempt_index: i64,
    plugin_id: String,
    declared_name: String,
    price: Option<Price>,
    started_at: i64,
    started: Instant,
}

fn meta_for(
    state: &IngressState,
    target: &Target,
    surface: Surface,
    tracker: &attempts::CallTracker,
) -> Result<Meta, RouterError> {
    let price = state
        .catalog
        .model_price(&target.plugin_key, surface, &target.declared_name)?;
    Ok(Meta {
        attempt_index: tracker.next_attempt_index(),
        plugin_id: target.plugin_id.clone(),
        declared_name: target.declared_name.clone(),
        price,
        started_at: now_ms(),
        started: Instant::now(),
    })
}

fn attempt_draft(
    meta: &Meta,
    usage: Option<Usage>,
    status: AttemptStatus,
    http_status: Option<i64>,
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
        http_status,
        latency_ms: meta.started.elapsed().as_millis() as i64,
        usage,
        price: meta.price.clone(),
        error_code,
        error_message,
        started_at: meta.started_at,
    }
}

fn ok_draft(meta: &Meta, usage: Usage) -> AttemptDraft {
    attempt_draft(meta, Some(usage), AttemptStatus::Ok, None, None, None)
}

fn failure_draft(meta: &Meta, failure: &AttemptFailure, usage: Option<Usage>) -> AttemptDraft {
    attempt_draft(
        meta,
        usage,
        failure.status(),
        failure.http_status(),
        Some(failure.error_code()),
        Some(failure.error_message()),
    )
}

/// Request recorder with a disconnect drop guard (D68, D105): an unfinished request is
/// recorded as `cancelled` 499 with the attempts gathered so far, including the
/// in-flight attempt.
struct Recorder {
    state: Arc<IngressState>,
    tracker: attempts::CallTracker,
    request_id: String,
    requested_model: String,
    request_kind: RequestKind,
    wire_format: WireFormat,
    started_at: i64,
    drafts: Vec<AttemptDraft>,
    pending: Option<Meta>,
    finished: bool,
}

impl Recorder {
    fn new(
        state: Arc<IngressState>,
        tracker: attempts::CallTracker,
        request_id: String,
        requested_model: String,
        props: SurfaceProps,
        started_at: i64,
    ) -> Self {
        Self {
            state,
            tracker,
            request_id,
            requested_model,
            request_kind: props.request_kind,
            wire_format: props.wire_format,
            started_at,
            drafts: Vec::new(),
            pending: None,
            finished: false,
        }
    }

    fn set_pending(&mut self, meta: Meta) {
        self.pending = Some(meta);
    }

    fn clear_pending(&mut self) {
        self.pending = None;
    }

    fn push_attempt(&mut self, draft: AttemptDraft) {
        self.drafts.push(draft);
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
        if let Some(meta) = self.pending.take() {
            self.drafts.push(attempt_draft(
                &meta,
                None,
                AttemptStatus::Cancelled,
                None,
                Some("cancelled".to_string()),
                Some("client disconnected".to_string()),
            ));
        }
        self.drafts.extend(self.tracker.take_nested());
        let draft = RequestDraft {
            id: self.request_id.clone(),
            started_at: self.started_at,
            finished_at: now_ms(),
            kind: self.request_kind,
            wire_format: self.wire_format,
            model: Some(self.requested_model.clone()),
            status,
            http_status,
            error_code,
            error_message,
            tool_rounds: 0,
            prompt_breakdown: None,
            media_output: None,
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

enum SurfaceInvoke {
    Complete {
        bytes: Vec<u8>,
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

/// Invokes one target within the surface attempt deadline and `total_deadline` (D56,
/// D82); failover before commit is driven by the caller.
#[allow(clippy::too_many_arguments)]
async fn invoke_surface(
    state: &Arc<IngressState>,
    target: &Target,
    surface: Surface,
    meta: &Meta,
    payload: &[u8],
    deadline_key: &'static str,
    deadline_ms: u64,
    total_deadline: Option<tokio::time::Instant>,
    tracker: &attempts::CallTracker,
) -> Result<SurfaceInvoke, RouterError> {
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
            let draft = failure_draft(meta, &failure, None);
            return Ok(SurfaceInvoke::Failed { failure, draft });
        }
    };
    let hosts = state
        .catalog
        .plugin_hosts(&target.plugin_key)?
        .unwrap_or_default();
    let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
    let invocation = HostInvocation {
        surface,
        model: Some(target.declared_name.clone()),
        entry: None,
        payload: payload.to_vec(),
        context: tracker.context.clone(),
    };
    let attempt_deadline = match target.timeout_ms {
        Some(0) => None,
        Some(value) => Some(Duration::from_millis(
            (value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS),
        )),
        None => opt_ms(deadline_ms),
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
            let draft = failure_draft(meta, &failure, None);
            Ok(SurfaceInvoke::TimedOutTotal { failure, draft })
        }
        Ok(Err(host_error)) => {
            let failure = match host_error {
                HostError::Timeout => AttemptFailure::Timeout {
                    deadline: deadline_key,
                },
                other => attempts::classify_host_error_with_deadline(
                    &target.plugin_id,
                    other,
                    deadline_key,
                ),
            };
            let draft = failure_draft(meta, &failure, None);
            Ok(SurfaceInvoke::Failed { failure, draft })
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => Ok(SurfaceInvoke::Complete { bytes }),
        Ok(Ok(CallOutcome::Stream(_))) | Ok(Ok(CallOutcome::Session(_))) => {
            let failure = AttemptFailure::Protocol(format!(
                "{surface} invoke returned a non-complete result"
            ));
            let draft = failure_draft(meta, &failure, None);
            Ok(SurfaceInvoke::Failed { failure, draft })
        }
    }
}

enum SurfaceSuccess {
    Json(Value),
    Bytes { audio: Vec<u8>, mime: String },
}

/// Decodes the module response for `surface` and encodes the client wire response.
fn decode_success(
    surface: Surface,
    canonical_model: &str,
    extensions: &Extensions,
    bytes: &[u8],
) -> Result<(SurfaceSuccess, Usage), RouterError> {
    match surface {
        Surface::Decision => {
            let response = decode_decision_response(bytes)?;
            let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
            Ok((
                SurfaceSuccess::Json(encode_decision_response(&response, extensions)),
                usage,
            ))
        }
        Surface::Embedding => {
            let response = decode_embedding_response(bytes)?;
            let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
            Ok((
                SurfaceSuccess::Json(encode_embedding_response(
                    canonical_model,
                    &response,
                    extensions,
                )),
                usage,
            ))
        }
        Surface::AudioTts => {
            let DecodedAudioTtsResponse { audio, mime, usage } = decode_audio_tts_response(bytes)?;
            Ok((
                SurfaceSuccess::Bytes { audio, mime },
                Usage::from_json(&usage),
            ))
        }
        Surface::AudioStt => {
            let response = decode_audio_stt_response(bytes)?;
            let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
            Ok((
                SurfaceSuccess::Json(encode_audio_stt_response(&response)),
                usage,
            ))
        }
        other => unreachable!("surfaces::run does not serve {other}"),
    }
}

fn bytes_response(audio: Vec<u8>, mime: String, request_id: &str) -> Response {
    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .body(Body::from(audio))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    errors::with_request_id(response, request_id)
}

async fn run(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
    surface: Surface,
    props: SurfaceProps,
    started_at: i64,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<Response, RouterError> {
    let DecodedSurface {
        model,
        payload,
        extensions,
    } = decode_request(&state, request, surface, total_deadline).await?;
    let plan = plan_surface(&state, surface, &model, total_deadline).await?;
    let canonical_model = plan.canonical_model.clone();
    let payload_bytes = serde_json::to_vec(&payload)
        .map_err(|error| internal(format!("serialize {surface} request: {error}")))?;
    let tracker = attempts::CallTracker::new(&request_id, crate::tracker_deadline(total_deadline));
    let mut recorder = Recorder::new(
        state.clone(),
        tracker.clone(),
        request_id.clone(),
        model,
        props,
        started_at,
    );
    let mut last_failure: Option<AttemptFailure> = None;
    for target in &plan.targets {
        if crate::past(total_deadline) {
            last_failure = Some(AttemptFailure::Timeout {
                deadline: "total_ms",
            });
            break;
        }
        let meta = match meta_for(&state, target, surface, &tracker) {
            Ok(meta) => meta,
            Err(error) => {
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
        };
        recorder.set_pending(meta.clone());
        let outcome = invoke_surface(
            &state,
            target,
            surface,
            &meta,
            &payload_bytes,
            props.deadline_key,
            props.deadline_ms,
            total_deadline,
            &tracker,
        )
        .await;
        recorder.clear_pending();
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                recorder.finish_error(&error, error.status as i64);
                return Err(error);
            }
        };
        match outcome {
            SurfaceInvoke::Complete { bytes } => {
                match decode_success(surface, &canonical_model, &extensions, &bytes) {
                    Ok((success, usage)) => {
                        let response = match success {
                            SurfaceSuccess::Json(body) => errors::json_ok(body, &request_id),
                            SurfaceSuccess::Bytes { audio, mime } => {
                                bytes_response(audio, mime, &request_id)
                            }
                        };
                        recorder.push_attempt(ok_draft(&meta, usage));
                        recorder.finish(RequestStatus::Ok, Some(200), None, None);
                        return Ok(response);
                    }
                    Err(error) => {
                        let failure = AttemptFailure::Protocol(error.message);
                        recorder.push_attempt(failure_draft(&meta, &failure, None));
                        last_failure = Some(failure);
                    }
                }
            }
            SurfaceInvoke::Failed { failure, draft } => {
                recorder.push_attempt(draft);
                last_failure = Some(failure);
            }
            SurfaceInvoke::TimedOutTotal { failure, draft } => {
                recorder.push_attempt(draft);
                last_failure = Some(failure);
                break;
            }
        }
    }
    let failure = last_failure.unwrap_or(AttemptFailure::Timeout {
        deadline: "total_ms",
    });
    let error = failure.to_router_error();
    recorder.finish_error(&error, error.status as i64);
    Err(error)
}
