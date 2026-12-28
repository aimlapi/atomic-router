//! Shared test double: one fake upstream axum server per test binary, bound once on
//! `127.0.0.1:0` via `OnceLock` (D98, D107).
//!
//! Each test uses a base path `/t/<id>` and passes its URL
//! (`http://127.0.0.1:<port>/t/<id>`) as the test plugin's `upstream_url`. Under the base
//! path it serves `GET /install` (200 `{}` or a toggled failure) and `POST /{surface}` for
//! the canonical surface tokens with per-test scripted responses and recorded payloads;
//! `GET /realtime` accepts the module's WebSocket; the GitHub release asset path serves
//! the test-plugin wasm for the offline `github:` install test.

#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

/// The test-plugin wasm path: `ATOMIC_ROUTER_TEST_PLUGIN` if set, else
/// `<repo>/target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`.
pub fn test_plugin_wasm_path() -> PathBuf {
    if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_PLUGIN") {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release/atomic_router_test_plugin.wasm")
}

/// The test-plugin wasm bytes; fails with the build command when the wasm is missing.
pub fn test_plugin_wasm_bytes() -> Vec<u8> {
    let path = test_plugin_wasm_path();
    std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "test plugin wasm missing at {} ({error}); build it with:\n  cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin",
            path.display()
        )
    })
}

#[derive(Default)]
struct BaseState {
    install_status: u16,
    install_hits: usize,
    queues: HashMap<String, VecDeque<String>>,
    recorded: HashMap<String, Vec<Value>>,
    delays: HashMap<String, Duration>,
    realtime_refusal: Option<(u16, String)>,
    realtime_close: bool,
}

struct ServerState {
    bases: Mutex<HashMap<String, BaseState>>,
    github_auth: Mutex<Vec<Option<String>>>,
    github_status: Mutex<u16>,
    github_latest_tag: Mutex<String>,
}

static SERVER: OnceLock<(String, Arc<ServerState>)> = OnceLock::new();

fn server() -> &'static (String, Arc<ServerState>) {
    SERVER.get_or_init(|| {
        let state = Arc::new(ServerState {
            bases: Mutex::new(HashMap::new()),
            github_auth: Mutex::new(Vec::new()),
            github_status: Mutex::new(0),
            github_latest_tag: Mutex::new("v1".to_string()),
        });
        let app: Router = Router::new()
            .route("/t/{id}/install", get(install_handler))
            .route("/t/{id}/{surface}", get(surface_get).post(surface_post))
            .route(
                "/{org}/{repo}/releases/download/{tag}/{asset}",
                get(github_asset),
            )
            .route("/{org}/{repo}/releases/latest", get(github_latest))
            .route("/{org}/{repo}/releases.atom", get(github_atom))
            .route("/{org}/{repo}/releases/tag/{tag}", get(github_tag_page))
            .with_state(state.clone());
        let std_listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind fake upstream listener");
        std_listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let addr = std_listener.local_addr().expect("fake upstream addr");
        std::thread::Builder::new()
            .name("fake-upstream".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("fake upstream runtime");
                runtime.block_on(async move {
                    let listener =
                        tokio::net::TcpListener::from_std(std_listener).expect("tokio listener");
                    axum::serve(listener, app)
                        .await
                        .expect("fake upstream serve");
                });
            })
            .expect("spawn fake upstream thread");
        (format!("http://{addr}"), state)
    })
}

