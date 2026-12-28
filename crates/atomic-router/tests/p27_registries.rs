//! P27 (D261, D263): plugin registries — default seeding, add/remove/list/sync, ETag 304,
//! offline cache, registry install gates, sha256/size verification, same-tag dependency
//! closure, idempotent reinstall, cross-key `replace`, boot `registry:` defaults, token
//! origin scope, and the new install source grammar over HTTP.

mod harness;
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use atomic_router_shared::naming;
use axum::extract::{Path as AxPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use harness::Harness;
use serde_json::{Value, json};

const TEST_ASSET: &str = "atomic_router_provider_test_plugin.wasm";
const DEP_ASSET: &str = "atomic_router_provider_dep.wasm";
const SHA_BAD: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Clone)]
struct RegistryResp {
    body: String,
    etag: String,
    status: u16,
    not_modified: bool,
}

type GhRequest = (String, Option<String>, Option<String>);

struct GhState {
    base: String,
    port: u16,
    registries: Mutex<HashMap<String, RegistryResp>>,
    assets: Mutex<HashMap<String, Vec<u8>>>,
    asset_status: Mutex<HashMap<String, u16>>,
    requests: Mutex<Vec<GhRequest>>,
    latest_tag: Mutex<String>,
}

#[derive(Clone)]
struct Stub {
    state: Arc<GhState>,
    base: String,
}

impl Stub {
    fn new() -> Self {
        let state = Arc::new(GhState {
            base: String::new(),
            port: 0,
            registries: Mutex::new(HashMap::new()),
            assets: Mutex::new(HashMap::new()),
            asset_status: Mutex::new(HashMap::new()),
            requests: Mutex::new(Vec::new()),
            latest_tag: Mutex::new("v0.1.0".to_string()),
        });
        let std_listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind fake github listener");
        std_listener.set_nonblocking(true).expect("nonblocking");
        let port = std_listener.local_addr().expect("addr").port();
        let base = format!("http://127.0.0.1:{port}");
        let mut state = state;
        {
            let inner = Arc::get_mut(&mut state).expect("unique state");
            inner.base = base.clone();
            inner.port = port;
        }
        let app = axum::Router::new()
            .route("/{org}/{repo}/raw/HEAD/registry.json", get(raw_index))
            .route("/{org}/{repo}/releases/download/{tag}/{asset}", get(asset))
            .route("/{org}/{repo}/releases/latest", get(latest))
            .route("/{org}/{repo}/releases.atom", get(atom))
            .route("/{org}/{repo}/releases/tag/{tag}", get(tag_page))
            .route("/foreign/{asset}", get(foreign_asset))
            .route("/install", get(|| async { axum::Json(json!({})) }))
            .with_state(state.clone());
        std::thread::Builder::new()
            .name("p27-fake-github".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                runtime.block_on(async move {
                    let listener =
                        tokio::net::TcpListener::from_std(std_listener).expect("tokio listener");
                    axum::serve(listener, app).await.expect("serve");
                });
            })
            .expect("spawn server");
        Self { state, base }
    }

    fn set_registry(&self, repo: &str, body: String) {
        self.state.registries.lock().unwrap().insert(
            repo.to_string(),
            RegistryResp {
                body,
                etag: "\"etag-1\"".to_string(),
                status: 200,
                not_modified: false,
            },
        );
    }

    fn set_registry_response(&self, repo: &str, resp: RegistryResp) {
        self.state
            .registries
            .lock()
            .unwrap()
            .insert(repo.to_string(), resp);
    }

    fn clear_registry(&self, repo: &str) {
        self.state.registries.lock().unwrap().remove(repo);
    }

    fn set_asset(&self, repo: &str, asset: &str, bytes: Vec<u8>) {
        self.state
            .assets
            .lock()
            .unwrap()
            .insert(format!("{repo}:{asset}"), bytes);
    }

    fn set_asset_status(&self, repo: &str, asset: &str, status: u16) {
        self.state
            .asset_status
            .lock()
            .unwrap()
            .insert(format!("{repo}:{asset}"), status);
    }

    fn requests(&self) -> Vec<GhRequest> {
        self.state.requests.lock().unwrap().clone()
    }
}

fn temp_dir() -> PathBuf {
    tempfile::tempdir().expect("tempdir").keep()
}

