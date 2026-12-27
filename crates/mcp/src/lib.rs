//! MCP plane: `rmcp` 3.17 Streamable HTTP server at `/mcp` (MCP revision 2026-07-28,
//! stateless, any key unless `[mcp] require_token = true` (D211); data-shapes §7, D32,
//! D41, D47, D63, D64, D70, D75, D79, D104, D105).

pub mod hosts;
pub mod server;
pub mod skills;
pub mod tools;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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
    /// Overall `tools/call` deadline (`None` = unlimited when `[timeouts] total_ms = 0`).
    pub total_ms: Option<u64>,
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
    /// Spend cap and period applied to catalog `tools/call` entries too (S-01, D141).
    pub budget_usd: f64,
    pub budget_period: String,
    /// `[limits] rate_limit_rpm` applied to `/mcp` (S-06; per presented token, `anonymous`
    /// bucket when absent).
    pub rate_limit_rpm: u64,
    /// `[cors] allowed_origins` honoured on `/mcp` (S-06): preflight + response headers.
    pub allowed_origins: Vec<String>,
}

/// Fixed one-minute window counter for `/mcp` (same shape as the data-plane limiter).
#[derive(Debug, Default)]
pub struct McpRateLimiter {
    window: i64,
    counts: HashMap<String, u64>,
}

impl McpRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn check(&mut self, key: &str, limit: u64, now_ms: i64) -> Result<(), u64> {
        let window = now_ms.div_euclid(60_000);
        if window != self.window {
            self.window = window;
            self.counts.clear();
        }
        let count = self.counts.entry(key.to_string()).or_insert(0);
        if *count >= limit {
            let window_end_ms = (window + 1) * 60_000;
            let remaining_ms = (window_end_ms - now_ms).max(1);
            Err(((remaining_ms + 999) / 1000).max(1) as u64)
        } else {
            *count += 1;
            Ok(())
        }
    }
}

fn cors_value(allowed_origins: &[String], origin: Option<&str>) -> Option<String> {
    let origin = origin?;
    if allowed_origins.iter().any(|allowed| allowed == "*") {
        return Some("*".to_string());
    }
    allowed_origins
        .iter()
        .find(|allowed| allowed.as_str() == origin)
        .map(|_| origin.to_string())
}

fn with_cors(allowed_origins: &[String], origin: Option<&str>, mut response: Response) -> Response {
    if allowed_origins.is_empty() {
        return response;
    }
    if let Some(value) = cors_value(allowed_origins, origin)
        && let Ok(value) = HeaderValue::from_str(&value)
    {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
}

fn preflight(allowed_origins: &[String], origin: Option<&str>) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "authorization, content-type, anthropic-version, x-api-key, mcp-protocol-version",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(value) = cors_value(allowed_origins, origin)
        && let Ok(value) = HeaderValue::from_str(&value)
    {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    response
}

/// Shared MCP-plane state built by the composition root.
pub struct McpState {
    pub catalog: Arc<Catalog>,
    pub control: Arc<Control>,
    pub host: Arc<ProviderHost>,
    pub telemetry: Arc<Telemetry>,
    pub config: McpConfig,
    pub managed_dir: PathBuf,
    /// Fixed-window limiter for `/mcp` (`rate_limit_rpm`, S-06).
    pub rate_limiter: Mutex<McpRateLimiter>,
    /// Generation-keyed plugin-skills snapshot (D268): `(catalog_generation, skills)`.
    pub skills_cache: Mutex<Option<(u64, Arc<Vec<rmcp::model::Skill>>)>>,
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
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let allowed_origins = state.config.allowed_origins.clone();
    let cors = |response: Response| with_cors(&allowed_origins, origin.as_deref(), response);
    // S-06: opt-in CORS preflight (carries no Authorization), answered before auth.
    if request.method() == Method::OPTIONS && !state.config.allowed_origins.is_empty() {
        return cors(preflight(&state.config.allowed_origins, origin.as_deref()));
    }
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.as_str().to_string()));
    let Some(host) = host else {
        return cors((StatusCode::BAD_REQUEST, "Bad Request: missing Host header").into_response());
    };
    if !state.config.host_allowlist.allows(Some(&host)) {
        tracing::warn!(
            host = %host,
            "mcp request rejected: Host header is not allowed"
        );
        return cors(
            (
                StatusCode::FORBIDDEN,
                "Forbidden: Host header is not allowed",
            )
                .into_response(),
        );
    }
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
    // S-06: `[limits] rate_limit_rpm` applies to `/mcp` too, keyed by the presented token
    // (or the `anonymous` bucket when none is presented).
    if state.config.rate_limit_rpm > 0 {
        let key = presented.as_deref().unwrap_or("anonymous");
        let verdict = state
            .rate_limiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .check(key, state.config.rate_limit_rpm, crate::now_ms());
        if let Err(retry_after_s) = verdict {
            let error = atomic_router_shared::error::RouterError::new(
                atomic_router_shared::error::ErrorKind::RateLimited,
                format!(
                    "rate limit exceeded: {} requests per minute",
                    state.config.rate_limit_rpm
                ),
            )
            .with_details(serde_json::json!({ "limit": "rate_limit_rpm" }));
            let mut response = cors(
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(error.openai_envelope()),
                )
                    .into_response(),
            );
            if let Ok(value) = HeaderValue::from_str(&retry_after_s.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            return response;
        }
    }
    // `[mcp] require_token` (D211): every `/mcp` request (`initialize` included) must
    // carry one of `[auth] data_tokens` as `Authorization: Bearer <token>` or `x-api-key`.
    if state.config.require_token {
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
            return cors(
                (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(error.openai_envelope()),
                )
                    .into_response(),
            );
        }
    }
    if request.method() != Method::POST {
        return cors(method_not_allowed());
    }
    let limit = state.config.body_limit_bytes.max(1);
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, limit).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return cors(jsonrpc_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                -32600,
                "payload too large",
            ));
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
    cors(response)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