/// Loopback `/install` stub on the test plugin's default upstream (`127.0.0.1:18080`)
/// answering `200 {}`. The port is fixed by the test plugin's `upstream_url` default
/// (`http://127.0.0.1:18080`); a bind failure panics with the port and OS error instead of
/// silently leaving the stub down (F10). Call once per test binary (wrapped in `OnceLock`
/// by the caller); a previous binary's stub is released when the process exits.
pub fn spawn_install_stub(label: &str) -> std::net::SocketAddr {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 18080));
    let mut last_error = None;
    for _ in 0..100 {
        match std::net::TcpListener::bind(addr) {
            Ok(listener) => {
                listener.set_nonblocking(true).expect("nonblocking stub");
                let bound = listener.local_addr().expect("stub addr");
                std::thread::Builder::new()
                    .name(format!("{label}-install-stub"))
                    .spawn(move || {
                        let runtime = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .expect("stub runtime");
                        runtime.block_on(async move {
                            let listener = tokio::net::TcpListener::from_std(listener)
                                .expect("tokio stub listener");
                            let app = axum::Router::new().route(
                                "/install",
                                axum::routing::get(|| async { axum::Json(json!({})) }),
                            );
                            let _ = axum::serve(listener, app).await;
                        });
                    })
                    .expect("spawn install stub thread");
                return bound;
            }
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    panic!(
        "cannot bind the test plugin's default upstream stub on 127.0.0.1:18080 ({}) — another process is using the port: {}",
        label,
        last_error.expect("bind error")
    );
}

/// The fake upstream's base URL (`http://127.0.0.1:<port>`).
pub fn base_url() -> String {
    server().0.clone()
}

/// The per-test base path URL (`http://127.0.0.1:<port>/t/<id>`).
pub fn base(id: &str) -> String {
    format!("{}/t/{id}", base_url())
}

/// Toggles the `GET /install` status for base `id` (200 by default; 500 fails the hook).
pub fn set_install_status(id: &str, status: u16) {
    let (_, state) = server();
    let mut bases = state.bases.lock().unwrap();
    bases.entry(id.to_string()).or_default().install_status = status;
}

/// Clears the recorded GitHub request `Authorization` headers (D152 tests).
pub fn clear_github_requests() {
    let (_, state) = server();
    state.github_auth.lock().unwrap().clear();
}

/// Every `Authorization` header (present or absent) seen on GitHub asset requests in
/// order.
pub fn github_auth_headers() -> Vec<Option<String>> {
    let (_, state) = server();
    state.github_auth.lock().unwrap().clone()
}

/// Sets the status returned by GitHub asset downloads (`0` = 200 wasm; e.g. 404).
pub fn set_github_status(status: u16) {
    let (_, state) = server();
    *state.github_status.lock().unwrap() = status;
}

/// The tag `/releases/latest` redirects to (default `v1`).
pub fn set_github_latest_tag(tag: &str) {
    let (_, state) = server();
    *state.github_latest_tag.lock().unwrap() = tag.to_string();
}

/// How many `GET /install` requests base `id` received.
pub fn install_hits(id: &str) -> usize {
    let (_, state) = server();
    let bases = state.bases.lock().unwrap();
    bases.get(id).map(|entry| entry.install_hits).unwrap_or(0)
}

/// Scripts the next response body for `surface` under base `id` (a JSON envelope or a
/// chat event stream, newline-delimited).
pub fn script_surface(id: &str, surface: &str, body: impl Into<String>) {
    let (_, state) = server();
    let mut bases = state.bases.lock().unwrap();
    bases
        .entry(id.to_string())
        .or_default()
        .queues
        .entry(surface.to_string())
        .or_default()
        .push_back(body.into());
}

/// Makes the fake upstream refuse the next realtime WS upgrade for base `id` with
/// `status` and `body` (e.g. 403 + an upstream error envelope) instead of upgrading.
pub fn set_realtime_refusal(id: &str, status: u16, body: &str) {
    let (_, state) = server();
    let mut bases = state.bases.lock().unwrap();
    bases.entry(id.to_string()).or_default().realtime_refusal = Some((status, body.to_string()));
}

/// Scripts server-pushed OpenAI Realtime events for base `id`: the fake upstream sends
/// them as text frames right after the module's WS upgrade, then keeps echoing.
pub fn script_realtime(id: &str, messages: &[&str]) {
    for message in messages {
        script_surface(id, "realtime", *message);
    }
}

/// Makes the fake upstream close the realtime WS right after sending any scripted events
/// (a clean peer close; with no scripted event this ends the session before the first
/// event).
pub fn set_realtime_close(id: &str) {
    let (_, state) = server();
    let mut bases = state.bases.lock().unwrap();
    bases.entry(id.to_string()).or_default().realtime_close = true;
}

/// Delays the response of `surface` under base `id` by `delay` (recorded payloads are
/// kept; used by the media/tool deadline tests).
pub fn set_surface_delay(id: &str, surface: &str, delay: Duration) {
    let (_, state) = server();
    let mut bases = state.bases.lock().unwrap();
    bases
        .entry(id.to_string())
        .or_default()
        .delays
        .insert(surface.to_string(), delay);
}

/// Payloads received by base `id` on `POST /{surface}`.
pub fn recorded_payloads(id: &str, surface: &str) -> Vec<Value> {
    let (_, state) = server();
    let bases = state.bases.lock().unwrap();
    bases
        .get(id)
        .and_then(|entry| entry.recorded.get(surface))
        .cloned()
        .unwrap_or_default()
}

async fn install_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let mut bases = state.bases.lock().unwrap();
    let entry = bases.entry(id).or_default();
    entry.install_hits += 1;
    let status = if entry.install_status == 0 {
        200
    } else {
        entry.install_status
    };
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(json!({})),
    )
        .into_response()
}