async fn raw_index(
    State(state): State<Arc<GhState>>,
    AxPath((org, repo)): AxPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let inm = headers
        .get(axum::http::header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    state.requests.lock().unwrap().push((
        format!("/{org}/{repo}/raw/HEAD/registry.json"),
        auth,
        inm.clone(),
    ));
    let key = format!("{org}/{repo}");
    let Some(resp) = state.registries.lock().unwrap().get(&key).cloned() else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if resp.status != 200 {
        return (
            StatusCode::from_u16(resp.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            "error",
        )
            .into_response();
    }
    if resp.not_modified || inm.as_deref() == Some(resp.etag.as_str()) {
        return (
            StatusCode::NOT_MODIFIED,
            [(axum::http::header::ETAG, resp.etag)],
        )
            .into_response();
    }
    (
        StatusCode::OK,
        [(axum::http::header::ETAG, resp.etag)],
        resp.body,
    )
        .into_response()
}

async fn asset(
    State(state): State<Arc<GhState>>,
    AxPath((org, repo, tag, asset_name)): AxPath<(String, String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    state.requests.lock().unwrap().push((
        format!("/{org}/{repo}/releases/download/{tag}/{asset_name}"),
        auth.clone(),
        None,
    ));
    if asset_name.starts_with("redirect_") {
        return Redirect::temporary(&format!(
            "http://localhost:{}/foreign/{asset_name}",
            state.port
        ))
        .into_response();
    }
    let status_key = format!("{org}/{repo}:{asset_name}");
    if let Some(status) = state.asset_status.lock().unwrap().get(&status_key).copied() {
        return (
            StatusCode::from_u16(status).unwrap_or(StatusCode::NOT_FOUND),
            "status",
        )
            .into_response();
    }
    let key = format!("{org}/{repo}:{asset_name}");
    if let Some(bytes) = state.assets.lock().unwrap().get(&key).cloned() {
        return (
            [(axum::http::header::CONTENT_TYPE, "application/wasm")],
            bytes,
        )
            .into_response();
    }
    (StatusCode::NOT_FOUND, "asset not found").into_response()
}

async fn foreign_asset(
    State(state): State<Arc<GhState>>,
    AxPath(asset_name): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    state
        .requests
        .lock()
        .unwrap()
        .push((format!("/foreign/{asset_name}"), auth, None));
    let bytes = state
        .assets
        .lock()
        .unwrap()
        .iter()
        .find(|(key, _)| key.ends_with(&format!(":{asset_name}")))
        .map(|(_, bytes)| bytes.clone());
    match bytes {
        Some(bytes) => (
            [(axum::http::header::CONTENT_TYPE, "application/wasm")],
            bytes,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "missing foreign asset").into_response(),
    }
}

async fn latest(
    State(state): State<Arc<GhState>>,
    AxPath((org, repo)): AxPath<(String, String)>,
) -> Response {
    let tag = state.latest_tag.lock().unwrap().clone();
    Redirect::temporary(&format!("/{org}/{repo}/releases/tag/{tag}")).into_response()
}

/// The repo's `releases.atom` feed: one release for the latest tag (the per-plugin
/// lookup reads this feed).
async fn atom(
    State(state): State<Arc<GhState>>,
    AxPath((org, repo)): AxPath<(String, String)>,
) -> Response {
    let tag = state.latest_tag.lock().unwrap().clone();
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

async fn tag_page() -> Response {
    (StatusCode::OK, "release").into_response()
}

fn index_json(plugins: Vec<Value>) -> String {
    json!({
        "schema": 1,
        "name": "test-registry",
        "plugins": plugins,
    })
    .to_string()
}

#[allow(clippy::too_many_arguments)]
fn plugin_entry(
    id: &str,
    asset: &str,
    version: &str,
    sha256: &str,
    size_bytes: Option<u64>,
    contract: &str,
    min_router_version: Option<&str>,
    dependencies: Vec<&str>,
) -> Value {
    let mut entry = json!({
        "id": id,
        "name": id,
        "description": "test plugin",
        "author": "aimlapi",
        "version": version,
        "contract": contract,
        "asset": asset,
        "sha256": sha256,
        "dependencies": dependencies,
    });
    if let Some(size) = size_bytes {
        entry["size_bytes"] = json!(size);
    }
    if let Some(min) = min_router_version {
        entry["min_router_version"] = json!(min);
    }
    entry
}

fn test_entry(sha256: &str, size: Option<u64>) -> Value {
    plugin_entry(
        "test_plugin",
        TEST_ASSET,
        "v0.1.0",
        sha256,
        size,
        "0.4.0",
        Some("0.1.0"),
        vec![],
    )
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn build_registry_dep_wasm() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let target_dir = "target/p27-dep";
            let output = Command::new(cargo())
                .current_dir(&root)
                .args([
                    "build",
                    "--release",
                    "--target",
                    "wasm32-wasip2",
                    "-p",
                    "atomic-router-test-plugin",
                    "--features",
                    "registry-dep",
                    "--target-dir",
                    target_dir,
                ])
                .env_remove("RUSTC_WRAPPER")
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_LLVM_COV")
                .env_remove("CARGO_LLVM_COV_TARGET_DIR")
                .env_remove("CARGO_LLVM_COV_BUILD_DIR")
                .env_remove("LLVM_PROFILE_FILE")
                .output()
                .expect("cargo build");
            assert!(
                output.status.success(),
                "wasm build failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            std::fs::read(
                root.join(target_dir)
                    .join("wasm32-wasip2/release/atomic_router_test_plugin.wasm"),
            )
            .expect("read fixture wasm")
        })
        .clone()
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

async fn admin(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let url = h.admin_url(&format!("/api/v1/admin{path}"));
    let client = reqwest::Client::new();
    let mut request = client.request(method, url).bearer_auth(&h.admin_token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let text = response.text().await.expect("body text");
    let json: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, json)
}

async fn install(h: &Harness, source: &str, settings: Value) -> (u16, Value) {
    admin(
        h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({ "source": source, "settings": settings })),
    )
    .await
}

fn registry_toml(repo: &str) -> String {
    format!(
        "[registries]\ndefault = [\"github:{repo}\"]\nsync_interval_s = 0\n\n[timeouts]\nregistry_sync_ms = 2000\n"
    )
}

fn start(stub: &Stub, repo: &str) -> Harness {
    Harness::start_with_env(
        &registry_toml(repo),
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    )
}

fn start_with_token(stub: &Stub, repo: &str, token: &str) -> Harness {
    Harness::start_with_env(
        &registry_toml(repo),
        &[
            ("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base),
            ("ATOMIC_ROUTER_GITHUB_TOKEN", token),
        ],
    )
}

fn test_settings(stub: &Stub) -> Value {
    json!({ "api_key": "test-key", "upstream_url": stub.base })
}

fn dep_plugin_wasm() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release/atomic_router_test_dep_plugin.wasm");
    std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "test dep plugin wasm missing at {} ({error})",
            path.display()
        )
    })
}

