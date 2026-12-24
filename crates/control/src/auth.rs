//! REST admin bearer check: `Authorization: Bearer <token>` from
//! `<managed_dir>/admin.token` on every `/api/v1/admin/*` request (D69, D79). The token is
//! re-read from the file on each request so `atomic-router rotate-admin-token` takes effect
//! without a restart; comparison is constant-time (D135, D136).

use std::sync::Arc;

use atomic_router_shared::auth::{MIN_ADMIN_TOKEN_LEN, constant_time_eq, valid_admin_token};
use atomic_router_shared::error::RouterError;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use crate::Control;

pub use atomic_router_shared::auth::constant_time_eq as constant_time_equal;

/// Minimum admin token length (re-exported for boot validation in the binary).
pub const MIN_TOKEN_LEN: usize = MIN_ADMIN_TOKEN_LEN;

/// True when `token` is a valid admin token (re-exported for boot validation).
pub fn valid_token(token: &str) -> bool {
    valid_admin_token(token)
}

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
        Some(token) if control.admin_token_matches(token) => next.run(request).await,
        _ => {
            tracing::info!(
                surface = "rest",
                op = "auth",
                ok = false,
                "admin auth rejected"
            );
            crate::router::error_response(&RouterError::unauthorized())
        }
    }
}

/// Constant-time comparison used by the data-plane and MCP reveal checks.
pub fn tokens_equal(a: &str, b: &str) -> bool {
    constant_time_eq(a.as_bytes(), b.as_bytes())
}
