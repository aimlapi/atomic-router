//! MCP plane: Streamable HTTP at `/mcp` (P4). P0 stub: 404/405 with a JSON-RPC `-32601`
//! body (D107).

use atomic_router_shared::error::jsonrpc_error;
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

/// The MCP endpoint: `POST /mcp`.
const ROUTES: &[(&str, &str)] = &[("POST", "/mcp")];

/// The P0 MCP stub router.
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
    let status = if known && !allowed { 405 } else { 404 };
    let body = jsonrpc_error(Value::Null, -32601, "method not found");
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::NOT_FOUND);
    (status, axum::Json(body)).into_response()
}
