//! OpenAI Realtime WebSocket endpoint: `GET /v1/realtime?model=<name>` (flow
//! realtime-session, D58, D83, D100). Rejects before upgrade in the OpenAI error
//! envelope; after 101 an open-attempt loop commits at the first server event; after
//! commit OpenAI Realtime events are relayed verbatim and the session is bounded by
//! `realtime_idle_s` / `realtime_max_s`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_provider_host::{HostError, HostInvocation, RealtimePoll};
use atomic_router_routing::{Plan, Target};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, RequestDraft, Usage};
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request};
use axum::response::Response;
use futures_util::SinkExt;
use futures_util::future::poll_immediate;
use serde_json::{Value, json};

use crate::attempts::{self, AttemptFailure};
use crate::{IngressState, errors, now_ms};

/// The bounded poll window used to interleave wasm polling with socket I/O.
const POLL_WINDOW: Duration = Duration::from_millis(250);

/// Reserved-session guard: decrements the `max_realtime_sessions` counter on drop.
struct SessionSlot {
    state: Arc<IngressState>,
}

impl Drop for SessionSlot {
    fn drop(&mut self) {
        self.state.realtime_sessions.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Polls one WebSocket frame without waiting: `None` when nothing is buffered,
/// `Some(Ok(message))` for a frame, `Some(Err(()))` when the peer is gone.
async fn poll_socket(socket: &mut WebSocket) -> Option<Result<Message, ()>> {
    match poll_immediate(socket.recv()).await {
        None => None,
        Some(None) => Some(Err(())),
        Some(Some(Ok(message))) => Some(Ok(message)),
        Some(Some(Err(_))) => Some(Err(())),
    }
}

/// `GET /v1/realtime?model=<name>`: reject before upgrade (400/404/503 in the OpenAI
/// envelope with `X-Request-Id`), reserve a session slot, upgrade and run the session.
pub(crate) async fn handle(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
) -> Response {
    let query = request.uri().query().unwrap_or("").to_string();
    let model = query_param(&query, "model").unwrap_or_default();
    if model.is_empty() {
        return errors::error_response(
            &RouterError::new(ErrorKind::InvalidRequest, "missing or empty `model`")
                .with_field("model"),
            &request_id,
        );
    }
    let plan = match plan_realtime(&state, &model).await {
        Ok(plan) => plan,
        Err(error) => return errors::error_response(&error, &request_id),
    };
    let max = state.config.max_realtime_sessions;
    let reserved =
        state
            .realtime_sessions
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
                (current < max).then_some(current + 1)
            });
    if reserved.is_err() {
        let error = RouterError::new(
            ErrorKind::Overloaded,
            format!("realtime session limit reached (max_realtime_sessions = {max})"),
        )
        .with_details(json!({ "limit": "max_realtime_sessions" }));
        return errors::error_response(&error, &request_id);
    }
    let slot = SessionSlot {
        state: state.clone(),
    };
    let (mut parts, _body) = request.into_parts();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, state.as_ref()).await {
        Ok(upgrade) => upgrade,
        Err(_) => {
            drop(slot);
            return errors::error_response(
                &RouterError::new(ErrorKind::InvalidRequest, "websocket upgrade required"),
                &request_id,
            );
        }
    };
    let task_request_id = request_id.clone();
    let response = upgrade.on_upgrade(move |socket| async move {
        run_session(state, task_request_id, model, plan, socket, slot).await;
    });
    errors::with_request_id(response, &request_id)
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(name) == key {
            return Some(percent_decode(value));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    out.push(high * 16 + low);
                    index += 3;
                    continue;
                }
                out.push(bytes[index]);
                index += 1;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn plan_realtime(state: &Arc<IngressState>, model: &str) -> Result<Plan, RouterError> {
    match atomic_router_routing::plan(state.catalog.as_ref(), Surface::Realtime, model) {
        Ok(plan) => Ok(plan),
        Err(error) if error.kind == ErrorKind::UnknownModel => {
            // L-7: bound the lazy refresh on the pre-upgrade realtime path.
            let deadline = crate::opt_ms(state.config.first_event_ms);
            let refresh = lazy_refresh(
                state.catalog.db(),
                &state.host,
                &state.managed_dir,
                state.config.refresh_min_interval_ms,
                now_ms(),
            );
            let refreshed = match deadline {
                Some(deadline) => tokio::time::timeout(deadline, refresh)
                    .await
                    .map_err(|_| ()),
                None => Ok(refresh.await),
            };
            match refreshed {
                Ok(result) => {
                    result?;
                }
                Err(()) => {
                    return Err(RouterError::new(
                        ErrorKind::Timeout,
                        "timed out (deadline: first_event_ms)",
                    )
                    .with_details(json!({ "deadline": "first_event_ms" })));
                }
            }
            atomic_router_routing::plan(state.catalog.as_ref(), Surface::Realtime, model)
        }
        Err(error) => Err(error),
    }
}

