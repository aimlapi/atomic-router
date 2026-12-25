//! Data-plane route table and dispatch (data-shapes §5, D76): path-first detection,
//! unknown path → 404 `not_found`, wrong method on a known path → 405 `method_not_allowed`
//! in the OpenAI envelope, `X-Request-Id` on every response (D68, D105).

use std::sync::Arc;

use atomic_router_shared::budget::{BudgetPeriod, window_start_ms};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::{RequestKind, RequestStatus, Surface, WireFormat};
use atomic_router_telemetry::RequestDraft;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::{IngressState, errors, models, realtime, security, surfaces, tool_loop};

/// The data-plane route table (data-shapes §5, D76): `(method, path)`.
const ROUTES: &[(&str, &str)] = &[
    ("POST", "/v1/chat/completions"),
    ("POST", "/v1/responses"),
    ("POST", "/v1/messages"),
    ("POST", "/v1/embeddings"),
    ("POST", "/v1/audio/speech"),
    ("POST", "/v1/audio/transcriptions"),
    ("POST", "/v1/decisions"),
    ("POST", "/v1/images/generations"),
    ("GET", "/v1/models"),
    ("GET", "/v1/realtime"),
];

pub(crate) fn router(state: Arc<IngressState>) -> Router {
    let body_limit = state.config.body_limit_bytes;
    Router::new()
        .route("/healthz", axum::routing::get(healthz))
        .route("/readyz", axum::routing::get(readyz))
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .fallback(handle)
        .with_state(state)
}

/// `GET /healthz` on the data plane: `{"status":"ok"}` without auth (D136).
async fn healthz() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"status":"ok"}"#,
    )
        .into_response()
}

