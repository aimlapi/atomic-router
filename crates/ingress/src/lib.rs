//! Data-plane axum router (D76). P0 stub: the route table answers 404/405 in the OpenAI
//! envelope (D107); real handlers land in P2, P3 and P5.

use atomic_router_shared::error::{ErrorKind, RouterError};
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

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

/// The P0 data-plane stub router.
pub fn router() -> Router {
    Router::new().fallback(handle)
}

async fn handle(request: Request) -> Response {
    let method = request.method().as_str();
    let path = request.uri().path();
    let known = ROUTES.iter().any(|(_, route)| *route == path);
    let allowed = ROUTES
        .iter()
        .any(|(route_method, route)| *route == path && *route_method == method);
    let error = if known && !allowed {
        RouterError::new(ErrorKind::MethodNotAllowed, "method not allowed")
    } else {
        RouterError::new(ErrorKind::NotFound, "not found")
    };
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, axum::Json(error.openai_envelope())).into_response()
}