struct SessionMeta {
    attempt_index: i64,
    plugin_id: String,
    declared_name: String,
    price: Option<Price>,
    started_at: i64,
    started: Instant,
}

fn session_meta_for(
    state: &IngressState,
    target: &Target,
    tracker: &attempts::CallTracker,
) -> Result<SessionMeta, RouterError> {
    let price =
        state
            .catalog
            .model_price(&target.plugin_key, Surface::Realtime, &target.declared_name)?;
    Ok(SessionMeta {
        attempt_index: tracker.next_attempt_index(),
        plugin_id: target.plugin_id.clone(),
        declared_name: target.declared_name.clone(),
        price,
        started_at: now_ms(),
        started: Instant::now(),
    })
}

#[derive(Default)]
struct Tokens {
    input: u64,
    output: u64,
    cached: u64,
}

fn failure_draft(meta: &SessionMeta, failure: &AttemptFailure) -> AttemptDraft {
    AttemptDraft {
        attempt_index: meta.attempt_index,
        kind: AttemptKind::Model,
        plugin_id: Some(meta.plugin_id.clone()),
        provider_model: Some(meta.declared_name.clone()),
        entry: None,
        status: failure.status(),
        http_status: failure.http_status(),
        latency_ms: meta.started.elapsed().as_millis() as i64,
        usage: None,
        price: meta.price.clone(),
        error_code: Some(failure.error_code()),
        error_message: Some(failure.error_message()),
        started_at: meta.started_at,
    }
}

fn cancelled_draft(meta: &SessionMeta) -> AttemptDraft {
    AttemptDraft {
        attempt_index: meta.attempt_index,
        kind: AttemptKind::Model,
        plugin_id: Some(meta.plugin_id.clone()),
        provider_model: Some(meta.declared_name.clone()),
        entry: None,
        status: AttemptStatus::Cancelled,
        http_status: None,
        latency_ms: meta.started.elapsed().as_millis() as i64,
        usage: None,
        price: meta.price.clone(),
        error_code: Some("cancelled".to_string()),
        error_message: Some("client disconnected".to_string()),
        started_at: meta.started_at,
    }
}

/// The winning attempt row: committed duration, `usage {"measures":{"seconds": N}}`,
/// host-measured seconds and the summed `response.done` tokens (D83, D100).
fn winner_draft(
    meta: &SessionMeta,
    committed_ms: i64,
    tokens: &Tokens,
    seconds: u64,
    failure: Option<&AttemptFailure>,
) -> AttemptDraft {
    let mut measures = BTreeMap::new();
    measures.insert("seconds".to_string(), seconds as f64);
    let usage = Usage {
        input_tokens: tokens.input,
        output_tokens: tokens.output,
        cached_tokens_in: tokens.cached,
        measures,
    };
    let (status, http_status, error_code, error_message) = match failure {
        Some(failure) => (
            failure.status(),
            failure.http_status(),
            Some(failure.error_code()),
            Some(failure.error_message()),
        ),
        None => (AttemptStatus::Ok, None, None, None),
    };
    AttemptDraft {
        attempt_index: meta.attempt_index,
        kind: AttemptKind::Model,
        plugin_id: Some(meta.plugin_id.clone()),
        provider_model: Some(meta.declared_name.clone()),
        entry: None,
        status,
        http_status,
        latency_ms: committed_ms.max(0),
        usage: Some(usage),
        price: meta.price.clone(),
        error_code,
        error_message,
        started_at: meta.started_at,
    }
}

fn host_failure(plugin_id: &str, host_error: HostError) -> AttemptFailure {
    match host_error {
        HostError::Timeout => AttemptFailure::Timeout {
            deadline: "first_event_ms",
        },
        other => attempts::classify_host_error(plugin_id, other),
    }
}

