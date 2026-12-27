//! The admin UI: the embedded SolidJS SPA (`ui/dist`) served on the admin listener next to
//! `/api/v1/admin/*` (D131, D132).
//!
//! `admin_listener` composes two routers: every path under `/api` goes to `control`'s
//! REST router unchanged (bearer auth, 404/405 admin envelopes), everything else is served
//! from the embedded `ui/dist` — hashed assets under `/assets/*` (immutable), root files
//! like `/favicon.svg`, and the SPA `index.html` for `/` and every other GET client route.

use std::sync::Arc;
use std::time::Instant;

use atomic_router_control::Control;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use include_dir::{Dir, File, include_dir};
use tower::ServiceExt;

/// The committed Vite build output (`ui/dist`) embedded at compile time.
static DIST: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../ui/dist");

const INDEX_PATH: &str = "index.html";

const NOT_FOUND_BODY: &str = r#"{"error":{"code":"not_found","message":"not found"}}"#;
const METHOD_NOT_ALLOWED_BODY: &str =
    r#"{"error":{"code":"method_not_allowed","message":"method not allowed"}}"#;
const INTERNAL_BODY: &str =
    r#"{"error":{"code":"internal","message":"embedded index.html is missing"}}"#;

/// The admin listener router: `/healthz`, `/readyz`, `/metrics` (no auth, D136), `/api` →
/// control's REST router, everything else → the SPA. `started` feeds the uptime metric.
pub fn admin_listener(control: Arc<Control>, started: Instant) -> Router {
    let state = Listener {
        api: atomic_router_control::router(control.clone()),
        ui: router(),
        control,
        started,
    };
    Router::new()
        .route("/healthz", axum::routing::get(healthz))
        .route("/readyz", axum::routing::get(readyz))
        .route("/metrics", axum::routing::get(metrics))
        .route("/oauth/callback", axum::routing::get(oauth_callback))
        .fallback(dispatch)
        .with_state(state)
}

#[derive(Clone)]
struct Listener {
    api: Router,
    ui: Router,
    control: Arc<Control>,
    started: Instant,
}

const HEALTHY_BODY: &str = r#"{"status":"ok"}"#;
const READY_BODY: &str = r#"{"status":"ready"}"#;
const NOT_READY_BODY: &str = r#"{"status":"not_ready"}"#;
const METRICS_ERROR_BODY: &str =
    r#"{"error":{"code":"internal","message":"metrics query failed"}}"#;

/// `GET /healthz`: liveness JSON without auth; never the SPA fallback (D136).
async fn healthz() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        HEALTHY_BODY,
    )
        .into_response()
}

/// `GET /readyz`: readiness JSON (`503` when the database cannot be read), no auth (D136).
async fn readyz(State(listener): State<Listener>) -> Response {
    if listener.control.ready() {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            READY_BODY,
        )
            .into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            NOT_READY_BODY,
        )
            .into_response()
    }
}

/// `GET /metrics`: Prometheus text exposition without auth (aggregate counters only, no
/// secrets), never the SPA fallback (D136).
async fn metrics(State(listener): State<Listener>) -> Response {
    match listener
        .control
        .prometheus_metrics(listener.started.elapsed().as_secs_f64())
    {
        Ok(body) => (
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            [(header::CONTENT_TYPE, "application/json")],
            METRICS_ERROR_BODY,
        )
            .into_response(),
    }
}

/// `GET /oauth/callback` (no bearer, D271): the loopback OAuth redirect target on the
/// admin listener. Renders a small HTML page (200 success, 400 failure, 404 unknown state);
/// never token material and never the SPA.
async fn oauth_callback(State(listener): State<Listener>, request: Request) -> Response {
    // S6: accept only loopback hosts or the configured `[oauth] redirect_uri` host.
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("127.0.0.1");
    let allowed = match &listener.control.oauth {
        Some(manager) => manager.callback_host_allowed(host),
        None => {
            let hostname = host.split(':').next().unwrap_or(host);
            matches!(hostname, "localhost" | "127.0.0.1" | "[::1]" | "::1")
        }
    };
    if !allowed {
        return (
            StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<!doctype html><html><body><h1>Sign-in failed</h1><p>Unexpected Host header.</p></body></html>",
        )
            .into_response();
    }
    let query = request.uri().query().unwrap_or("").to_string();
    let outcome = listener.control.oauth_callback(&query).await;
    let status = StatusCode::from_u16(outcome.status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        outcome.html,
    )
        .into_response()
}

