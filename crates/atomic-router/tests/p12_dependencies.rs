//! P12 (D148): plugin dependencies — `call-plugin`, install resolution, attribution,
//! admin remove guard/views, conformance fixtures, boot repair.

mod harness;
mod support;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use atomic_router_shared::naming;
use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::routing::get;
use harness::Harness;
use serde_json::{Value, json};

const DEP_LITERAL: &str = "local:atomic_router_test_dep_plugin";

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn build_wasm(package: &str, features: Option<&str>, target_dir: &str, file: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut args = vec![
        "build".to_string(),
        "--release".to_string(),
        "--target".to_string(),
        "wasm32-wasip2".to_string(),
        "-p".to_string(),
        package.to_string(),
        "--target-dir".to_string(),
        target_dir.to_string(),
    ];
    if let Some(features) = features {
        args.push("--features".to_string());
        args.push(features.to_string());
    }
    let output = Command::new(cargo())
        .current_dir(&root)
        .args(&args)
        // A nested cargo under `cargo llvm-cov` inherits the coverage rustc wrapper, which
        // aborts for a crate that is not in the outer build (F8).
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_LLVM_COV")
        .env_remove("CARGO_LLVM_COV_TARGET_DIR")
        .env_remove("CARGO_LLVM_COV_BUILD_DIR")
        .env_remove("LLVM_PROFILE_FILE")
        .output()
        .expect("run cargo build");
    assert!(
        output.status.success(),
        "wasm build failed: {package} {features:?} ({})\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read(
        root.join(target_dir)
            .join("wasm32-wasip2/release")
            .join(file),
    )
    .expect("read fixture wasm")
}

fn dep_caller_wasm() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_DEP_CALLER") {
                return std::fs::read(path).expect("read dep-caller fixture");
            }
            build_wasm(
                "atomic-router-test-plugin",
                Some("dep-caller"),
                "target/p12-caller",
                "atomic_router_test_plugin.wasm",
            )
        })
        .clone()
}

fn dep_failure_wasm() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_DEP_FAILURE") {
                return std::fs::read(path).expect("read dep-failure fixture");
            }
            build_wasm(
                "atomic-router-test-plugin",
                Some("dep-failure"),
                "target/p12-failure",
                "atomic_router_test_plugin.wasm",
            )
        })
        .clone()
}

fn install_fail_wasm() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            build_wasm(
                "atomic-router-test-plugin",
                Some("install-fail"),
                "target/p12-install-fail",
                "atomic_router_test_plugin.wasm",
            )
        })
        .clone()
}

/// Loopback `/install` stub at the test-plugin's default upstream (127.0.0.1:18080) so
/// boot-default installs without settings pass their install hook.
fn ensure_install_stub() {
    static STUB: OnceLock<()> = OnceLock::new();
    STUB.get_or_init(|| {
        support::spawn_install_stub("p12");
    });
}

fn dep_plugin_wasm() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_DEP_PLUGIN") {
                return std::fs::read(path).expect("read dep-plugin fixture");
            }
            build_wasm(
                "atomic-router-test-dep-plugin",
                None,
                "target/p12-dep",
                "atomic_router_test_dep_plugin.wasm",
            )
        })
        .clone()
}

/// Same-length replacement of the fixture's dependency literal in the wasm bytes.
fn patch_dependency(wasm: &[u8], dependency_id: &str) -> Vec<u8> {
    assert_eq!(
        dependency_id.len(),
        DEP_LITERAL.len(),
        "replacement id must match the literal length: {dependency_id:?}"
    );
    let needle = DEP_LITERAL.as_bytes();
    let replacement = dependency_id.as_bytes();
    let mut out = wasm.to_vec();
    let mut index = 0;
    let mut replaced = 0;
    while index + needle.len() <= out.len() {
        if &out[index..index + needle.len()] == needle {
            out[index..index + needle.len()].copy_from_slice(replacement);
            replaced += 1;
            index += needle.len();
        } else {
            index += 1;
        }
    }
    assert!(replaced > 0, "dependency literal not found in fixture wasm");
    out
}

/// Pads `prefix + stem + .wasm` to the fixture literal length (35 bytes).
fn dep_id(prefix: &str, stem: &str) -> String {
    let mut id = format!("{prefix}{stem}");
    assert!(id.len() + 5 < DEP_LITERAL.len(), "prefix too long");
    id.push_str(&"x".repeat(DEP_LITERAL.len() - id.len() - 5));
    id.push_str(".wasm");
    assert_eq!(id.len(), DEP_LITERAL.len());
    id
}