// Silence unused warning for helper used by some tests.
#[allow(dead_code)]
fn _unused(_: &Harness) {
    let _ = Duration::from_secs(1);
}

#[tokio::test]
async fn p27_default_registry_seed_list_get_remove_and_never_reseeded() {
    let stub = Stub::new();
    let repo = "o/r";
    stub.set_registry(repo, index_json(vec![test_entry(&"a".repeat(64), None)]));
    let base = temp_dir();
    let managed = base.join("managed");
    let database = managed.join("router.sqlite3");
    let config = base.join("config.toml");
    let mut config_text = harness::base_config(&managed, &database);
    config_text.push('\n');
    config_text.push_str(&registry_toml(repo));
    std::fs::write(&config, &config_text).unwrap();
    let mut h = Harness::spawn_env(
        tempfile::tempdir().expect("home"),
        managed.clone(),
        database.clone(),
        config.clone(),
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );

    let (status, body) = admin(&h, reqwest::Method::GET, "/registries", None).await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["id"], "github:o/r");
    assert_eq!(items[0]["kind"], "default");
    assert_eq!(items[0]["state"], "active");
    assert_eq!(items[0]["repo"], "o/r");
    assert_eq!(items[0]["synced_at"], 0);
    assert!(items[0].get("index_json").is_none());
    assert!(items[0].get("etag").is_none());

    let (status, body) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/registries/{}", pid("github:o/r")),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "github:o/r");

    // Default remove sets state=removed (row stays); boot never re-seeds it.
    let (status, body) = admin(
        &h,
        reqwest::Method::DELETE,
        &format!("/registries/{}", pid("github:o/r")),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "github:o/r");
    assert_eq!(body["state"], "removed");

    // Reboot with the same managed dir/database/config: the row stays removed.
    h.kill();
    drop(h);
    let h2 = Harness::spawn_env(
        tempfile::tempdir().expect("new home"),
        managed.clone(),
        database.clone(),
        config.clone(),
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)],
    );
    let (status, body) = admin(&h2, reqwest::Method::GET, "/registries", None).await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["state"], "removed", "{body}");
}

#[tokio::test]
async fn p27_registry_add_duplicate_and_invalid_source() {
    let stub = Stub::new();
    let repo = "acme/custom";
    stub.set_registry(
        repo,
        index_json(vec![plugin_entry(
            "test_plugin",
            TEST_ASSET,
            "v0.1.0",
            &"b".repeat(64),
            None,
            "0.4.0",
            None,
            vec![],
        )]),
    );
    let h = start(&stub, "o/r");

    // Bad source → 400 invalid_request field=source with hint + example + docs.
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/registries",
        Some(json!({ "source": "not a registry" })),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(
        body["error"]["message"],
        "registry source must be owner/repo or https://github.com/owner/repo, got \"not a registry\""
    );
    assert_eq!(body["error"]["details"]["field"], "source");
    assert!(body["error"]["details"]["hint"].is_string());
    assert_eq!(
        body["error"]["details"]["example"],
        "aimlapi/atomic-router-plugins"
    );
    assert_eq!(
        body["error"]["details"]["docs"],
        "https://github.com/aimlapi/atomic-router/blob/main/docs/plugins.md#install-update-remove"
    );

    // Add accepts https://github.com/owner/repo and syncs once.
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/registries",
        Some(json!({ "source": "https://github.com/acme/custom" })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "github:acme/custom");
    assert_eq!(body["kind"], "custom");
    assert_eq!(body["state"], "active");
    assert_eq!(body["plugin_count"], 1);
    assert!(body["synced_at"].as_i64().unwrap() > 0);
    assert!(body["sync_error"].is_null());

    // Duplicate add → 409 conflict with details.id.
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/registries",
        Some(json!({ "source": "github:acme/custom" })),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["message"],
        "registry github:acme/custom is already added"
    );
    assert_eq!(body["error"]["details"]["id"], "github:acme/custom");

    // Custom remove deletes the row; adding it again re-syncs it as custom.
    let (status, body) = admin(
        &h,
        reqwest::Method::DELETE,
        &format!("/registries/{}", pid("github:acme/custom")),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "id": "github:acme/custom", "state": "removed" })
    );
    let (status, body) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/registries/{}", pid("github:acme/custom")),
        None,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"]["details"]["resource"], "registry");
    assert_eq!(body["error"]["details"]["id"], "github:acme/custom");
}

