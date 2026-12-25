//! MCP plane: `rmcp` 3.17 Streamable HTTP server at `/mcp` (MCP revision 2026-07-28,
//! stateless, any key unless `[mcp] require_token = true` (D211); data-shapes §7, D32,
//! D41, D47, D63, D64, D70, D75, D79, D104, D105).

pub mod hosts;
pub mod server;
pub mod skills;
pub mod tools;

use std::path::PathBuf;
use std::sync::Arc;

use atomic_router_catalog::Catalog;
use atomic_router_control::Control;
use atomic_router_provider_host::ProviderHost;
use atomic_router_shared::error::jsonrpc_error;
use atomic_router_telemetry::Telemetry;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use rmcp::transport::streamable_http_server::StreamableHttpServerConfig;
use rmcp::transport::streamable_http_server::StreamableHttpService;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use serde_json::Value;

use crate::hosts::HostAllowlist;
use crate::server::McpServer;

/// Timeouts and limits the MCP plane needs (data-shapes §2/§6/§7).
#[derive(Debug, Clone)]
pub struct McpConfig {
    pub tool_run_ms: u64,
    pub media_ms: u64,
    pub total_ms: u64,
    pub refresh_min_interval_ms: u64,
    pub body_limit_bytes: usize,
    /// `[mcp] reveal_secrets`: `admin_settings_list reveal=true` over MCP returns plaintext
    /// secrets without the admin bearer token (D135).
    pub reveal_secrets: bool,
    /// `[mcp] require_token` (D211): every `/mcp` request must carry one of
    /// `[auth] data_tokens` as `Authorization: Bearer <token>` or `x-api-key`.
    pub require_token: bool,
    /// `[auth] data_tokens` values checked when `require_token` is true (D211).
    pub data_tokens: Vec<String>,
    /// The Host-header allowlist derived from `listen.mcp` + `[mcp] allowed_hosts` (D135).
    pub host_allowlist: HostAllowlist,
}

/// Shared MCP-plane state built by the composition root.
pub struct McpState {
    pub catalog: Arc<Catalog>,
    pub control: Arc<Control>,
    pub host: Arc<ProviderHost>,
    pub telemetry: Arc<Telemetry>,
    pub config: McpConfig,
    pub managed_dir: PathBuf,
}

/// The request id allocated for one `tools/call` response (`X-Request-Id`, D68, D105).
#[derive(Clone)]
pub(crate) struct McpRequestId(pub String);

/// The MCP listener router: Streamable HTTP at `/mcp`, JSON-RPC 404/405 envelopes, and the
/// per-`tools/call` request id allocation.
pub fn router(state: Arc<McpState>) -> Router {
    // rmcp's own Host guard is disabled; the middleware below applies the router's policy
    // (loopback + bound address + `[mcp] allowed_hosts` + wildcard IP literals, D135).
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .disable_allowed_hosts()
        .with_max_request_body_bytes(state.config.body_limit_bytes.max(1));
    let factory_state = state.clone();
    let service: StreamableHttpService<McpServer, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(McpServer::new(factory_state.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    Router::new()
        .route_service("/mcp", service.clone())
        .route_service("/mcp/", service)
        .route("/healthz", axum::routing::get(healthz))
        .route("/readyz", axum::routing::get(readyz))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            request_id_middleware,
        ))
        .fallback(fallback)
        .with_state(state)
}

/// `GET /healthz` on the MCP listener: `{"status":"ok"}` without auth (D136).
async fn healthz() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"status":"ok"}"#,
    )
        .into_response()
}

/// `GET /readyz` on the MCP listener: the database answers a trivial query (D136).
async fn readyz(State(state): State<Arc<McpState>>) -> Response {
    if state.control.ready() {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"ready"}"#,
        )
            .into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"not_ready"}"#,
        )
            .into_response()
    }
}

fn jsonrpc_response(status: StatusCode, code: i64, message: &str) -> Response {
    (
        status,
        axum::Json(jsonrpc_error(Value::Null, code, message)),
    )
        .into_response()
}

fn method_not_allowed() -> Response {
    let mut response = jsonrpc_response(
        StatusCode::METHOD_NOT_ALLOWED,
        -32601,
        "Method Not Allowed: the atomic-router MCP endpoint is stateless Streamable HTTP and accepts POST JSON-RPC requests only; POST to /mcp with Accept: application/json, text/event-stream",
    );
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST"));
    response
}

async fn fallback() -> Response {
    jsonrpc_response(StatusCode::NOT_FOUND, -32601, "method not found")
}

/// True when the JSON-RPC body is a `tools/call` request (rmcp's Streamable HTTP
/// transport accepts one JSON-RPC message per POST, not batches).
fn is_tools_call(value: &Value) -> bool {
    value.get("method").and_then(Value::as_str) == Some("tools/call")
}

/// Buffers the `/mcp` POST body to detect `tools/call`, allocates a UUIDv7 for it (visible
/// to the handler through the HTTP request extensions) and sets `X-Request-Id` on the
/// response. Non-POST methods on `/mcp` (and `/mcp/`) answer 405 with `Allow: POST` and a
/// human JSON-RPC `-32601` message (stateless server: no server-initiated GET stream,
/// D107, D204); `/mcp/` POST requests are treated as `/mcp`; other paths pass through to
/// the 404 fallback.
async fn request_id_middleware(
    State(state): State<Arc<McpState>>,
    request: Request,
    next: Next,
) -> Response {
    // `/mcp/` is the same endpoint as `/mcp` (D204).
    if !matches!(request.uri().path(), "/mcp" | "/mcp/") {
        return next.run(request).await;
    }
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.as_str().to_string()));
    let Some(host) = host else {
        return (StatusCode::BAD_REQUEST, "Bad Request: missing Host header").into_response();
    };
    if !state.config.host_allowlist.allows(Some(&host)) {
        tracing::warn!(
            host = %host,
            "mcp request rejected: Host header is not allowed"
        );
        return (
            StatusCode::FORBIDDEN,
            "Forbidden: Host header is not allowed",
        )
            .into_response();
    }
    // `[mcp] require_token` (D211): every `/mcp` request (`initialize` included) must
    // carry one of `[auth] data_tokens` as `Authorization: Bearer <token>` or `x-api-key`.
    if state.config.require_token {
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::to_string)
            .or_else(|| {
                request
                    .headers()
                    .get("x-api-key")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string)
            });
        let authorized = presented.as_deref().is_some_and(|token| {
            state.config.data_tokens.iter().any(|allowed| {
                atomic_router_shared::auth::constant_time_eq(allowed.as_bytes(), token.as_bytes())
            })
        });
        if !authorized {
            let error = atomic_router_shared::error::RouterError::new(
                atomic_router_shared::error::ErrorKind::Unauthorized,
                "MCP endpoint requires a configured token: Authorization: Bearer <token> or x-api-key: <token>",
            );
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(error.openai_envelope()),
            )
                .into_response();
        }
    }
    if request.method() != Method::POST {
        return method_not_allowed();
    }
    let limit = state.config.body_limit_bytes.max(1);
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, limit).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return jsonrpc_response(StatusCode::PAYLOAD_TOO_LARGE, -32600, "payload too large");
        }
    };
    let request_id = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(is_tools_call)
        .map(|_| uuid::Uuid::now_v7().to_string());
    let mut request = Request::from_parts(parts, Body::from(bytes));
    if let Some(id) = &request_id {
        request.extensions_mut().insert(McpRequestId(id.clone()));
    }
    let mut response = next.run(request).await;
    if let Some(id) = request_id
        && let Ok(value) = HeaderValue::from_str(&id)
    {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}