fn default_body(surface: &str, request: &Value) -> (String, &'static str) {
    let json_type = "application/json";
    match surface {
        "chat" => {
            if request.get("stream").and_then(Value::as_bool).unwrap_or(false) {
                (
                    [
                        r#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"hello"}"#,
                        r#"{"schema":"atomic-router.chat.event/v1","type":"usage","input_tokens":1,"output_tokens":1,"cached_input_tokens":0,"measures":{}}"#,
                        r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"stop"}"#,
                    ]
                    .join("\n")
                        + "\n",
                    "application/x-ndjson",
                )
            } else {
                (
                    json!({
                        "schema": "atomic-router.chat.response/v1",
                        "message": {"role": "assistant", "content": [{"type": "text", "text": "hello"}]},
                        "finish_reason": "stop",
                        "usage": {"input_tokens": 1, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}}
                    })
                    .to_string(),
                    json_type,
                )
            }
        }
        "decision" => (
            json!({
                "schema": "atomic-router.decision.response/v1",
                "answers": [],
                "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"requests": 1}}
            })
            .to_string(),
            json_type,
        ),
        "embedding" => (
            json!({
                "schema": "atomic-router.embedding.response/v1",
                "embeddings": [[0.1, 0.2]],
                "usage": {"input_tokens": 1, "output_tokens": 0, "cached_input_tokens": 0, "measures": {}}
            })
            .to_string(),
            json_type,
        ),
        "audio_tts" => (
            json!({
                "schema": "atomic-router.audio_tts.response/v1",
                "audio_base64": "",
                "mime": "audio/mpeg",
                "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
            })
            .to_string(),
            json_type,
        ),
        "audio_stt" => (
            json!({
                "schema": "atomic-router.audio_stt.response/v1",
                "text": "hello",
                "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
            })
            .to_string(),
            json_type,
        ),
        "tool" | "media" => (
            json!({
                "schema": "atomic-router.opaque.response/v1",
                "content": [{"type": "text", "text": "ok"}],
                "is_error": false,
                "usage": {"measures": {"calls": 1}}
            })
            .to_string(),
            json_type,
        ),
        _ => (
            json!({"error": {"code": "not_found", "message": "unknown surface"}}).to_string(),
            json_type,
        ),
    }
}

async fn surface_post(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, surface)): AxumPath<(String, String)>,
    body: axum::body::Bytes,
) -> Response {
    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (body, content_type, delay) = {
        let mut bases = state.bases.lock().unwrap();
        let entry = bases.entry(id).or_default();
        entry
            .recorded
            .entry(surface.clone())
            .or_default()
            .push(request.clone());
        let scripted = entry
            .queues
            .get_mut(&surface)
            .and_then(|queue| queue.pop_front());
        let delay = entry.delays.get(&surface).copied().unwrap_or_default();
        let (body, content_type) = match scripted {
            Some(body) => {
                let content_type = if surface == "chat"
                    && (!body.trim_start().starts_with('{') || body.lines().count() > 1)
                {
                    "application/x-ndjson"
                } else {
                    "application/json"
                };
                (body, content_type)
            }
            None => default_body(&surface, &request),
        };
        (body, content_type, delay)
    };
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, content_type)],
        body,
    )
        .into_response()
}