fn asset_of(id: &str) -> String {
    id.rsplit(':').next().unwrap_or(id).to_string()
}

fn pid(id: &str) -> String {
    let mut out = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[derive(Default)]
struct StubState {
    assets: Mutex<HashMap<String, Vec<u8>>>,
    failing: Mutex<HashSet<String>>,
    latest: Mutex<HashMap<String, String>>,
    asset_hits: Mutex<Vec<(String, String, String, String)>>,
    latest_hits: Mutex<Vec<String>>,
}

struct Stub {
    base: String,
    state: Arc<StubState>,
}

impl Stub {
    fn new() -> Self {
        let state = Arc::new(StubState::default());
        let app = axum::Router::new()
            .route(
                "/{org}/{repo}/releases/download/{tag}/{asset}",
                get(asset_handler),
            )
            .route("/{org}/{repo}/releases/latest", get(latest_handler))
            .route("/{org}/{repo}/releases.atom", get(atom_handler))
            .route("/{org}/{repo}/releases/tag/{tag}", get(tag_handler))
            .route("/install", get(|| async { Json(json!({})) }))
            .fallback(fallback_handler)
            .with_state(state.clone());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub");
        listener.set_nonblocking(true).expect("nonblocking stub");
        let addr = listener.local_addr().expect("stub addr");
        std::thread::Builder::new()
            .name("p12-github-stub".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("stub runtime");
                runtime.block_on(async move {
                    let listener =
                        tokio::net::TcpListener::from_std(listener).expect("tokio listener");
                    let _ = axum::serve(listener, app).await;
                });
            })
            .expect("spawn stub");
        Self {
            base: format!("http://{addr}"),
            state,
        }
    }

    fn set_asset(&self, asset: &str, bytes: Vec<u8>) {
        self.state
            .assets
            .lock()
            .unwrap()
            .insert(asset.to_string(), bytes);
    }

    fn fail_asset(&self, asset: &str) {
        self.state.failing.lock().unwrap().insert(asset.to_string());
    }

    fn set_latest(&self, repo_path: &str, tag: &str) {
        self.state
            .latest
            .lock()
            .unwrap()
            .insert(repo_path.to_string(), tag.to_string());
    }

    fn asset_hits(&self) -> Vec<(String, String, String, String)> {
        self.state.asset_hits.lock().unwrap().clone()
    }

    fn latest_hits(&self) -> Vec<String> {
        self.state.latest_hits.lock().unwrap().clone()
    }
}