/// `GET /readyz` on the data plane: the database answers a trivial query (D136).
async fn readyz(State(state): State<Arc<IngressState>>) -> Response {
    let ready = state.catalog.db().user_version().is_ok();
    let (status, body) = if ready {
        (StatusCode::OK, r#"{"status":"ready"}"#)
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, r#"{"status":"not_ready"}"#)
    };
    (status, [(header::CONTENT_TYPE, "application/json")], body).into_response()
}

async fn handle(State(state): State<Arc<IngressState>>, request: Request) -> Response {
    let request_id = uuid::Uuid::now_v7().to_string();
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let presented = security::presented_token(request.headers());
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let allowed_origins = state.config.allowed_origins.clone();
    let cors =
        |response: Response| security::with_cors(&allowed_origins, origin.as_deref(), response);

    // Opt-in CORS preflight (D136); with no allowed origins OPTIONS stays a 405/404.
    // Preflights carry no Authorization header, so they are answered before auth.
    if method == Method::OPTIONS && !state.config.allowed_origins.is_empty() {
        return security::preflight(&state.config.allowed_origins, origin.as_deref());
    }

    // Opt-in data-plane auth (D136): empty `[auth] data_tokens` keeps the any-key default.
    if !state.config.data_tokens.is_empty() {
        let authorized = presented.as_deref().is_some_and(|token| {
            state.config.data_tokens.iter().any(|allowed| {
                atomic_router_shared::auth::constant_time_eq(allowed.as_bytes(), token.as_bytes())
            })
        });
        if !authorized {
            return cors(errors::error_response(
                &RouterError::new(
                    ErrorKind::Unauthorized,
                    "data plane requires a configured token: Authorization: Bearer <token> or x-api-key: <token>",
                ),
                &request_id,
            ));
        }
    }

    // Opt-in fixed-window rate limit per presented token (D136); with auth off the key is
    // `"anonymous"` (an arbitrary client-supplied key cannot mint fresh buckets).
    if state.config.rate_limit_rpm > 0 {
        let key = if state.config.data_tokens.is_empty() {
            "anonymous"
        } else {
            presented.as_deref().unwrap_or("anonymous")
        };
        let verdict = state
            .rate_limiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .check(key, state.config.rate_limit_rpm, crate::now_ms());
        if let Err(retry_after_s) = verdict {
            let error = RouterError::new(
                ErrorKind::RateLimited,
                format!(
                    "rate limit exceeded: {} requests per minute",
                    state.config.rate_limit_rpm
                ),
            )
            .with_details(serde_json::json!({ "limit": "rate_limit_rpm" }));
            let mut response = cors(errors::error_response(&error, &request_id));
            if let Ok(value) = HeaderValue::from_str(&retry_after_s.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            return response;
        }
    }

    let known = ROUTES.iter().any(|(_, route)| *route == path);
    let allowed = ROUTES
        .iter()
        .any(|(route_method, route)| *route == path && *route_method == method.as_str());
    if !known {
        return cors(errors::error_response(
            &RouterError::new(ErrorKind::NotFound, "not found"),
            &request_id,
        ));
    }
    if !allowed {
        return cors(errors::error_response(
            &RouterError::new(ErrorKind::MethodNotAllowed, "method not allowed"),
            &request_id,
        ));
    }
    // Spend cap (D141): `[limits] budget_usd > 0` rejects billable data-plane requests
    // whose period spend has reached the cap, before any upstream invocation. `/v1/models`
    // and ops routes are never blocked. The rejection is recorded as an error record.
    if let Some((kind, wire_format)) = billable_route(method.as_str(), path.as_str())
        && state.config.budget_usd > 0.0
    {
        let period = state
            .config
            .budget_period
            .parse::<BudgetPeriod>()
            .unwrap_or(BudgetPeriod::Month);
        let since = window_start_ms(period, crate::now_ms());
        let persisted = match state.catalog.db().spent_since(since) {
            Ok(spent) => spent,
            Err(error) => {
                return cors(errors::error_response(
                    &RouterError::new(ErrorKind::Internal, format!("store: {error}")),
                    &request_id,
                ));
            }
        };
        // Queued-but-unwritten telemetry spend counts immediately (D142), so a sequential
        // request cannot slip past the cap while the async writer is behind.
        let spent = persisted + state.telemetry.pending_cost_usd();
        if spent >= state.config.budget_usd {
            // Validate the model before rejecting for budget (D203): an unknown model is
            // a 404 even when the spend cap is reached; a valid model still gets 429.
            if let Err(error) = precheck_model(&state, &method, &path, request).await {
                return cors(wire_error_response(wire_format, &error, &request_id));
            }
            let remaining = (state.config.budget_usd - spent).max(0.0);
            let error = RouterError::new(
                ErrorKind::BudgetExceeded,
                format!(
                    "spend budget exceeded: ${spent:.6} spent of ${:.6} for period {} (remaining ${remaining:.6})",
                    state.config.budget_usd,
                    period.as_str()
                ),
            )
            .with_details(serde_json::json!({
                "limit": "budget_usd",
                "budget_usd": state.config.budget_usd,
                "spent_usd": spent,
                "remaining_usd": remaining,
                "period": period.as_str(),
            }));
            let now = crate::now_ms();
            let draft = RequestDraft {
                id: request_id.clone(),
                started_at: now,
                finished_at: now,
                kind,
                wire_format,
                model: None,
                status: RequestStatus::Error,
                http_status: Some(429),
                error_code: Some(error.code.clone()),
                error_message: Some(error.message.clone()),
                tool_rounds: 0,
                prompt_breakdown: None,
                media_output: None,
                attempts: Vec::new(),
            };
            state.telemetry.record(&draft);
            return cors(wire_error_response(wire_format, &error, &request_id));
        }
    }
    let response = match (method.as_str(), path.as_str()) {
        ("POST", "/v1/chat/completions") => {
            tool_loop::handle(state, request_id, request, WireFormat::OpenaiChat).await
        }
        ("POST", "/v1/responses") => {
            tool_loop::handle(state, request_id, request, WireFormat::OpenaiResponses).await
        }
        ("POST", "/v1/messages") => {
            tool_loop::handle(state, request_id, request, WireFormat::AnthropicMessages).await
        }
        ("GET", "/v1/models") => {
            models::handle(state, request_id, request.headers(), request.uri().query())
        }
        ("POST", "/v1/embeddings") => {
            surfaces::handle(state, request_id, request, Surface::Embedding).await
        }
        ("POST", "/v1/audio/speech") => {
            surfaces::handle(state, request_id, request, Surface::AudioTts).await
        }
        ("POST", "/v1/audio/transcriptions") => {
            surfaces::handle(state, request_id, request, Surface::AudioStt).await
        }
        ("POST", "/v1/decisions") => {
            surfaces::handle(state, request_id, request, Surface::Decision).await
        }
        ("POST", "/v1/images/generations") => {
            crate::images::handle(state, request_id, request).await
        }
        ("GET", "/v1/realtime") => realtime::handle(state, request_id, request).await,
        _ => errors::error_response(
            &RouterError::new(ErrorKind::NotFound, "not found"),
            &request_id,
        ),
    };
    cors(response)
}

/// Validates the request's `model` before the spend-cap check (D203): unknown or
/// malformed model inputs win over `budget_exceeded`. Only called when the budget is
/// already exhausted (the caller returns 429 right after an `Ok`), so the normal hot path
/// never buffers the body twice.
async fn precheck_model(
    state: &Arc<IngressState>,
    method: &Method,
    path: &str,
    request: Request,
) -> Result<(), RouterError> {
    let surface = match (method.as_str(), path) {
        ("POST", "/v1/chat/completions" | "/v1/responses" | "/v1/messages") => Some(Surface::Chat),
        ("POST", "/v1/embeddings") => Some(Surface::Embedding),
        ("POST", "/v1/audio/speech") => Some(Surface::AudioTts),
        ("POST", "/v1/audio/transcriptions") => Some(Surface::AudioStt),
        ("POST", "/v1/decisions") => Some(Surface::Decision),
        ("GET", "/v1/realtime") => {
            let model = request.uri().query().and_then(|query| {
                query.split('&').find_map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (key == "model")
                        .then(|| crate::models::percent_decode(value))
                        .filter(|model| !model.is_empty())
                })
            });
            return match model {
                Some(model) => {
                    atomic_router_routing::plan(state.catalog.as_ref(), Surface::Realtime, &model)
                        .map(|_| ())
                }
                None => Ok(()),
            };
        }
        ("POST", "/v1/images/generations") => {
            let model = buffer_json_model(state, request).await?;
            let Some(model) = model else {
                return Ok(());
            };
            return match state.catalog.resolve_tool(&model) {
                Ok(atomic_router_catalog::ToolResolution::Found(entry)) => {
                    if entry.kind == atomic_router_shared::surface::EntryKind::Media {
                        Ok(())
                    } else {
                        Err(RouterError::new(
                            ErrorKind::InvalidRequest,
                            format!(
                                "model `{model}` resolves to tool entry `{}`; /v1/images/generations requires a media entry",
                                entry.local_name
                            ),
                        )
                        .with_field("model"))
                    }
                }
                Ok(atomic_router_catalog::ToolResolution::Ambiguous {
                    candidates,
                    example,
                }) => Err(RouterError::new(
                    ErrorKind::InvalidRequest,
                    format!(
                        "model `{model}` is ambiguous: matches {}; use a provider-qualified name such as `{example}` or one of the registered names",
                        candidates.join(", ")
                    ),
                )
                .with_details(serde_json::json!({
                    "field": "model",
                    "candidates": candidates,
                    "example": example,
                }))),
                Ok(atomic_router_catalog::ToolResolution::NotFound(_)) => {
                    let example = state
                        .catalog
                        .media_example()
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| "image_generate".to_string());
                    Err(RouterError::new(
                        ErrorKind::UnknownModel,
                        format!(
                            "unknown model `{model}`: /v1/images/generations resolves `model` to a catalog media entry (for example `{example}`); use search_tool to list them"
                        ),
                    )
                    .with_details(serde_json::json!({ "model": model })))
                }
                Err(error) => Err(error),
            };
        }
        _ => None,
    };
    let Some(surface) = surface else {
        return Ok(());
    };
    if surface == Surface::AudioStt {
        let limit = state.config.body_limit_bytes;
        let Ok(bytes) = axum::body::to_bytes(request.into_body(), limit).await else {
            return Ok(());
        };
        return match multipart_model(&bytes) {
            Some(model) => {
                atomic_router_routing::plan(state.catalog.as_ref(), surface, &model).map(|_| ())
            }
            None => Ok(()),
        };
    }
    let model = buffer_json_model(state, request).await?;
    match model {
        Some(model) => {
            atomic_router_routing::plan(state.catalog.as_ref(), surface, &model).map(|_| ())
        }
        None => Ok(()),
    }
}