async fn surface_get(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, surface)): AxumPath<(String, String)>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    if surface != "realtime" {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": {"code": "not_found", "message": "unknown surface"}})),
        )
            .into_response();
    }
    let (scripted, delay, close): (Vec<String>, Duration, bool) = {
        let mut bases = state.bases.lock().unwrap();
        let entry = bases.entry(id).or_default();
        if let Some((status, body)) = entry.realtime_refusal.take() {
            return (
                StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                [(axum::http::header::CONTENT_TYPE, "application/json")],
                body,
            )
                .into_response();
        }
        let scripted = entry
            .queues
            .get_mut("realtime")
            .map(|queue| queue.drain(..).collect())
            .unwrap_or_default();
        let delay = entry.delays.get("realtime").copied().unwrap_or_default();
        (scripted, delay, entry.realtime_close)
    };
    ws.on_upgrade(move |mut socket| async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        for text in scripted {
            if socket
                .send(axum::extract::ws::Message::Text(text.into()))
                .await
                .is_err()
            {
                return;
            }
        }
        if close {
            let _ = socket.send(axum::extract::ws::Message::Close(None)).await;
            return;
        }
        while let Some(Ok(message)) = socket.recv().await {
            let _ = socket.send(message).await;
        }
    })
    .into_response()
}

/// The release tag whose GitHub asset paths serve the `crates/update` signing fixtures
/// (`SHA256SUMS`, `SHA256SUMS.minisig` and the platform tarball) instead of the wasm.
pub const UPDATE_FIXTURE_TAG: &str = "v9.9.9";

/// The test-only minisign public key matching the update fixtures.
pub const TEST_UPDATE_PUBKEY: &str = "untrusted comment: minisign public key 7DCD249CEBF0FF6C\nRWRs//DrnCTNffNX8hNlE4LRmsOVV18yjy5B6+NoFNo1+jGarQAaIEDb\n";

/// The platform asset name the update fixtures are signed for.
pub fn update_asset() -> String {
    atomic_router_update::current_asset()
        .expect("tests must run on a shipped target")
        .to_string()
}

async fn github_asset(
    State(state): State<Arc<ServerState>>,
    AxumPath((_org, _repo, tag, asset)): AxumPath<(String, String, String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    state.github_auth.lock().unwrap().push(auth);
    let status = *state.github_status.lock().unwrap();
    if status != 0 {
        return (
            StatusCode::from_u16(status).unwrap_or(StatusCode::NOT_FOUND),
            "not found",
        )
            .into_response();
    }
    if tag == UPDATE_FIXTURE_TAG {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../update/tests/fixtures");
        let name = if asset == "SHA256SUMS" {
            Some(format!("sums-{}", update_asset()))
        } else if asset == "SHA256SUMS.minisig" {
            Some(format!("sums-{}.minisig", update_asset()))
        } else if asset == update_asset() {
            Some("asset.tar.gz".to_string())
        } else {
            None
        };
        if let Some(name) = name
            && let Ok(bytes) = std::fs::read(fixtures.join(&name))
        {
            return (
                [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
                bytes,
            )
                .into_response();
        }
    }
    let bytes = test_plugin_wasm_bytes();
    (
        [(axum::http::header::CONTENT_TYPE, "application/wasm")],
        bytes,
    )
        .into_response()
}

async fn github_latest(
    State(state): State<Arc<ServerState>>,
    AxumPath((org, repo)): AxumPath<(String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    state.github_auth.lock().unwrap().push(auth);
    let tag = state.github_latest_tag.lock().unwrap().clone();
    (
        StatusCode::FOUND,
        [(
            axum::http::header::LOCATION,
            format!("/{org}/{repo}/releases/tag/{tag}"),
        )],
    )
        .into_response()
}

async fn github_atom(
    State(state): State<Arc<ServerState>>,
    AxumPath((org, repo)): AxumPath<(String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    state.github_auth.lock().unwrap().push(auth);
    let tag = state.github_latest_tag.lock().unwrap().clone();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><feed xmlns=\"http://www.w3.org/2005/Atom\"><entry><id>tag:github.com,2008:Repository/1/{tag}</id><link rel=\"alternate\" type=\"text/html\" href=\"https://github.com/{org}/{repo}/releases/tag/{tag}\"/><title>{tag}</title></entry></feed>"
    );
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/atom+xml; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

async fn github_tag_page() -> Response {
    (StatusCode::OK, "release").into_response()
}
