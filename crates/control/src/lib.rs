//! Admin REST plane under `/api/v1/admin` (D63, D79). P0 stub: the 19 admin paths answer
//! 404/405 in the admin envelope (D107); auth and operations land in P1/P4.

use atomic_router_shared::error::{ErrorKind, RouterError};
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// The 19 admin routes (data-shapes §6): `(method, path pattern)`.
const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/v1/admin/plugins"),
    ("POST", "/api/v1/admin/plugins"),
    ("GET", "/api/v1/admin/plugins/{plugin_id}"),
    ("DELETE", "/api/v1/admin/plugins/{plugin_id}"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/refresh"),
    ("GET", "/api/v1/admin/settings"),
    ("PUT", "/api/v1/admin/settings/{plugin_id}/{name}"),
    ("GET", "/api/v1/admin/aliases"),
    ("PUT", "/api/v1/admin/aliases/{alias}"),
    ("DELETE", "/api/v1/admin/aliases/{alias}"),
    ("GET", "/api/v1/admin/models"),
    (
        "PUT",
        "/api/v1/admin/models/{plugin_id}/{surface}/{declared_name}/price",
    ),
    (
        "DELETE",
        "/api/v1/admin/models/{plugin_id}/{surface}/{declared_name}/price",
    ),
    ("GET", "/api/v1/admin/tools"),
    ("GET", "/api/v1/admin/tools/search"),
    (
        "PUT",
        "/api/v1/admin/tools/{plugin_id}/{kind}/{local_name}/price",
    ),
    (
        "DELETE",
        "/api/v1/admin/tools/{plugin_id}/{kind}/{local_name}/price",
    ),
    ("GET", "/api/v1/admin/records"),
    ("GET", "/api/v1/admin/records/{id}"),
];

/// The P0 admin stub router.
pub fn router() -> Router {
    Router::new().fallback(handle)
}

fn path_matches(pattern: &str, path: &str) -> bool {
    let pattern_parts: Vec<&str> = pattern.split('/').collect();
    let path_parts: Vec<&str> = path.split('/').collect();
    if pattern_parts.len() != path_parts.len() {
        return false;
    }
    pattern_parts.iter().zip(path_parts.iter()).all(|(pp, sp)| {
        if pp.starts_with('{') && pp.ends_with('}') {
            !sp.is_empty()
        } else {
            pp == sp
        }
    })
}

async fn handle(request: Request) -> Response {
    let method = request.method().as_str();
    let path = request.uri().path();
    let known = ROUTES
        .iter()
        .any(|(_, pattern)| path_matches(pattern, path));
    let allowed = ROUTES
        .iter()
        .any(|(route_method, pattern)| *route_method == method && path_matches(pattern, path));
    let error = if known && !allowed {
        RouterError::new(ErrorKind::MethodNotAllowed, "method not allowed")
    } else {
        RouterError::new(ErrorKind::NotFound, "not found")
    };
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, axum::Json(error.admin_envelope())).into_response()
}