#[tokio::test]
async fn p27_registry_sync_etag_304_failure_keeps_last_index() {
    let stub = Stub::new();
    let repo = "etag/repo";
    let entry = plugin_entry(
        "test_plugin",
        TEST_ASSET,
        "v0.1.0",
        &"c".repeat(64),
        None,
        "0.4.0",
        None,
        vec![],
    );
    stub.set_registry(repo, index_json(vec![entry.clone()]));
    let h = start(&stub, repo);
    let id = "github:etag/repo";

    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["plugin_count"], 1);
    assert!(body["sync_error"].is_null());
    let first_checked = body["last_checked_at"].as_i64().unwrap();
    assert!(first_checked > 0);
    let requests = stub.requests();
    assert!(
        requests
            .iter()
            .any(|(path, _, inm)| path.ends_with("/raw/HEAD/registry.json") && inm.is_none()),
        "{requests:?}"
    );

    // Second sync sends If-None-Match and gets 304; index and sync_error stay clean.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["sync_error"].is_null());
    assert_eq!(body["plugin_count"], 1);
    assert!(body["last_checked_at"].as_i64().unwrap() >= first_checked);
    let requests = stub.requests();
    assert!(
        requests
            .iter()
            .any(|(path, _, inm)| path.ends_with("/raw/HEAD/registry.json")
                && inm.as_deref() == Some("\"etag-1\"")),
        "If-None-Match header was not sent: {requests:?}"
    );

    // Invalid index body: keep the last good index, set sync_error.
    stub.set_registry_response(
        repo,
        RegistryResp {
            body: json!({ "schema": 2, "plugins": [] }).to_string(),
            etag: "\"etag-2\"".to_string(),
            status: 200,
            not_modified: false,
        },
    );
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["sync_error"],
        "invalid registry index: schema 2 is newer than this router supports (schema 1) — update atomic-router"
    );
    assert_eq!(body["plugin_count"], 1);
    let (status, body) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/registries/{}/plugins", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["items"].as_array().unwrap().len(),
        1,
        "cached index kept"
    );

    // 404 on the next fetch: keeps the index and records the actionable sync_error.
    stub.clear_registry(repo);
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let error = body["sync_error"].as_str().unwrap();
    assert!(error.contains("returned 404"), "{error}");
    assert!(
        error.contains("push registry.json to the default branch"),
        "{error}"
    );
    let (status, body) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/registries/{}/plugins", pid(id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["items"].as_array().unwrap().len(),
        1,
        "cached index kept after 404"
    );
}

#[tokio::test]
async fn p27_registry_install_gates_unknown_and_offline() {
    let stub = Stub::new();
    let repo = "gates/repo";
    let wasm = support::test_plugin_wasm_bytes();
    let sha = naming::sha256_hex(&wasm);
    stub.set_asset(repo, TEST_ASSET, wasm.clone());
    stub.set_asset(
        repo,
        "atomic_router_provider_bad_contract.wasm",
        wasm.clone(),
    );
    stub.set_asset(repo, "atomic_router_provider_too_new.wasm", wasm.clone());
    stub.set_registry(
        repo,
        index_json(vec![
            test_entry(&sha, Some(wasm.len() as u64)),
            plugin_entry(
                "bad_contract",
                "atomic_router_provider_bad_contract.wasm",
                "v0.1.0",
                &sha,
                None,
                "0.2.0",
                None,
                vec![],
            ),
            plugin_entry(
                "too_new",
                "atomic_router_provider_too_new.wasm",
                "v0.1.0",
                &sha,
                None,
                "0.4.0",
                Some("9.9.9"),
                vec![],
            ),
        ]),
    );
    let h = start(&stub, repo);

    // Registry not added.
    let (status, body) = install(
        &h,
        "registry:missing/notfound:test_plugin",
        test_settings(&stub),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(
        body["error"]["message"],
        "registry github:missing/notfound is not added — add it with admin_registries_add"
    );
    assert_eq!(body["error"]["details"]["resource"], "registry");

    // Sync the default registry once.
    let id = format!("github:{repo}");
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(&id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");

    // Unknown plugin → 404 not_found with available list.
    let (status, body) = install(&h, "registry:missing_plugin", test_settings(&stub)).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is not in registry github:gates/repo")
    );
    assert_eq!(body["error"]["details"]["resource"], "registry_plugin");
    assert_eq!(body["error"]["details"]["id"], "missing_plugin");

    // Contract mismatch → 409 conflict.
    let (status, body) = install(&h, "registry:bad_contract", test_settings(&stub)).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["reason"], "contract_incompatible");
    assert_eq!(body["error"]["details"]["plugin"], "bad_contract");
    assert_eq!(body["error"]["details"]["contract"], "0.2.0");
    assert_eq!(body["error"]["details"]["host_contract"], "0.4.0");

    // min_router_version too new → 409 conflict.
    let (status, body) = install(&h, "registry:too_new", test_settings(&stub)).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["reason"], "router_version_too_old");
    assert_eq!(body["error"]["details"]["required"], "9.9.9");

    // Never-synced registry offline: add syncs and fails (no cached index) → install 502
    // install_failed stage registry.
    let offline = "offline/repo";
    stub.set_registry_response(
        offline,
        RegistryResp {
            body: String::new(),
            etag: String::new(),
            status: 500,
            not_modified: false,
        },
    );
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/registries",
        Some(json!({ "source": offline })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["sync_error"].is_string(), "{body}");
    let (status, body) = install(
        &h,
        &format!("registry:{offline}:test_plugin"),
        test_settings(&stub),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "registry");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("has no cached index")
    );
    assert!(body["error"]["details"]["hint"].is_string());
}

