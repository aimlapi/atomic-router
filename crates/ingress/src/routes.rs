//! Data-plane route table and dispatch (data-shapes §5, D76): path-first detection,
//! unknown path → 404 `not_found`, wrong method on a known path → 405 `method_not_allowed`
//! in the OpenAI envelope, `X-Request-Id` on every response (D68, D105).

use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::{Surface, WireFormat};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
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
        let allowed = state
            .rate_limiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .check(key, state.config.rate_limit_rpm, crate::now_ms());
        if !allowed {
            let mut error = RouterError::new(
                ErrorKind::Overloaded,
                format!(
                    "rate limit exceeded: {} requests per minute",
                    state.config.rate_limit_rpm
                ),
            )
            .with_details(serde_json::json!({ "limit": "rate_limit_rpm" }));
            error.status = 429;
            return cors(errors::error_response(&error, &request_id));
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
        ("GET", "/v1/models") => models::handle(state, request_id, request.headers()),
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
        ("GET", "/v1/realtime") => realtime::handle(state, request_id, request).await,
        _ => errors::error_response(
            &RouterError::new(ErrorKind::NotFound, "not found"),
            &request_id,
        ),
    };
    cors(response)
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
    errors::with_request_id((status, axum::Json(body)).into_response(), request_id)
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
