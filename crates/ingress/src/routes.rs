//! Data-plane route table and dispatch (data-shapes §5, D76): path-first detection,
//! unknown path → 404 `not_found`, wrong method on a known path → 405 `method_not_allowed`
//! in the OpenAI envelope, `X-Request-Id` on every response (D68, D105).

use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::{Surface, WireFormat};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::{IngressState, errors, models, realtime, surfaces, tool_loop};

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
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .fallback(handle)
        .with_state(state)
}

async fn handle(State(state): State<Arc<IngressState>>, request: Request) -> Response {
    let request_id = uuid::Uuid::now_v7().to_string();
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let known = ROUTES.iter().any(|(_, route)| *route == path);
    let allowed = ROUTES
        .iter()
        .any(|(route_method, route)| *route == path && *route_method == method.as_str());
    if !known {
        return errors::error_response(
            &RouterError::new(ErrorKind::NotFound, "not found"),
            &request_id,
        );
    }
    if !allowed {
        return errors::error_response(
            &RouterError::new(ErrorKind::MethodNotAllowed, "method not allowed"),
            &request_id,
        );
    }
    match (method.as_str(), path.as_str()) {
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