/// Buffers a JSON request body and extracts its non-empty `model` field.
async fn buffer_json_model(
    state: &Arc<IngressState>,
    request: Request,
) -> Result<Option<String>, RouterError> {
    let limit = state.config.body_limit_bytes;
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), limit).await else {
        return Ok(None);
    };
    Ok(serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| {
            value
                .get("model")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_string)
        }))
}

/// Extracts the `model` form field from a multipart body without decoding attachments.
fn multipart_model(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let marker = "name=\"model\"";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let value_start = rest.find("\r\n\r\n")? + 4;
    let value = &rest[value_start..];
    let end = value.find("\r\n").unwrap_or(value.len());
    let model = value[..end].trim();
    (!model.is_empty()).then(|| model.to_string())
}

/// Billable data-plane routes that carry a request kind and wire format (D141);
/// `/v1/models` and ops routes are `None`.
fn billable_route(method: &str, path: &str) -> Option<(RequestKind, WireFormat)> {
    match (method, path) {
        ("POST", "/v1/chat/completions") => Some((RequestKind::Chat, WireFormat::OpenaiChat)),
        ("POST", "/v1/responses") => Some((RequestKind::Chat, WireFormat::OpenaiResponses)),
        ("POST", "/v1/messages") => Some((RequestKind::Chat, WireFormat::AnthropicMessages)),
        ("POST", "/v1/embeddings") => Some((RequestKind::Embedding, WireFormat::OpenaiEmbeddings)),
        ("POST", "/v1/audio/speech") => Some((RequestKind::AudioTts, WireFormat::OpenaiAudio)),
        ("POST", "/v1/audio/transcriptions") => {
            Some((RequestKind::AudioStt, WireFormat::OpenaiAudio))
        }
        ("POST", "/v1/decisions") => Some((RequestKind::Decision, WireFormat::Decisions)),
        ("POST", "/v1/images/generations") => Some((RequestKind::Image, WireFormat::OpenaiImages)),
        ("GET", "/v1/realtime") => Some((RequestKind::Realtime, WireFormat::OpenaiRealtime)),
        _ => None,
    }
}

/// An error response rendered in the route's wire-format envelope (data-shapes §4):
/// Anthropic Messages uses its mapped envelope; Chat and Responses use OpenAI's.
pub(crate) fn wire_error_response(
    wire_format: WireFormat,
    error: &RouterError,
    request_id: &str,
) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = atomic_router_translation::error_body(wire_format, error);
    let response = errors::with_request_id((status, axum::Json(body)).into_response(), request_id);
    errors::with_provider_header(response, error)
}

/// Reads the request body up to `limit` bytes; beyond it → 413 `payload_too_large`.
pub(crate) async fn read_body(
    request: Request,
    limit: usize,
) -> Result<axum::body::Bytes, RouterError> {
    axum::body::to_bytes(request.into_body(), limit)
        .await
        .map_err(|_| {
            RouterError::new(
                ErrorKind::PayloadTooLarge,
                format!("request body exceeds {limit} bytes"),
            )
        })
}