#[tokio::test]
async fn p27_registry_install_verify_sha_size_and_dependencies() {
    let stub = Stub::new();
    let repo = "verify/repo";
    let wasm = support::test_plugin_wasm_bytes();
    let sha = naming::sha256_hex(&wasm);
    stub.set_asset(repo, TEST_ASSET, wasm.clone());
    stub.set_asset(repo, "atomic_router_provider_bad_sha.wasm", wasm.clone());
    stub.set_asset(repo, "atomic_router_provider_bad_size.wasm", wasm.clone());
    stub.set_registry(
        repo,
        index_json(vec![
            test_entry(&sha, Some(wasm.len() as u64)),
            plugin_entry(
                "bad_sha",
                "atomic_router_provider_bad_sha.wasm",
                "v0.1.0",
                SHA_BAD,
                None,
                "0.4.0",
                None,
                vec![],
            ),
            plugin_entry(
                "bad_size",
                "atomic_router_provider_bad_size.wasm",
                "v0.1.0",
                &sha,
                Some(1),
                "0.4.0",
                None,
                vec![],
            ),
        ]),
    );
    let h = start(&stub, repo);
    let id = format!("github:{repo}");
    admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(&id)),
        None,
    )
    .await;

    // sha mismatch → 502 install_failed stage verify, no plugin row.
    let (status, body) = install(&h, "registry:bad_sha", test_settings(&stub)).await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "verify");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("sha256 mismatch: expected"),
        "{body}"
    );
    let (_, list) = admin(&h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0, "{list}");

    // size mismatch → 502 install_failed stage verify.
    let (status, body) = install(&h, "registry:bad_size", test_settings(&stub)).await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["details"]["stage"], "verify");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("registry.json says 1"),
        "{body}"
    );
    let (_, list) = admin(&h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0, "{list}");

    // Good install: derived id/source_ref, registry provenance, plugin list shows it.
    let (status, body) = install(&h, "registry:test_plugin", test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], format!("github:{repo}:v0.1.0:{TEST_ASSET}"));
    assert_eq!(
        body["source_ref"],
        format!("github:{repo}:v0.1.0:{TEST_ASSET}")
    );
    assert_eq!(body["plugin_key"], format!("github:{repo}:{TEST_ASSET}"));
    assert_eq!(body["source"], "github");
    assert_eq!(body["version"], "v0.1.0");

    // Idempotent reinstall: same key + same sha256 returns the plugin without a fetch.
    let hits_before = stub.requests().len();
    let (status, body) = install(&h, "registry:test_plugin", test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], format!("github:{repo}:v0.1.0:{TEST_ASSET}"));
    assert_eq!(
        stub.requests().len(),
        hits_before,
        "idempotent reinstall must not download"
    );

    // registry_plugin_json computed fields.
    let (status, body) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/registries/{}/plugins", pid(&id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["registry"]["id"], id);
    let items = body["items"].as_array().unwrap();
    let installed = items
        .iter()
        .find(|item| item["id"] == "test_plugin")
        .unwrap();
    assert_eq!(installed["installed"], true, "{installed}");
    assert_eq!(
        installed["installed_plugin_id"],
        format!("github:{repo}:v0.1.0:{TEST_ASSET}")
    );
    assert_eq!(installed["installed_version"], "v0.1.0");
    assert_eq!(installed["update_available"], false);
    assert_eq!(installed["compatible"], true);
    assert_eq!(installed["router_version_ok"], true);
    assert_eq!(installed["installed_elsewhere"], false);
    assert!(installed["installed_elsewhere_plugin_id"].is_null());

    // Dependency closure: a dependent web plugin (built with `registry-dep`) pulls
    // `atomic_router_provider_dep.wasm` from the same tag, sha256-verified.
    let caller = build_registry_dep_wasm();
    let dep = dep_plugin_wasm();
    let caller_sha = naming::sha256_hex(&caller);
    let dep_sha = naming::sha256_hex(&dep);
    let dep_repo = "o/r";
    stub.set_asset(
        dep_repo,
        "atomic_router_provider_registry_caller.wasm",
        caller.clone(),
    );
    stub.set_asset(dep_repo, DEP_ASSET, dep.clone());
    stub.set_registry(
        dep_repo,
        index_json(vec![
            plugin_entry(
                "registry_caller",
                "atomic_router_provider_registry_caller.wasm",
                "v0.2.0",
                &caller_sha,
                Some(caller.len() as u64),
                "0.4.0",
                Some("0.1.0"),
                vec!["dep"],
            ),
            plugin_entry(
                "dep",
                DEP_ASSET,
                "v0.2.0",
                &dep_sha,
                Some(dep.len() as u64),
                "0.4.0",
                Some("0.1.0"),
                vec![],
            ),
        ]),
    );
    let dep_id = format!("github:{dep_repo}");
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/registries",
        Some(json!({ "source": dep_repo })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(&dep_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = install(
        &h,
        &format!("registry:{dep_repo}:registry_caller"),
        test_settings(&stub),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["plugin_key"],
        format!("github:{dep_repo}:atomic_router_provider_registry_caller.wasm")
    );
    let (_, list) = admin(&h, reqwest::Method::GET, "/plugins", None).await;
    let plugins = list["items"].as_array().unwrap();
    let dep_row = plugins
        .iter()
        .find(|plugin| plugin["plugin_key"] == format!("github:{dep_repo}:{DEP_ASSET}"))
        .unwrap_or_else(|| panic!("dependency not auto-installed: {list}"));
    assert_eq!(
        dep_row["id"],
        format!("github:{dep_repo}:v0.2.0:{DEP_ASSET}")
    );
    assert_eq!(dep_row["sha256"], dep_sha);
}

#[tokio::test]
async fn p27_registry_descriptor_dependency_must_be_an_index_entry() {
    let stub = Stub::new();
    let repo = "depmiss/repo";
    let caller = build_registry_dep_wasm();
    let dep = dep_plugin_wasm();
    let caller_sha = naming::sha256_hex(&caller);
    let dep_sha = naming::sha256_hex(&dep);
    stub.set_asset(
        repo,
        "atomic_router_provider_registry_caller.wasm",
        caller.clone(),
    );
    stub.set_asset(repo, DEP_ASSET, dep.clone());
    stub.set_registry(
        repo,
        index_json(vec![
            plugin_entry(
                "registry_caller",
                "atomic_router_provider_registry_caller.wasm",
                "v0.2.0",
                &caller_sha,
                Some(caller.len() as u64),
                "0.4.0",
                Some("0.1.0"),
                vec!["dep"],
            ),
            // The descriptor's dependency is `github:o/r:atomic_router_provider_dep.wasm`,
            // while this index is `depmiss/repo`, so that dep key has no sha256 pin in the
            // index → install rejects (S3).
            plugin_entry(
                "dep",
                DEP_ASSET,
                "v0.2.0",
                &dep_sha,
                Some(dep.len() as u64),
                "0.4.0",
                Some("0.1.0"),
                vec![],
            ),
        ]),
    );
    let h = start(&stub, repo);
    let (status, body) = install(
        &h,
        &format!("registry:{repo}:registry_caller"),
        test_settings(&stub),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "dependency");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not in registry.json"),
        "{body}"
    );
}

