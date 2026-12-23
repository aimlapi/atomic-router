//! Data-plane route table and dispatch (data-shapes §5, D76): path-first detection,
//! unknown path → 404 `not_found`, wrong method on a known path → 405 `method_not_allowed`
//! in the OpenAI envelope, `X-Request-Id` on every response (D68, D105).

use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;

use crate::{IngressState, chat, errors, models};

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
    Router::new().fallback(handle).with_state(state)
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
        ("POST", "/v1/chat/completions") => chat::handle(state, request_id, request).await,
        ("GET", "/v1/models") => models::handle(state, request_id, request.headers()),
        // Routes of later phases (P3/P5): still 404 `not_found` (P0 behavior).
        _ => errors::error_response(
            &RouterError::new(ErrorKind::NotFound, "not found"),
            &request_id,
        ),
    }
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