async fn asset_handler(
    State(state): State<Arc<StubState>>,
    AxPath((org, repo, tag, asset)): AxPath<(String, String, String, String)>,
) -> Response {
    state
        .asset_hits
        .lock()
        .unwrap()
        .push((org.clone(), repo.clone(), tag.clone(), asset.clone()));
    if state.failing.lock().unwrap().contains(&asset) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let bytes = state.assets.lock().unwrap().get(&asset).cloned();
    match bytes {
        Some(bytes) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/wasm")],
            bytes,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn latest_handler(
    State(state): State<Arc<StubState>>,
    AxPath((org, repo)): AxPath<(String, String)>,
) -> Response {
    let repo_path = format!("{org}/{repo}");
    state.latest_hits.lock().unwrap().push(repo_path.clone());
    let tag = state
        .latest
        .lock()
        .unwrap()
        .get(&repo_path)
        .cloned()
        .unwrap_or_else(|| "v1".to_string());
    Redirect::to(&format!("/{org}/{repo}/releases/tag/{tag}")).into_response()
}

/// The repo's `releases.atom` feed: one release for the per-repo latest tag (the
/// per-plugin lookup reads this feed).
async fn atom_handler(
    State(state): State<Arc<StubState>>,
    AxPath((org, repo)): AxPath<(String, String)>,
) -> Response {
    let repo_path = format!("{org}/{repo}");
    state.latest_hits.lock().unwrap().push(repo_path.clone());
    let tag = state
        .latest
        .lock()
        .unwrap()
        .get(&repo_path)
        .cloned()
        .unwrap_or_else(|| "v1".to_string());
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><feed xmlns=\"http://www.w3.org/2005/Atom\"><entry><link rel=\"alternate\" type=\"text/html\" href=\"https://github.com/{org}/{repo}/releases/tag/{tag}\"/><title>{tag}</title></entry></feed>"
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

async fn tag_handler(AxPath((org, repo, tag)): AxPath<(String, String, String)>) -> Response {
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/html")],
        format!("<html>{org}/{repo} {tag}</html>"),
    )
        .into_response()
}

async fn fallback_handler() -> Response {
    Json(json!({
        "schema": "atomic-router.opaque.response/v1",
        "content": [{"type": "text", "text": "ok"}],
        "is_error": false,
        "usage": {"measures": {}}
    }))
    .into_response()
}

async fn admin_request(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, h.admin_url(&format!("/api/v1/admin{path}")))
        .bearer_auth(&h.admin_token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let value = response.json().await.unwrap_or(Value::Null);
    (status, value)
}

async fn install(h: &Harness, source: &str, settings: Value) -> (u16, Value) {
    admin_request(
        h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({"source": source, "settings": settings})),
    )
    .await
}

async fn install_local(h: &Harness, wasm: &[u8], stem: &str, settings: Value) -> (u16, Value) {
    let path = h.home.path().join(format!("{stem}.wasm"));
    std::fs::write(&path, wasm).expect("write plugin wasm");
    install(h, &path.to_string_lossy(), settings).await
}

async fn plugins(h: &Harness) -> Vec<Value> {
    let (status, body) = admin_request(h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(status, 200, "{body}");
    body["items"].as_array().cloned().unwrap_or_default()
}

async fn find_plugin(h: &Harness, plugin_key: &str) -> Option<Value> {
    plugins(h)
        .await
        .into_iter()
        .find(|plugin| plugin["plugin_key"] == plugin_key)
}

fn mcp_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

fn parse_jsonrpc(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return serde_json::from_str(trimmed).expect("JSON-RPC body is JSON");
    }
    let data = trimmed
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .expect("SSE frame with data");
    serde_json::from_str(data).expect("SSE data is JSON")
}

async fn mcp_tools_call(h: &Harness, name: &str, arguments: Value) -> (bool, String, Value) {
    let params = json!({ "name": name, "arguments": arguments, "_meta": mcp_meta() });
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": params,
        }))
        .send()
        .await
        .expect("mcp request");
    let body = parse_jsonrpc(&response.text().await.expect("mcp body"));
    let result = body.get("result").unwrap_or(&Value::Null);
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|blocks| blocks.first())
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    (is_error, text, body)
}