/// Sums the token usage of an OpenAI Realtime `response.done` server event under the D85
/// convention (D100): `tokens_in = input_tokens − input_token_details.cached_tokens`
/// (clamped 0), `cached_tokens_in = cached_tokens`, `tokens_out = output_tokens`.
fn accumulate_response_done(bytes: &[u8], totals: &mut Tokens) {
    let Ok(event) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    if event.get("type").and_then(Value::as_str) != Some("response.done") {
        return;
    }
    let Some(usage) = event
        .get("response")
        .and_then(|response| response.get("usage"))
        .or_else(|| event.get("usage"))
    else {
        return;
    };
    let input = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = usage
        .get("input_token_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    totals.input += input.saturating_sub(cached);
    totals.cached += cached;
    totals.output += output;
}

async fn send_text(socket: &mut WebSocket, bytes: &[u8]) -> Result<(), ()> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

async fn send_error_event(socket: &mut WebSocket, code: &str, message: &str) {
    let event = json!({
        "type": "error",
        "error": {"type": "server_error", "code": code, "message": message},
    });
    let _ = send_text(socket, event.to_string().as_bytes()).await;
}

/// Answers a client-initiated close: tungstenite queues the close reply when it reads
/// the peer's close frame; flushing writes it out (a fresh `send(Close)` errors after
/// the peer already closed).
async fn reply_close(socket: &mut WebSocket) {
    let _ = socket.flush().await;
}

async fn send_close(socket: &mut WebSocket, code: u16, reason: &str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.to_string().into(),
        })))
        .await;
}

#[allow(clippy::too_many_arguments)]
fn finish_record(
    state: &IngressState,
    tracker: &attempts::CallTracker,
    request_id: &str,
    requested_model: &str,
    started_at: i64,
    status: RequestStatus,
    error_code: Option<String>,
    error_message: Option<String>,
    mut attempts: Vec<AttemptDraft>,
) {
    attempts.extend(tracker.take_nested());
    let draft = RequestDraft {
        id: request_id.to_string(),
        started_at,
        finished_at: now_ms(),
        kind: RequestKind::Realtime,
        wire_format: WireFormat::OpenaiRealtime,
        model: Some(requested_model.to_string()),
        status,
        // D109: 101 for an upgraded realtime session (even when the session later fails).
        http_status: Some(101),
        error_code,
        error_message,
        tool_rounds: 0,
        prompt_breakdown: None,
        media_output: None,
        attempts,
    };
    state.telemetry.record(&draft);
}

