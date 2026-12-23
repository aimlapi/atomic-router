//! REST admin bearer check: `Authorization: Bearer <token>` from
//! `<managed_dir>/admin.token` on every `/api/v1/admin/*` request (D69, D79).

use std::sync::Arc;

use atomic_router_shared::error::RouterError;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use crate::Control;

/// Axum middleware: missing or wrong bearer token → 401 `unauthorized` admin envelope.
pub async fn require_bearer(
    State(control): State<Arc<Control>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match presented {
        Some(token) if token == control.admin_token => next.run(request).await,
        _ => crate::router::error_response(&RouterError::unauthorized()),
    }
}