async fn latest_record(h: &Harness) -> Value {
    let deadline = std::time::Instant::now() + harness::ready_timeout();
    loop {
        let (status, body) = admin_request(h, reqwest::Method::GET, "/records", None).await;
        assert_eq!(status, 200, "{body}");
        if let Some(id) = body["items"]
            .as_array()
            .and_then(|items| items.first())
            .and_then(|item| item.get("id"))
            .and_then(Value::as_str)
        {
            let (status, detail) =
                admin_request(h, reqwest::Method::GET, &format!("/records/{id}"), None).await;
            assert_eq!(status, 200, "{detail}");
            return detail;
        }
        if std::time::Instant::now() >= deadline {
            panic!("no record recorded");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_plugin(h: &Harness, plugin_key: &str) -> Value {
    // Boot and install resolve (and may compile) dependencies; use the harness readiness
    // budget so a slow runner is not cut off.
    let deadline = std::time::Instant::now() + harness::ready_timeout();
    loop {
        if let Some(plugin) = find_plugin(h, plugin_key).await {
            return plugin;
        }
        if std::time::Instant::now() >= deadline {
            panic!("plugin {plugin_key} not installed");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

const CALLER_SETTINGS_KEY: &str = "k";

fn caller_settings(stub: &Stub) -> Value {
    json!({"api_key": CALLER_SETTINGS_KEY, "upstream_url": stub.base})
}

/// Installs the dependency fixture under its canonical local key.
async fn install_dep(h: &Harness) -> Value {
    let (status, body) = install_local(
        h,
        &dep_plugin_wasm(),
        "atomic_router_test_dep_plugin",
        json!({}),
    )
    .await;
    assert_eq!(status, 200, "install dep: {body}");
    body
}

#[tokio::test]
async fn p12_install_resolution_pinned_key_latest_installed() {
    let stub = Stub::new();
    let dep_bytes = dep_plugin_wasm();
    let caller = dep_caller_wasm();

    let pinned = dep_id("github:acme/deps:v1:", "pinned");
    let keyed = dep_id("github:acme/deps:", "keyed");
    let latest = dep_id("github:other/repo:", "latest");
    stub.set_asset(&asset_of(&pinned), dep_bytes.clone());
    stub.set_asset(&asset_of(&keyed), dep_bytes.clone());
    stub.set_asset(&asset_of(&latest), dep_bytes.clone());
    stub.set_latest("other/repo", "v9");

    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);

    // Pinned GitHub id resolves to itself.
    let (status, body) = install_local(
        &h,
        &patch_dependency(&caller, &pinned),
        "caller_pinned",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "pinned install: {body}");
    let dep = wait_for_plugin(&h, &format!("github:acme/deps:{}", asset_of(&pinned))).await;
    assert_eq!(
        dep["id"],
        format!("github:acme/deps:v1:{}", asset_of(&pinned))
    );
    let installed_caller = find_plugin(&h, "local:caller_pinned").await.unwrap();
    assert_eq!(installed_caller["dependencies"], json!([pinned]));
    assert_eq!(installed_caller["missing_dependencies"], json!([]));

    // Key form, same repository as the dependent -> the dependent's own tag.
    let same_repo_caller = patch_dependency(&caller, &keyed);
    stub.set_asset("caller_same.wasm", same_repo_caller.clone());
    let (status, body) = install(
        &h,
        "github:acme/deps:v7:caller_same.wasm",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "same-repo install: {body}");
    let dep = wait_for_plugin(&h, &format!("github:acme/deps:{}", asset_of(&keyed))).await;
    assert_eq!(
        dep["id"],
        format!("github:acme/deps:v7:{}", asset_of(&keyed))
    );
    assert!(stub.asset_hits().iter().any(|hit| {
        hit.0 == "acme" && hit.1 == "deps" && hit.2 == "v7" && hit.3 == asset_of(&keyed)
    }));

    // Per-plugin tag on the dependent (`caller-v7`, not a legacy `vX.Y.Z`): the
    // dependency must not reuse the dependent's tag — per-plugin releases carry one
    // plugin's asset (D344), so it resolves its own tag from the repo's releases.atom.
    let per_plugin = dep_id("github:acme/deps:", "perplug");
    stub.set_asset(&asset_of(&per_plugin), dep_bytes.clone());
    let per_plugin_caller = patch_dependency(&caller, &per_plugin);
    stub.set_asset("caller_per_plugin.wasm", per_plugin_caller.clone());
    let hits_before = stub.latest_hits().len();
    let (status, body) = install(
        &h,
        "github:acme/deps:caller-v7:caller_per_plugin.wasm",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "per-plugin tag install: {body}");
    let dep = wait_for_plugin(&h, &format!("github:acme/deps:{}", asset_of(&per_plugin))).await;
    assert_eq!(
        dep["id"],
        format!("github:acme/deps:v1:{}", asset_of(&per_plugin))
    );
    assert!(
        stub.latest_hits().len() > hits_before,
        "per-plugin dependent tag: the dependency resolves its own tag from releases.atom"
    );

    // Key form, different repository -> `/releases/latest` redirect tag.
    let (status, body) = install_local(
        &h,
        &patch_dependency(&caller, &latest),
        "caller_latest",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "latest install: {body}");
    let dep = wait_for_plugin(&h, &format!("github:other/repo:{}", asset_of(&latest))).await;
    assert_eq!(
        dep["id"],
        format!("github:other/repo:v9:{}", asset_of(&latest))
    );
    assert!(stub.latest_hits().iter().any(|repo| repo == "other/repo"));

    // Already-installed key satisfies the dependency without another fetch.
    let installed_once = dep_id("github:acme/deps:", "already");
    stub.set_asset(&asset_of(&installed_once), dep_bytes.clone());
    let (status, body) = install(
        &h,
        &format!("github:acme/deps:v1:{}", asset_of(&installed_once)),
        json!({}),
    )
    .await;
    assert_eq!(status, 200, "preinstall dep: {body}");
    let hits_before = stub
        .asset_hits()
        .iter()
        .filter(|hit| hit.3 == asset_of(&installed_once))
        .count();
    let (status, body) = install_local(
        &h,
        &patch_dependency(&caller, &installed_once),
        "caller_installed",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "installed-satisfies install: {body}");
    let hits_after = stub
        .asset_hits()
        .iter()
        .filter(|hit| hit.3 == asset_of(&installed_once))
        .count();
    assert_eq!(
        hits_before, hits_after,
        "dependency should not be fetched again"
    );
    let dep = find_plugin(
        &h,
        &format!("github:acme/deps:{}", asset_of(&installed_once)),
    )
    .await
    .unwrap();
    assert_eq!(
        dep["id"],
        format!("github:acme/deps:v1:{}", asset_of(&installed_once))
    );
}

#[tokio::test]
async fn p12_install_missing_local_and_dependency_failure() {
    let stub = Stub::new();
    let dep_bytes = dep_plugin_wasm();
    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);

    // Missing local dependency -> 400 invalid_request details.field = "dependencies".
    let (status, body) = install_local(
        &h,
        &dep_caller_wasm(),
        "caller_missing_local",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "dependencies");
    assert!(plugins(&h).await.is_empty());

    // Missing pinned dependency asset -> 502 install_failed stage dependency.
    let missing = dep_id("github:acme/deps:v1:", "missing");
    stub.fail_asset(&asset_of(&missing));
    let (status, body) = install_local(
        &h,
        &patch_dependency(&dep_caller_wasm(), &missing),
        "caller_missing_pinned",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "dependency");
    assert_eq!(body["error"]["details"]["dependency"], missing);

    // Two dependencies: the good one stays installed, the bad one fails the dependent.
    let failure_caller = dep_failure_wasm();
    let declared_ok = "github:acme/deps:dep_ok_placeholder.wasm";
    let declared_bad = "github:acme/deps:dep_bad_placeholder.wasm";
    assert!(String::from_utf8_lossy(&failure_caller).contains(declared_ok));
    stub.set_asset("dep_ok_placeholder.wasm", dep_bytes.clone());
    // The bad dependency's install hook fails.
    stub.set_asset("dep_bad_placeholder.wasm", install_fail_wasm());
    stub.set_asset("caller_fail.wasm", failure_caller);
    let (status, body) = install(&h, "github:acme/deps:v1:caller_fail.wasm", json!({})).await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "dependency");
    assert_eq!(body["error"]["details"]["dependency"], declared_bad);
    let kept = find_plugin(&h, "github:acme/deps:dep_ok_placeholder.wasm")
        .await
        .expect("earlier dependency stays installed");
    assert_eq!(kept["id"], "github:acme/deps:v1:dep_ok_placeholder.wasm");
    assert!(
        find_plugin(&h, "github:acme/deps:caller_fail.wasm")
            .await
            .is_none()
    );
}

#[tokio::test]
async fn p12_install_cycle_rejected() {
    let stub = Stub::new();
    let caller = dep_caller_wasm();
    let cyc_a = dep_id("github:cyc/cycle:", "cyca");
    let cyc_b = dep_id("github:cyc/cycle:", "cycb");
    let a_bytes = patch_dependency(&caller, &cyc_b);
    let b_bytes = patch_dependency(&caller, &cyc_a);
    stub.set_asset(&asset_of(&cyc_a), a_bytes);
    stub.set_asset(&asset_of(&cyc_b), b_bytes);
    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);
    let (status, body) = install(
        &h,
        &format!("github:cyc/cycle:v1:{}", asset_of(&cyc_a)),
        json!({}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_descriptor");
    let errors = body["error"]["details"]["errors"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        errors.iter().any(|error| error
            .as_str()
            .unwrap_or_default()
            .contains("dependency cycle")),
        "{body}"
    );
    assert!(plugins(&h).await.is_empty(), "cycle writes nothing");
}

#[tokio::test]
async fn p12_call_plugin_paths_and_attribution() {
    let stub = Stub::new();
    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);
    install_dep(&h).await;
    let (status, body) = install_local(
        &h,
        &dep_caller_wasm(),
        "caller_attr",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "install caller: {body}");
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_dep"),
        json!({"message": "ping"}),
    )
    .await;
    assert!(!is_error, "{text}");
    assert!(text.contains("dep_echo: ping"), "{text}");

    let detail = latest_record(&h).await;
    let request = &detail["request"];
    assert_eq!(request["attempts"], 2, "{detail}");
    assert_eq!(request["status"], "ok");
    assert!(
        (request["cost_usd"].as_f64().unwrap() - 0.25).abs() < 1e-9,
        "{detail}"
    );
    let attempts = detail["attempts"].as_array().unwrap();
    assert_eq!(attempts[0]["attempt_index"], 0);
    assert_eq!(attempts[0]["plugin_id"], "local:caller_attr");
    assert_eq!(attempts[0]["entry"], "call_dep");
    assert_eq!(attempts[0]["status"], "ok");
    assert_eq!(attempts[1]["attempt_index"], 1);
    assert_eq!(
        attempts[1]["plugin_id"],
        "local:atomic_router_test_dep_plugin"
    );
    assert_eq!(attempts[1]["entry"], "dep_echo");
    assert_eq!(attempts[1]["status"], "ok");
    assert!((attempts[1]["cost_usd"].as_f64().unwrap() - 0.25).abs() < 1e-9);
    assert_eq!(attempts[1]["usage"]["measures"]["calls"], 1.0);

    // Record counts aggregate the nested plugin and its cost.
    let (status, records) = admin_request(&h, reqwest::Method::GET, "/records", None).await;
    assert_eq!(status, 200, "{records}");
    let by_plugin = records["counts"]["by_plugin"].as_array().unwrap();
    let dep_entry = by_plugin
        .iter()
        .find(|entry| entry["plugin_id"] == "local:atomic_router_test_dep_plugin")
        .unwrap_or_else(|| panic!("no by_plugin entry: {records}"));
    assert_eq!(dep_entry["requests"], 1);
    assert!((dep_entry["cost_usd"].as_f64().unwrap() - 0.25).abs() < 1e-9);

    // Dependency provider-error propagates verbatim.
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_dep"),
        json!({"fail": true}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("dep_error"), "{text}");
    let detail = latest_record(&h).await;
    assert_eq!(detail["request"]["error_code"], "dep_error", "{detail}");
    let attempts = detail["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[1]["status"], "error");
    assert_eq!(attempts[1]["error_code"], "dep_error");
    assert_eq!(attempts[1]["http_status"], 400);

    // Undeclared dependency is rejected.
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_undeclared"),
        json!({}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("dependency_not_declared"), "{text}");

    // Unknown entry and unknown model.
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_dep"),
        json!({"missing_entry": true}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("unknown_entry"), "{text}");
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_dep"),
        json!({"missing_model": true}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("unknown_model"), "{text}");

    // Remove guard: 409 with dependents unless force=true; forced removal leaves the
    // dependent installed with the dependency listed as missing and calls unavailable.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::DELETE,
        &format!("/plugins/{}", pid("local:atomic_router_test_dep_plugin")),
        None,
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["details"]["dependents"],
        json!(["local:caller_attr"])
    );
    let (status, body) = admin_request(
        &h,
        reqwest::Method::DELETE,
        &format!(
            "/plugins/{}?force=true",
            pid("local:atomic_router_test_dep_plugin")
        ),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["removed"], true);
    let caller = find_plugin(&h, "local:caller_attr").await.unwrap();
    assert_eq!(caller["status"], "active");
    assert_eq!(caller["missing_dependencies"], json!([DEP_LITERAL]));
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_attr", "call_dep"),
        json!({"message": "ping"}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("dependency_unavailable"), "{text}");
}

#[tokio::test]
async fn p12_call_plugin_timeout_and_budget() {
    let stub = Stub::new();
    let h = Harness::start_with_env(
        "[timeouts]\nmedia_ms = 200\n\n[limits]\nbudget_usd = 0.2\nbudget_period = \"total\"\n",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );
    install_dep(&h).await;
    let (status, body) = install_local(
        &h,
        &dep_caller_wasm(),
        "caller_timeout",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "install caller: {body}");

    // Nested media call exceeds media_ms -> dependency timeout 504.
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_timeout", "call_dep"),
        json!({"slow": true}),
    )
    .await;
    assert!(is_error, "{text}");
    assert!(text.contains("timeout"), "{text}");
    let detail = latest_record(&h).await;
    assert_eq!(detail["request"]["error_code"], "timeout", "{detail}");
    let attempts = detail["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2, "{detail}");
    assert_eq!(attempts[1]["status"], "timeout");
    assert_eq!(attempts[1]["error_code"], "timeout");
}

#[tokio::test]
async fn p12_call_plugin_budget_counts_nested_cost() {
    let stub = Stub::new();
    let h = Harness::start_with_env(
        "[limits]\nbudget_usd = 0.2\nbudget_period = \"total\"\n",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );
    install_dep(&h).await;
    let (status, body) = install_local(
        &h,
        &dep_caller_wasm(),
        "caller_budget",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "install caller: {body}");
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name("local:caller_budget", "call_dep"),
        json!({"message": "ping"}),
    )
    .await;
    assert!(!is_error, "{text}");
    let (status, records) = admin_request(&h, reqwest::Method::GET, "/records", None).await;
    assert_eq!(status, 200, "{records}");
    assert!((records["budget"]["spent_usd"].as_f64().unwrap() - 0.25).abs() < 1e-9);
    assert_eq!(records["budget"]["remaining_usd"], 0.0);
    let detail = latest_record(&h).await;
    assert_eq!(detail["request"]["cost_usd"], 0.25);
    assert_eq!(detail["request"]["attempts"], 2);
}

#[tokio::test]
async fn p12_depth_limit() {
    let stub = Stub::new();
    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);
    install_dep(&h).await;
    let caller = dep_caller_wasm();
    // Chain A: 8 caller copies (depth 8 allowed).
    let mut stems_a = Vec::new();
    for index in 0..8 {
        stems_a.push(format!("atomic_router_test_dep_pluga{index}"));
    }
    for (index, stem) in stems_a.iter().enumerate() {
        let bytes = if index == 0 {
            caller.clone()
        } else {
            patch_dependency(&caller, &format!("local:{}", stems_a[index - 1]))
        };
        let (status, body) = install_local(&h, &bytes, stem, caller_settings(&stub)).await;
        assert_eq!(status, 200, "install chain A {index}: {body}");
    }
    let top_a = stems_a.last().unwrap();
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name(&format!("local:{top_a}"), "dep_echo"),
        json!({"message": "deep"}),
    )
    .await;
    assert!(!is_error, "8 levels should succeed: {text}");
    assert!(text.contains("dep_echo: deep"), "{text}");

    // Chain B: 9 caller copies (depth 9 exceeds the limit).
    let mut stems_b = Vec::new();
    for index in 0..9 {
        stems_b.push(format!("atomic_router_test_dep_plugb{index}"));
    }
    for (index, stem) in stems_b.iter().enumerate() {
        let bytes = if index == 0 {
            caller.clone()
        } else {
            patch_dependency(&caller, &format!("local:{}", stems_b[index - 1]))
        };
        let (status, body) = install_local(&h, &bytes, stem, caller_settings(&stub)).await;
        assert_eq!(status, 200, "install chain B {index}: {body}");
    }
    let top_b = stems_b.last().unwrap();
    let (is_error, text, _) = mcp_tools_call(
        &h,
        &naming::mcp_name(&format!("local:{top_b}"), "dep_echo"),
        json!({"message": "deep"}),
    )
    .await;
    assert!(is_error, "9 levels should fail: {text}");
    assert!(text.contains("dependency_depth"), "{text}");
}