async fn run_session(
    state: Arc<IngressState>,
    request_id: String,
    requested_model: String,
    plan: Plan,
    mut socket: WebSocket,
    _slot: SessionSlot,
) {
    let started_at = now_ms();
    let max_deadline = crate::opt_secs(state.config.realtime_max_s)
        .map(|duration| tokio::time::Instant::now() + duration);
    let tracker = attempts::CallTracker::new(&request_id, crate::tracker_deadline(max_deadline));
    let mut attempts: Vec<AttemptDraft> = Vec::new();
    let mut target_index = 0usize;
    let mut last_failure: Option<AttemptFailure> = None;
    let mut tokens = Tokens::default();

    // --- open attempts until the first server event (the commit point, D56/D83) ---
    let (mut realtime, meta, committed_at) = 'open: loop {
        if target_index >= plan.targets.len() {
            let failure = last_failure.take().unwrap_or(AttemptFailure::Timeout {
                deadline: "first_event_ms",
            });
            let error = failure.to_router_error();
            send_error_event(&mut socket, &error.code, &error.message).await;
            send_close(&mut socket, 1011, "realtime session failed").await;
            finish_record(
                &state,
                &tracker,
                &request_id,
                &requested_model,
                started_at,
                RequestStatus::Error,
                Some(error.code.clone()),
                Some(error.message.clone()),
                attempts,
            );
            return;
        }
        let target = plan.targets[target_index].clone();
        let meta = match session_meta_for(&state, &target, &tracker) {
            Ok(meta) => meta,
            Err(error) => {
                send_error_event(&mut socket, &error.code, &error.message).await;
                send_close(&mut socket, 1011, "realtime session failed").await;
                finish_record(
                    &state,
                    &tracker,
                    &request_id,
                    &requested_model,
                    started_at,
                    RequestStatus::Error,
                    Some(error.code.clone()),
                    Some(error.message.clone()),
                    attempts,
                );
                return;
            }
        };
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
                attempts.push(failure_draft(&meta, &failure));
                last_failure = Some(failure);
                target_index += 1;
                continue 'open;
            }
        };
        let hosts = state
            .catalog
            .plugin_hosts(&target.plugin_key)
            .ok()
            .flatten()
            .unwrap_or_default();
        let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
        let payload = json!({
            "schema": "atomic-router.realtime.session/v1",
            "model": target.declared_name,
        });
        let invocation = HostInvocation {
            surface: Surface::Realtime,
            model: Some(target.declared_name.clone()),
            entry: None,
            payload: serde_json::to_vec(&payload).unwrap_or_default(),
            context: tracker.context.clone(),
        };
        let target_timeout = match target.timeout_ms {
            Some(0) => None,
            Some(value) => Some(Duration::from_millis(
                (value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS),
            )),
            None => crate::opt_ms(state.config.first_event_ms),
        };
        let mut realtime = match state
            .host
            .open_realtime(
                &target.plugin_key,
                &wasm.bytes,
                &data_dir,
                &hosts,
                &invocation,
                target_timeout,
            )
            .await
        {
            Ok(realtime) => realtime,
            Err(host_error) => {
                let failure = host_failure(&target.plugin_id, host_error);
                attempts.push(failure_draft(&meta, &failure));
                last_failure = Some(failure);
                target_index += 1;
                continue 'open;
            }
        };
        let open_deadline = realtime.deadline();
        loop {
            let now = tokio::time::Instant::now();
            if open_deadline.is_some_and(|deadline| now >= deadline) {
                let failure = AttemptFailure::Timeout {
                    deadline: "first_event_ms",
                };
                attempts.push(failure_draft(&meta, &failure));
                last_failure = Some(failure);
                target_index += 1;
                continue 'open;
            }
            // Relay any ready client frames verbatim into the module's inbound stream.
            if let Some(frame) = poll_socket(&mut socket).await {
                match frame {
                    Ok(Message::Text(text)) => realtime.send_event(text.as_bytes().to_vec()),
                    Ok(Message::Binary(bytes)) => realtime.send_event(bytes.to_vec()),
                    Ok(Message::Close(_)) => {
                        reply_close(&mut socket).await;
                        attempts.push(cancelled_draft(&meta));
                        finish_record(
                            &state,
                            &tracker,
                            &request_id,
                            &requested_model,
                            started_at,
                            RequestStatus::Cancelled,
                            Some("cancelled".to_string()),
                            Some("client disconnected".to_string()),
                            attempts,
                        );
                        return;
                    }
                    Ok(_) => {}
                    Err(()) => {
                        attempts.push(cancelled_draft(&meta));
                        finish_record(
                            &state,
                            &tracker,
                            &request_id,
                            &requested_model,
                            started_at,
                            RequestStatus::Cancelled,
                            Some("cancelled".to_string()),
                            Some("client disconnected".to_string()),
                            attempts,
                        );
                        return;
                    }
                }
                continue;
            }
            let wait = match open_deadline {
                Some(deadline) => POLL_WINDOW.min(deadline.saturating_duration_since(now)),
                None => POLL_WINDOW,
            };
            match realtime.next_event(wait).await {
                Ok(RealtimePoll::Event(bytes)) => {
                    // First server event: the commit point (D56, D83).
                    realtime.mark_committed();
                    let now = tokio::time::Instant::now();
                    accumulate_response_done(&bytes, &mut tokens);
                    let _ = send_text(&mut socket, &bytes).await;
                    break 'open (realtime, meta, now);
                }
                Ok(RealtimePoll::Pending) => {}
                Ok(RealtimePoll::Closed) => {
                    let failure = AttemptFailure::Protocol(
                        "realtime session ended before the first event".to_string(),
                    );
                    attempts.push(failure_draft(&meta, &failure));
                    last_failure = Some(failure);
                    target_index += 1;
                    continue 'open;
                }
                Err(host_error) => {
                    let failure = host_failure(&target.plugin_id, host_error);
                    attempts.push(failure_draft(&meta, &failure));
                    last_failure = Some(failure);
                    target_index += 1;
                    continue 'open;
                }
            }
        }
    };

    // --- committed session: relay verbatim until close, idle or max (D83, D100) ---
    let mut last_activity = committed_at;
    let idle = crate::opt_secs(state.config.realtime_idle_s);
    let max = crate::opt_secs(state.config.realtime_max_s);
    loop {
        let now = tokio::time::Instant::now();
        let idle_deadline = idle.map(|duration| last_activity + duration);
        let max_deadline = max.map(|duration| committed_at + duration);
        let (deadline, reason) =
            crate::earlier(idle_deadline, "idle timeout", max_deadline, "max duration");
        if deadline.is_some_and(|deadline| now >= deadline) {
            let seconds = realtime.committed_seconds();
            send_close(&mut socket, 1000, reason).await;
            attempts.push(winner_draft(
                &meta,
                committed_at.elapsed().as_millis() as i64,
                &tokens,
                seconds,
                None,
            ));
            finish_record(
                &state,
                &tracker,
                &request_id,
                &requested_model,
                started_at,
                RequestStatus::Ok,
                None,
                None,
                attempts,
            );
            return;
        }
        if let Some(frame) = poll_socket(&mut socket).await {
            match frame {
                Ok(Message::Text(text)) => {
                    last_activity = tokio::time::Instant::now();
                    realtime.send_event(text.as_bytes().to_vec());
                }
                Ok(Message::Binary(bytes)) => {
                    last_activity = tokio::time::Instant::now();
                    realtime.send_event(bytes.to_vec());
                }
                Ok(Message::Close(_)) => {
                    let seconds = realtime.committed_seconds();
                    reply_close(&mut socket).await;
                    attempts.push(winner_draft(
                        &meta,
                        committed_at.elapsed().as_millis() as i64,
                        &tokens,
                        seconds,
                        None,
                    ));
                    finish_record(
                        &state,
                        &tracker,
                        &request_id,
                        &requested_model,
                        started_at,
                        RequestStatus::Ok,
                        None,
                        None,
                        attempts,
                    );
                    return;
                }
                Ok(_) => {}
                Err(()) => {
                    let seconds = realtime.committed_seconds();
                    attempts.push(winner_draft(
                        &meta,
                        committed_at.elapsed().as_millis() as i64,
                        &tokens,
                        seconds,
                        None,
                    ));
                    finish_record(
                        &state,
                        &tracker,
                        &request_id,
                        &requested_model,
                        started_at,
                        RequestStatus::Ok,
                        None,
                        None,
                        attempts,
                    );
                    return;
                }
            }
            continue;
        }
        let wait = match deadline {
            Some(deadline) => POLL_WINDOW.min(deadline.saturating_duration_since(now)),
            None => POLL_WINDOW,
        };
        match realtime.next_event(wait).await {
            Ok(RealtimePoll::Event(bytes)) => {
                last_activity = tokio::time::Instant::now();
                accumulate_response_done(&bytes, &mut tokens);
                if send_text(&mut socket, &bytes).await.is_err() {
                    let seconds = realtime.committed_seconds();
                    attempts.push(winner_draft(
                        &meta,
                        committed_at.elapsed().as_millis() as i64,
                        &tokens,
                        seconds,
                        None,
                    ));
                    finish_record(
                        &state,
                        &tracker,
                        &request_id,
                        &requested_model,
                        started_at,
                        RequestStatus::Ok,
                        None,
                        None,
                        attempts,
                    );
                    return;
                }
            }
            Ok(RealtimePoll::Pending) => {}
            Ok(RealtimePoll::Closed) => {
                // Peer close: the module's outbound stream ended normally.
                let seconds = realtime.committed_seconds();
                send_close(&mut socket, 1000, "peer closed").await;
                attempts.push(winner_draft(
                    &meta,
                    committed_at.elapsed().as_millis() as i64,
                    &tokens,
                    seconds,
                    None,
                ));
                finish_record(
                    &state,
                    &tracker,
                    &request_id,
                    &requested_model,
                    started_at,
                    RequestStatus::Ok,
                    None,
                    None,
                    attempts,
                );
                return;
            }
            Err(host_error) => {
                let failure = host_failure(&meta.plugin_id, host_error);
                let error = failure.to_router_error();
                send_error_event(&mut socket, &error.code, &error.message).await;
                send_close(&mut socket, 1011, "realtime session failed").await;
                let seconds = realtime.committed_seconds();
                attempts.push(winner_draft(
                    &meta,
                    committed_at.elapsed().as_millis() as i64,
                    &tokens,
                    seconds,
                    Some(&failure),
                ));
                finish_record(
                    &state,
                    &tracker,
                    &request_id,
                    &requested_model,
                    started_at,
                    RequestStatus::Error,
                    Some(error.code.clone()),
                    Some(error.message.clone()),
                    attempts,
                );
                return;
            }
        }
    }
}