#[tokio::test]
async fn p27_registry_replace_migrates_settings_and_operator_prices() {
    let stub = Stub::new();
    let repo = "migrate/repo";
    let wasm = support::test_plugin_wasm_bytes();
    let sha = naming::sha256_hex(&wasm);
    stub.set_asset(repo, TEST_ASSET, wasm.clone());
    // Old-key install from the router repo (github:aimlapi/atomic-router:...).
    stub.set_asset("aimlapi/atomic-router", TEST_ASSET, wasm.clone());
    stub.set_registry(
        repo,
        index_json(vec![test_entry(&sha, Some(wasm.len() as u64))]),
    );
    let h = start(&stub, repo);
    let id = format!("github:{repo}");
    admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(&id)),
        None,
    )
    .await;

    let old_source = format!("github:aimlapi/atomic-router:v0.4.0:{TEST_ASSET}");
    let (status, body) = install(&h, &old_source, test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    let old_id = body["id"].as_str().unwrap().to_string();
    let old_key = body["plugin_key"].as_str().unwrap().to_string();

    // Operator setting value + operator price on the old key.
    let (status, body) = admin(
        &h,
        reqwest::Method::PUT,
        &format!("/settings/{}/api_key", pid(&old_id)),
        Some(json!({ "value": "operator-key" })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin(
        &h,
        reqwest::Method::PUT,
        &format!("/models/{}/chat/test-chat/price", pid(&old_id)),
        Some(json!({ "price": { "currency": "USD", "rules": [{ "measure": "requests", "rate": 0.5, "per": 1.0 }] } })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["price_source"], "operator");

    // OAuth state on the old key (config + connected grant + flow) must survive replace (S5).
    {
        let db = harness::open_db(&h);
        db.remember_oauth_config(
            &old_key,
            r#"{"name":"oauth","flow":"authorization_code"}"#,
            1,
        )
        .unwrap();
        db.upsert_oauth_grant(&atomic_router_store::oauth::OauthGrantRow {
            plugin_key: old_key.clone(),
            name: "oauth".to_string(),
            issuer: Some("https://auth.example.test".to_string()),
            token_endpoint: "https://auth.example.test/token".to_string(),
            revocation_endpoint: None,
            registration_endpoint: None,
            client_id: "client-1".to_string(),
            client_secret: None,
            redirect_uri: "http://127.0.0.1/cb".to_string(),
            resource: None,
            scope: Some("read".to_string()),
            token_type: "Bearer".to_string(),
            access_token: Some("token-1".to_string()),
            refresh_token: Some("refresh-1".to_string()),
            expires_at: None,
            status: "connected".to_string(),
            connected_at: 1,
            updated_at: 1,
            last_error: None,
        })
        .unwrap();
        db.insert_oauth_flow(&atomic_router_store::oauth::OauthFlowRow {
            flow_id: "flow-1".to_string(),
            plugin_key: old_key.clone(),
            name: "oauth".to_string(),
            flow: "authorization_code".to_string(),
            state: Some("state-1".to_string()),
            code_verifier: None,
            redirect_uri: Some("http://127.0.0.1/cb".to_string()),
            authorization_url: None,
            issuer: Some("https://auth.example.test".to_string()),
            token_endpoint: "https://auth.example.test/token".to_string(),
            revocation_endpoint: None,
            client_id: "client-1".to_string(),
            client_secret: None,
            resource: None,
            scope: None,
            device_code: None,
            user_code: None,
            verification_uri: None,
            interval_s: None,
            created_at: 1,
            expires_at: 1_000_000,
            status: "connected".to_string(),
            next_poll_at: None,
            error: None,
        })
        .unwrap();
    }

    // Replace rejects a target with a different short name.
    let (status, body) = install(&h, &format!("registry:{repo}:dep"), test_settings(&stub)).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({
            "source": "registry:test_plugin",
            "settings": test_settings(&stub),
            "replace": old_id,
        })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let new_id = body["id"].as_str().unwrap().to_string();
    assert_eq!(new_id, format!("github:{repo}:v0.1.0:{TEST_ASSET}"));

    // Old row is gone; new row keeps the operator setting value and operator price.
    let (_, list) = admin(&h, reqwest::Method::GET, "/plugins", None).await;
    let keys: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|plugin| plugin["plugin_key"].as_str().unwrap())
        .collect();
    assert!(!keys.contains(&old_key.as_str()), "{keys:?}");
    assert!(
        keys.contains(&format!("github:{repo}:{TEST_ASSET}").as_str()),
        "{keys:?}"
    );
    let (_, settings) = admin(
        &h,
        reqwest::Method::GET,
        &format!("/settings?plugin_id={}&reveal=true", pid(&new_id)),
        None,
    )
    .await;
    let api_key = settings["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "api_key")
        .unwrap();
    assert_eq!(api_key["value"], "operator-key", "{settings}");
    let (_, models) = admin(&h, reqwest::Method::GET, "/models", None).await;
    let model = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["plugin_id"] == new_id && row["declared_name"] == "test-chat")
        .unwrap_or_else(|| panic!("model moved: {models}"));
    assert_eq!(model["price_source"], "operator", "{model}");

    // Cross-key replace moved host-managed OAuth state (S5): config, grant and flow
    // followed the new key instead of being cascade-deleted.
    let db = harness::open_db(&h);
    let new_key = format!("github:{repo}:{TEST_ASSET}");
    assert_eq!(
        db.oauth_config(&new_key).unwrap().as_deref(),
        Some(r#"{"name":"oauth","flow":"authorization_code"}"#)
    );
    assert!(db.oauth_config(&old_key).unwrap().is_none());
    assert_eq!(
        db.get_oauth_grant(&new_key, "oauth")
            .unwrap()
            .expect("grant moved")
            .client_id,
        "client-1"
    );
    assert!(db.get_oauth_grant(&old_key, "oauth").unwrap().is_none());
    assert_eq!(
        db.get_oauth_flow("flow-1")
            .unwrap()
            .expect("flow moved")
            .plugin_key,
        new_key
    );

    // Replace of the plugin being installed → 400 invalid_request.
    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({
            "source": "registry:test_plugin",
            "settings": test_settings(&stub),
            "replace": new_id,
        })),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(
        body["error"]["message"],
        format!("replace target {new_id} is the plugin being installed")
    );
}

#[tokio::test]
async fn p27_boot_registry_default_expands_and_installs() {
    let stub = Stub::new();
    let repo = "boot/repo";
    let wasm = dep_plugin_wasm();
    let sha = naming::sha256_hex(&wasm);
    stub.set_asset(
        repo,
        "atomic_router_provider_test_dep_plugin.wasm",
        wasm.clone(),
    );
    stub.set_registry(
        repo,
        index_json(vec![plugin_entry(
            "test_dep_plugin",
            "atomic_router_provider_test_dep_plugin.wasm",
            "v0.1.0",
            &sha,
            Some(wasm.len() as u64),
            "0.4.0",
            Some("0.1.0"),
            vec![],
        )]),
    );
    let extra = format!(
        "[plugins]\ndefault = [\"registry:{repo}:test_dep_plugin\"]\n\n[registries]\ndefault = [\"github:{repo}\"]\nsync_interval_s = 0\n\n[timeouts]\nregistry_sync_ms = 2000\n"
    );
    let h = Harness::start_with_env(&extra, &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &stub.base)]);
    let (status, body) = admin(&h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(status, 200, "{body}");
    let plugins = body["items"].as_array().unwrap();
    assert_eq!(
        plugins.len(),
        1,
        "{body}\nstderr: {}",
        h.stderr_lines().join("\n")
    );
    assert_eq!(
        plugins[0]["id"],
        format!("github:{repo}:v0.1.0:atomic_router_provider_test_dep_plugin.wasm")
    );
}

#[tokio::test]
async fn p27_source_grammar_install_url_file_latest_and_errors() {
    let stub = Stub::new();
    let wasm = support::test_plugin_wasm_bytes();
    let repo = "grammar/repo";
    stub.set_asset(repo, TEST_ASSET, wasm.clone());
    stub.set_asset(repo, "redirect_plugin.wasm", wasm.clone());
    let h = start(&stub, "seed/repo");

    // URL form (github.com origin under the loopback base override).
    let url = format!("https://github.com/{repo}/releases/download/v1.0/{TEST_ASSET}");
    let (status, body) = install(&h, &url, test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], format!("github:{repo}:v1.0:{TEST_ASSET}"));
    assert_eq!(
        body["source_ref"],
        format!("github:{repo}:v1.0:{TEST_ASSET}")
    );
    assert_eq!(body["plugin_key"], format!("github:{repo}:{TEST_ASSET}"));

    // file:/abs alias (use a second plugin id by copying the wasm under another stem).
    let dir = tempdir();
    let path = dir.path().join("local_grammar_plugin.wasm");
    std::fs::write(&path, &wasm).unwrap();
    let source = format!("file:{}", path.display());
    let (status, body) = install(&h, &source, test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "local:local_grammar_plugin");
    assert_eq!(body["source"], "local");
    assert_eq!(body["source_ref"], path.display().to_string());

    // releases/latest/download resolves and pins the tag.
    let another = dir.path().join("latest_grammar_plugin.wasm");
    std::fs::write(&another, &wasm).unwrap();
    let _ = another;
    stub.set_asset(
        repo,
        "atomic_router_provider_latest_plugin.wasm",
        wasm.clone(),
    );
    *stub.state.latest_tag.lock().unwrap() = "v2.0".to_string();
    let latest_url = format!(
        "https://github.com/{repo}/releases/latest/download/atomic_router_provider_latest_plugin.wasm"
    );
    let (status, body) = install(&h, &latest_url, test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["id"],
        format!("github:{repo}:v2.0:atomic_router_provider_latest_plugin.wasm")
    );

    // Colon mistake → 400 with hint + example.
    let bad = format!("github:{}:v1:{TEST_ASSET}", repo.replace('/', ":"));
    let (status, body) = install(&h, &bad, test_settings(&stub)).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");
    let hint = body["error"]["details"]["hint"].as_str().unwrap();
    assert!(
        hint.contains("replace the \":\" after the org with \"/\""),
        "{hint}"
    );
    assert!(
        body["error"]["details"]["example"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/")
    );

    // Missing local file → actionable 400.
    let (status, body) = install(&h, "file:/definitely/missing/plugin.wasm", json!({})).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(
        body["error"]["message"],
        "local plugin file not found: /definitely/missing/plugin.wasm"
    );
    assert!(
        body["error"]["details"]["hint"]
            .as_str()
            .unwrap()
            .contains("check the path exists")
    );

    // Unknown tag → 502 fetch with hint mentioning tag/asset and did-you-mean.
    stub.set_asset_status(repo, "missing_asset.wasm", 0);
    let (status, body) = install(
        &h,
        &format!("https://github.com/{repo}/releases/download/2.0/missing_asset.wasm"),
        json!({}),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "fetch");
    let hint = body["error"]["details"]["hint"].as_str().unwrap();
    assert!(hint.contains("check the tag and asset name"), "{hint}");
    assert!(hint.contains("did you mean v2.0?"), "{hint}");
    assert_eq!(body["error"]["details"]["status"], 404);
    assert_eq!(body["error"]["details"]["tag"], "2.0");
    assert_eq!(body["error"]["details"]["asset"], "missing_asset.wasm");
    assert!(body["error"]["details"]["docs"].is_string());
}

#[tokio::test]
async fn p27_registry_token_scope_on_base_and_redirect() {
    let stub = Stub::new();
    let repo = "token/repo";
    let wasm = support::test_plugin_wasm_bytes();
    let sha = naming::sha256_hex(&wasm);
    stub.set_asset(repo, TEST_ASSET, wasm.clone());
    stub.set_asset(repo, "redirect_plugin.wasm", wasm.clone());
    stub.set_registry(repo, index_json(vec![test_entry(&sha, None)]));
    let h = start_with_token(&stub, repo, "secret-token");

    let (status, body) = admin(
        &h,
        reqwest::Method::POST,
        &format!("/registries/{}/sync", pid(&format!("github:{repo}"))),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let requests = stub.requests();
    let raw = requests
        .iter()
        .find(|(path, _, _)| path.ends_with("/raw/HEAD/registry.json"))
        .expect("registry request");
    assert_eq!(raw.1.as_deref(), Some("Bearer secret-token"));

    // Redirect to a foreign origin (localhost vs 127.0.0.1) drops the token.
    let url = format!("https://github.com/{repo}/releases/download/v1/redirect_plugin.wasm");
    let (status, body) = install(&h, &url, test_settings(&stub)).await;
    assert_eq!(status, 200, "{body}");
    let requests = stub.requests();
    let foreign = requests
        .iter()
        .find(|(path, _, _)| path == "/foreign/redirect_plugin.wasm")
        .expect("foreign redirect request");
    assert_eq!(
        foreign.1, None,
        "token must not leak to a foreign redirect host"
    );
}

fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}