#[tokio::test]
async fn p12_boot_transitive_default_and_repair() {
    ensure_install_stub();
    let stub = Stub::new();
    let dep_bytes = dep_plugin_wasm();
    let boot_key = dep_id("github:acme/deps:", "bootkey");
    stub.set_asset(&asset_of(&boot_key), dep_bytes.clone());
    stub.set_asset(
        "caller_default.wasm",
        patch_dependency(&dep_caller_wasm(), &boot_key),
    );
    let h = Harness::start_with_env(
        "[plugins]\ndefault = [\"github:acme/deps:v1:caller_default.wasm\"]\n",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );
    let caller = wait_for_plugin(&h, "github:acme/deps:caller_default.wasm").await;
    assert_eq!(caller["status"], "active");
    assert_eq!(caller["missing_dependencies"], json!([]));
    let dep = wait_for_plugin(&h, &format!("github:acme/deps:{}", asset_of(&boot_key))).await;
    assert_eq!(
        dep["id"],
        format!("github:acme/deps:v1:{}", asset_of(&boot_key))
    );

    // Boot dependency repair across restarts on the same managed dir.
    let state = tempfile::tempdir().expect("state dir");
    let managed = state.path().join("managed");
    let database = managed.join("router.sqlite3");
    let config_path = state.path().join("config.toml");
    let config = format!(
        "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n",
        database.display(),
        managed.display()
    );
    std::fs::write(&config_path, config).expect("write config");
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", stub.base.as_str())];

    let home1 = tempfile::tempdir().expect("home1");
    let h1 = Harness::spawn_env(
        home1,
        managed.clone(),
        database.clone(),
        config_path.clone(),
        &envs,
    );
    stub.set_asset(
        "caller_repair.wasm",
        patch_dependency(&dep_caller_wasm(), &boot_key),
    );
    let (status, body) = install(
        &h1,
        "github:acme/deps:v1:caller_repair.wasm",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "install repair caller: {body}");
    wait_for_plugin(&h1, &format!("github:acme/deps:{}", asset_of(&boot_key))).await;
    let dep_id_value = format!("github:acme/deps:v1:{}", asset_of(&boot_key));
    let (status, body) = admin_request(
        &h1,
        reqwest::Method::DELETE,
        &format!("/plugins/{}?force=true", pid(&dep_id_value)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        find_plugin(&h1, "github:acme/deps:caller_repair.wasm")
            .await
            .unwrap()["missing_dependencies"],
        json!([boot_key])
    );
    drop(h1);

    // Second boot repairs the missing dependency.
    let home2 = tempfile::tempdir().expect("home2");
    let h2 = Harness::spawn_env(
        home2,
        managed.clone(),
        database.clone(),
        config_path.clone(),
        &envs,
    );
    let repaired = wait_for_plugin(&h2, &format!("github:acme/deps:{}", asset_of(&boot_key))).await;
    assert_eq!(repaired["id"], dep_id_value);
    assert_eq!(
        find_plugin(&h2, "github:acme/deps:caller_repair.wasm")
            .await
            .unwrap()["missing_dependencies"],
        json!([])
    );
    // Force remove the dependency again and make its asset fail: the next boot keeps the
    // caller active and reports the dependency as missing.
    let (status, body) = admin_request(
        &h2,
        reqwest::Method::DELETE,
        &format!("/plugins/{}?force=true", pid(&dep_id_value)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    stub.fail_asset(&asset_of(&boot_key));
    drop(h2);

    let home3 = tempfile::tempdir().expect("home3");
    let h3 = Harness::spawn_env(home3, managed, database, config_path, &envs);
    let caller = find_plugin(&h3, "github:acme/deps:caller_repair.wasm")
        .await
        .expect("caller stays installed");
    assert_eq!(caller["status"], "active");
    assert_eq!(caller["missing_dependencies"], json!([boot_key]));
    assert!(
        h3.stderr_lines()
            .iter()
            .any(|line| line.contains("boot dependency repair")),
        "expected a boot repair warning: {:?}",
        h3.stderr_lines()
    );
}

#[tokio::test]
async fn p12_nested_calls_do_not_starve_a_small_pool() {
    let stub = Stub::new();
    // A tiny pool (4) with 32 concurrent depth-2 calls: before H-1 every caller held one
    // permit while queuing for a nested one and all timed out at the attempt deadline.
    let h = Harness::start_with_env(
        "[limits]\nmax_instances = 4\nmax_realtime_sessions = 4\n\n[timeouts]\ntool_run_ms = 60000\n",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );
    install_dep(&h).await;
    let (status, body) = install_local(
        &h,
        &dep_caller_wasm(),
        "caller_pool",
        caller_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "install caller: {body}");
    let name = naming::mcp_name("local:caller_pool", "call_dep");
    let started = std::time::Instant::now();
    let futures: Vec<_> = (0..32)
        .map(|index| {
            let name = name.clone();
            let h = &h;
            async move { mcp_tools_call(h, &name, json!({"message": format!("m{index}")})).await }
        })
        .collect();
    let results = futures_util::future::join_all(futures).await;
    for (index, (is_error, text, _)) in results.into_iter().enumerate() {
        assert!(!is_error, "call {index} failed: {text}");
        assert!(text.contains("dep_echo: m"), "call {index}: {text}");
    }
    assert!(
        started.elapsed() < harness::ready_timeout(),
        "nested calls took {:?}",
        started.elapsed()
    );
}