/// `/api/v1/admin` (exact or prefix) is `control`'s REST surface; any other `/api/...` path
/// is an unknown API path and stays a JSON 404 (never the SPA fallback).
fn is_admin_api_path(path: &str) -> bool {
    path == "/api/v1/admin" || path.starts_with("/api/v1/admin/")
}

fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

async fn dispatch(
    axum::extract::State(listener): axum::extract::State<Listener>,
    request: Request,
) -> Response {
    let target = if is_admin_api_path(request.uri().path()) {
        listener.api.clone()
    } else {
        listener.ui.clone()
    };
    target
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {})
}

/// The static SPA router: `GET /`, `GET /assets/{*path}`, root files, and the SPA fallback.
pub fn router() -> Router {
    Router::new()
        .route("/", axum::routing::get(index))
        .route("/assets/{*path}", axum::routing::get(asset))
        .route("/favicon.svg", axum::routing::get(root_file))
        .route("/favicon.ico", axum::routing::get(root_file))
        .fallback(spa_fallback)
        .method_not_allowed_fallback(method_not_allowed)
}

/// Wrong method on a matched SPA route (`/`, `/assets/*`, `/favicon.*`) → JSON 405.
async fn method_not_allowed() -> Response {
    json_error(StatusCode::METHOD_NOT_ALLOWED, METHOD_NOT_ALLOWED_BODY)
}

async fn index() -> Response {
    index_response()
}

async fn root_file(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    match lookup(path) {
        Some(file) => file_response(file, "public, max-age=3600"),
        None => json_error(StatusCode::NOT_FOUND, NOT_FOUND_BODY),
    }
}

async fn asset(request: Request) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    match lookup(path) {
        Some(file) => file_response(file, "public, max-age=31536000, immutable"),
        None => json_error(StatusCode::NOT_FOUND, NOT_FOUND_BODY),
    }
}

/// Any non-API path that is not a static route: GET/HEAD gets `index.html` (client routes),
/// anything else is a JSON 405; unknown `/api/...` paths stay JSON 404 (never the SPA).
async fn spa_fallback(request: Request) -> Response {
    if is_api_path(request.uri().path()) {
        let status = if request.method() == axum::http::Method::GET
            || request.method() == axum::http::Method::HEAD
        {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::METHOD_NOT_ALLOWED
        };
        let body = if status == StatusCode::NOT_FOUND {
            NOT_FOUND_BODY
        } else {
            METHOD_NOT_ALLOWED_BODY
        };
        return json_error(status, body);
    }
    match request.method().as_str() {
        "GET" | "HEAD" => {
            // Any other committed file under `ui/dist` (e.g. `/fonts/*` referenced by the
            // embedded CSS) is served from the embedded dist; unknown paths stay SPA routes.
            if let Some(file) = lookup(request.uri().path().trim_start_matches('/')) {
                file_response(file, "public, max-age=3600")
            } else {
                index_response()
            }
        }
        _ => json_error(StatusCode::METHOD_NOT_ALLOWED, METHOD_NOT_ALLOWED_BODY),
    }
}

fn index_response() -> Response {
    match lookup(INDEX_PATH) {
        Some(file) => file_response(file, "no-cache"),
        None => json_error(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_BODY),
    }
}

/// Looks up an embedded file, rejecting traversal components and absolute paths.
fn lookup(path: &str) -> Option<&'static File<'static>> {
    if path.is_empty()
        || path.starts_with('/')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    DIST.get_file(path)
}

fn file_response(file: &'static File<'static>, cache_control: &'static str) -> Response {
    let mut response = Response::new(Body::from(file.contents()));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(content_type(file.path().to_string_lossy().as_ref())),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static(cache_control),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    response
}

fn json_error(status: StatusCode, body: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// Extension → content type for the files Vite emits into `ui/dist`.
pub fn content_type(path: &str) -> &'static str {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
