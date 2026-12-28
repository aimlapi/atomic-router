//! P28 plugin auto-updates (D265, D266; plan §2.6; report §10 cases 1–17): registry-first
//! checks (mock `RegistryIndex`), GitHub `/releases/latest` fallback (mock server), the
//! compatibility gate, apply preserving settings/operator prices/data, sha256 + pre-flight
//! contract rejection without the `apply_plugin_incompatible` clobber, dependency-first
//! update-all with partial failure, concurrency, `enabled=false`, offline backoff, route
//! priority and ops 26–29 REST/MCP parity.

mod harness;
mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use atomic_router_control::Control;
use atomic_router_control::plugin_updates::{
    PluginUpdates, RegistryCandidate, RegistryError, RegistryIndex,
};
use atomic_router_provider_host::{HostConfig, ProviderHost};
use atomic_router_shared::naming;
use atomic_router_shared::settings::SettingsSource;
use atomic_router_store::Db;
use atomic_router_store::registries::RegistryRow;
use harness::Harness;
use serde_json::{Value, json};

/// Shared loopback mock: GitHub `/releases/latest` redirects, tag pages and release asset
/// downloads with per-tag status/bytes/delay knobs and request counters.
mod mock {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use axum::extract::{Path as AxumPath, State as AxumState};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::{Value, json};

    #[derive(Default)]
    pub struct MockState {
        pub latest: HashMap<(String, String), String>,
        pub latest_hits: HashMap<(String, String), usize>,
        pub asset_status: HashMap<String, u16>,
        pub asset_bytes: HashMap<String, Vec<u8>>,
        pub asset_delay: HashMap<String, Duration>,
        pub asset_hits: HashMap<String, usize>,
    }

    static SERVER: OnceLock<(String, Arc<Mutex<MockState>>)> = OnceLock::new();

    fn server() -> &'static (String, Arc<Mutex<MockState>>) {
        SERVER.get_or_init(|| {
            let state = Arc::new(Mutex::new(MockState::default()));
            let app: Router = Router::new()
                .route("/{org}/{repo}/releases/latest", get(latest))
                .route("/{org}/{repo}/releases.atom", get(atom))
                .route("/{org}/{repo}/releases/tag/{tag}", get(tag_page))
                .route(
                    "/{org}/{repo}/releases/download/{tag}/{asset}",
                    get(download),
                )
                .with_state(state.clone());
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock");
            listener.set_nonblocking(true).expect("nonblocking");
            let addr = listener.local_addr().expect("addr");
            std::thread::Builder::new()
                .name("p28-mock".to_string())
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .build()
                        .expect("runtime");
                    runtime.block_on(async move {
                        let listener = tokio::net::TcpListener::from_std(listener).expect("tok");
                        axum::serve(listener, app).await.expect("serve");
                    });
                })
                .expect("spawn mock");
            (format!("http://{addr}"), state)
        })
    }

    pub fn url() -> String {
        server().0.clone()
    }

    pub fn state() -> &'static Mutex<MockState> {
        &server().1
    }

    pub fn reset() {
        *state().lock().unwrap() = MockState::default();
    }

    pub fn set_latest(org: &str, repo: &str, tag: &str) {
        state()
            .lock()
            .unwrap()
            .latest
            .insert((org.to_string(), repo.to_string()), tag.to_string());
    }

    pub fn latest_hits(org: &str, repo: &str) -> usize {
        state()
            .lock()
            .unwrap()
            .latest_hits
            .get(&(org.to_string(), repo.to_string()))
            .copied()
            .unwrap_or(0)
    }

    pub fn total_latest_hits() -> usize {
        state().lock().unwrap().latest_hits.values().sum()
    }

    pub fn set_asset_status(tag: &str, status: u16) {
        state()
            .lock()
            .unwrap()
            .asset_status
            .insert(tag.to_string(), status);
    }

    pub fn set_asset_bytes(tag: &str, bytes: Vec<u8>) {
        state()
            .lock()
            .unwrap()
            .asset_bytes
            .insert(tag.to_string(), bytes);
    }

    pub fn set_asset_delay(tag: &str, delay: Duration) {
        state()
            .lock()
            .unwrap()
            .asset_delay
            .insert(tag.to_string(), delay);
    }

    #[allow(dead_code)]
    pub fn asset_hits(tag: &str) -> usize {
        state()
            .lock()
            .unwrap()
            .asset_hits
            .get(tag)
            .copied()
            .unwrap_or(0)
    }

    async fn latest(
        AxumState(state): AxumState<Arc<Mutex<MockState>>>,
        AxumPath((org, repo)): AxumPath<(String, String)>,
    ) -> Response {
        let mut guard = state.lock().unwrap();
        *guard
            .latest_hits
            .entry((org.clone(), repo.clone()))
            .or_default() += 1;
        let tag = guard
            .latest
            .get(&(org.clone(), repo.clone()))
            .cloned()
            .unwrap_or_else(|| "v1".to_string());
        (
            StatusCode::FOUND,
            [(
                axum::http::header::LOCATION,
                format!("/{org}/{repo}/releases/tag/{tag}"),
            )],
        )
            .into_response()
    }

    /// The per-plugin latest-tag lookup reads the repo's `releases.atom` feed.
    async fn atom(
        AxumState(state): AxumState<Arc<Mutex<MockState>>>,
        AxumPath((org, repo)): AxumPath<(String, String)>,
    ) -> Response {
        let mut guard = state.lock().unwrap();
        *guard
            .latest_hits
            .entry((org.clone(), repo.clone()))
            .or_default() += 1;
        let tag = guard
            .latest
            .get(&(org.clone(), repo.clone()))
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

    async fn tag_page(
        axum::extract::Path((_org, _repo, _tag)): AxumPath<(String, String, String)>,
    ) -> Response {
        (StatusCode::OK, "release").into_response()
    }

    async fn download(
        AxumState(state): AxumState<Arc<Mutex<MockState>>>,
        AxumPath((_org, _repo, tag, _asset)): AxumPath<(String, String, String, String)>,
    ) -> Response {
        let (status, bytes, delay) = {
            let mut guard = state.lock().unwrap();
            *guard.asset_hits.entry(tag.clone()).or_default() += 1;
            let status = guard.asset_status.get(&tag).copied().unwrap_or(0);
            let bytes = guard.asset_bytes.get(&tag).cloned();
            let delay = guard.asset_delay.get(&tag).copied().unwrap_or_default();
            (status, bytes, delay)
        };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if status != 0 {
            return (
                StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                "mock failure",
            )
                .into_response();
        }
        let bytes = bytes.unwrap_or_else(super::support::test_plugin_wasm_bytes);
        (
            [(axum::http::header::CONTENT_TYPE, "application/wasm")],
            bytes,
        )
            .into_response()
    }

    #[allow(dead_code)]
    pub fn _json(value: Value) -> Json<Value> {
        Json(value)
    }

    #[allow(dead_code)]
    pub fn _empty() -> Value {
        json!({})
    }
}

/// The mock server state and the process-wide GitHub base env are shared: run p28 tests
/// one at a time.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

static STUB: OnceLock<()> = OnceLock::new();
static ENV: OnceLock<()> = OnceLock::new();

fn init_shared() {
    ENV.get_or_init(|| {
        // SAFETY: set once before the tests read it; every test sets the same value.
        unsafe {
            std::env::set_var("ATOMIC_ROUTER_GITHUB_BASE_URL", mock::url());
        }
    });
    STUB.get_or_init(|| {
        let _ = support::spawn_install_stub("p28");
    });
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

fn incompatible_wasm() -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/conformance/fixtures/wasm/incompatible.wasm"),
    )
    .expect("incompatible.wasm fixture")
}

fn allowed(org: &str, repo: &str) -> Vec<RegistryCandidate> {
    vec![RegistryCandidate {
        plugin_key: Some(format!("github:{org}/{repo}:test-plugin.wasm")),
        asset: "test-plugin.wasm".to_string(),
        version: "v2.0.0".to_string(),
        source: format!("github:{org}/{repo}:v2.0.0:test-plugin.wasm"),
        contract: Some(atomic_router_provider_host::bindings::CONTRACT.to_string()),
        sha256: Some(naming::sha256_hex(&support::test_plugin_wasm_bytes())),
        min_router_version: Some("0.0.1".to_string()),
        registry: "github:org/registry".to_string(),
    }]
}

struct MockRegistry {
    candidates: Mutex<Vec<RegistryCandidate>>,
    fail: Mutex<Option<RegistryError>>,
    delay_ms: AtomicU64,
    calls: AtomicUsize,
}

impl MockRegistry {
    fn new(candidates: Vec<RegistryCandidate>) -> Arc<Self> {
        Arc::new(Self {
            candidates: Mutex::new(candidates),
            fail: Mutex::new(None),
            delay_ms: AtomicU64::new(0),
            calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn set_fail(&self, error: Option<RegistryError>) {
        *self.fail.lock().unwrap() = error;
    }
}

impl RegistryIndex for MockRegistry {
    fn candidates<'a>(
        &'a self,
        _refresh: bool,
    ) -> atomic_router_control::plugin_updates::RegistryCandidatesFuture<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let delay = self.delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            if let Some(error) = self.fail.lock().unwrap().clone() {
                return vec![Err(error)];
            }
            let list = self.candidates.lock().unwrap().clone();
            vec![Ok(list)]
        })
    }
}

#[allow(dead_code)]
struct InProcess {
    _dir: tempfile::TempDir,
    control: Arc<Control>,
    updates: Arc<PluginUpdates>,
    registry: Arc<MockRegistry>,
    admin_base: String,
    token: String,
}

impl InProcess {
    async fn start(registry: Arc<MockRegistry>, enabled: bool, interval_s: i64) -> Self {
        init_shared();
        let dir = tempfile::tempdir().expect("tempdir");
        let managed_dir = dir.path().join("managed");
        std::fs::create_dir_all(&managed_dir).expect("managed");
        let db = Arc::new(Db::open(&managed_dir.join("router.sqlite3")).expect("db"));
        let settings_source: Arc<dyn SettingsSource> = db.clone();
        let host = Arc::new(
            ProviderHost::new(
                HostConfig {
                    cpu_budget_ms: 5_000,
                    memory_mib: 256,
                    max_instances: 4,
                    describe_ms: 5_000,
                    install_ms: 30_000,
                    sync_ms: 30_000,
                    tool_run_ms: 10_000,
                    media_ms: 10_000,
                    decision_ms: 10_000,
                    audio_ms: 10_000,
                    embedding_ms: 10_000,
                    total_ms: 0,
                },
                settings_source,
            )
            .expect("host"),
        );
        let token = "p28-admin-token-0123456789abcdef0123".to_string();
        std::fs::write(managed_dir.join("admin.token"), format!("{token}\n")).expect("admin.token");
        let control = Arc::new_cyclic(|weak| {
            let updates = Arc::new(PluginUpdates::new(
                weak.clone(),
                interval_s,
                registry.clone() as Arc<dyn RegistryIndex>,
                enabled,
            ));
            Control::new(
                db.clone(),
                host.clone(),
                managed_dir.clone(),
                token.clone(),
                64 * 1024 * 1024,
                0,
                1024 * 1024,
                0.0,
                "month".to_string(),
                Arc::new(AtomicU64::new(0)),
            )
            .with_plugin_updates(updates)
        });
        let updates = control.plugin_updates.clone().expect("attached");
        let router = atomic_router_control::router(control.clone());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind admin");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("tokio");
            axum::serve(listener, router).await.expect("serve admin");
        });
        Self {
            _dir: dir,
            control,
            updates,
            registry,
            admin_base: format!("http://{addr}/api/v1/admin"),
            token,
        }
    }

    async fn install_v1(&self, org: &str, repo: &str, asset: &str) -> String {
        let source = format!("github:{org}/{repo}:v1.0.0:{asset}");
        self.control
            .install_bytes(
                &source,
                support::test_plugin_wasm_bytes(),
                Duration::from_secs(30),
            )
            .await
            .expect("install v1");
        format!("github:{org}/{repo}:{asset}")
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        with_token: bool,
    ) -> (u16, Value) {
        let mut request =
            reqwest::Client::new().request(method, format!("{}{path}", self.admin_base));
        if with_token {
            request = request.bearer_auth(&self.token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status().as_u16();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        (status, body)
    }
}

async fn admin_req(
    base: &str,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}/api/v1/admin{path}"))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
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
        return serde_json::from_str(trimmed).expect("json");
    }
    let data = trimmed
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .expect("SSE data");
    serde_json::from_str(data).expect("json")
}

async fn mcp_call(mcp_url: &str, name: &str, arguments: Value) -> Value {
    let response = reqwest::Client::new()
        .post(mcp_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments, "_meta": mcp_meta() },
        }))
        .send()
        .await
        .expect("mcp request");
    assert_eq!(response.status().as_u16(), 200);
    parse_jsonrpc(&response.text().await.expect("body"))
}

#[tokio::test]
async fn p28_registry_check_offers_and_applies_preserving_settings_prices_data() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    let registry = MockRegistry::new(allowed("org", "repo"));
    let p = InProcess::start(registry.clone(), true, 21_600).await;
    let key = p.install_v1("org", "repo", "test-plugin.wasm").await;
    let slug = naming::slug(&key);

    // Operator state: a setting value, an operator model price and a data file.
    let (status, body) = p
        .request(
            reqwest::Method::PUT,
            &format!("/settings/{}/behavior", pid(&key)),
            Some(json!({ "value": "kept" })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = p
        .request(
            reqwest::Method::PUT,
            &format!("/models/{}/chat/test-chat/price", pid(&key)),
            Some(json!({ "price": { "currency": "USD", "rules": [{ "measure": "input_tokens", "rate": 9.0, "per": 1000.0 }] } })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let data_file = p
        .control
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("data")
        .join("precious.txt");
    std::fs::write(&data_file, "precious").expect("data file");

    // Case 1: check returns the newer compatible candidate and Plugin.update carries it.
    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["enabled"], true);
    assert_eq!(check["available_count"], 1, "{check}");
    assert_eq!(check["incompatible_count"], 0);
    assert!(check["checked_at"].is_string(), "{check}");
    let next = check["next_check_at"]
        .as_str()
        .expect("next_check_at on success");
    assert!(next > check["checked_at"].as_str().unwrap(), "{check}");
    assert!(check["last_error"].is_null(), "{check}");
    let item = &check["items"][0];
    assert_eq!(item["plugin_key"], key.as_str());
    assert_eq!(item["version"], "v2.0.0");
    assert_eq!(item["current_version"], "v1.0.0");
    assert_eq!(item["compatible"], true);
    assert_eq!(item["origin"], "registry");
    assert_eq!(item["registry"], "github:org/registry");
    assert_eq!(
        item["sha256"],
        naming::sha256_hex(&support::test_plugin_wasm_bytes())
    );
    assert_eq!(item["requires_router"], "0.0.1");
    assert_eq!(registry.calls(), 1, "one registry refresh per check");

    let (status, plugins) = p
        .request(reqwest::Method::GET, "/plugins", None, true)
        .await;
    assert_eq!(status, 200, "{plugins}");
    assert_eq!(plugins["items"][0]["update"]["version"], "v2.0.0");

    // Second check reuses the cache (304 semantics): one more registry call, same result.
    let (status, check2) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check2}");
    assert_eq!(registry.calls(), 2);
    assert_eq!(check2["items"][0]["version"], "v2.0.0");
    assert_eq!(check2["items"][0]["source"], item["source"]);

    // Case 5: apply keeps settings, operator prices and data; updates version/sha/source.
    let (status, updated) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&key)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["version"], "v2.0.0");
    assert_eq!(
        updated["source_ref"],
        "github:org/repo:v2.0.0:test-plugin.wasm"
    );
    assert_eq!(updated["status"], "active");
    assert!(updated["update"].is_null(), "{updated}");
    assert_eq!(
        updated["sha256"],
        naming::sha256_hex(&support::test_plugin_wasm_bytes())
    );

    let (_, settings) = p
        .request(
            reqwest::Method::GET,
            &format!("/settings?plugin_id={}", pid(&key)),
            None,
            true,
        )
        .await;
    let behavior = settings["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "behavior")
        .expect("behavior setting");
    assert_eq!(behavior["value"], "kept", "{settings}");
    let (_, models) = p.request(reqwest::Method::GET, "/models", None, true).await;
    let model = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["plugin_key"] == key.as_str() && item["declared_name"] == "test-chat")
        .expect("chat model");
    assert_eq!(model["price_source"], "operator", "{model}");
    assert_eq!(model["price"]["rules"][0]["rate"], 9.0, "{model}");
    assert!(model["plugin_price"]["rules"].is_array(), "{model}");
    assert_eq!(std::fs::read_to_string(&data_file).unwrap(), "precious");

    // The update row is cleared after the apply.
    let (_, after) = p
        .request(reqwest::Method::GET, "/plugins/updates", None, true)
        .await;
    assert_eq!(after["available_count"], 0, "{after}");
    assert_eq!(after["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn p28_incompatible_contract_and_router_version_are_shown_but_not_applied() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    let mut candidates = Vec::new();
    for (repo, contract, min_router) in [
        ("badc", Some("0.1.0"), None),
        ("oldr", None, Some("99.0.0")),
    ] {
        candidates.push(RegistryCandidate {
            plugin_key: Some(format!("github:org/{repo}:test-plugin.wasm")),
            asset: "test-plugin.wasm".to_string(),
            version: "v2.0.0".to_string(),
            source: format!("github:org/{repo}:v2.0.0:test-plugin.wasm"),
            contract: contract.map(|contract| {
                if contract.contains('@') {
                    contract.to_string()
                } else {
                    format!("atomic-router:provider@{contract}")
                }
            }),
            sha256: None,
            min_router_version: min_router.map(str::to_string),
            registry: "github:org/registry".to_string(),
        });
    }
    let registry = MockRegistry::new(candidates);
    let p = InProcess::start(registry, true, 21_600).await;
    let badc = p.install_v1("org", "badc", "test-plugin.wasm").await;
    let oldr = p.install_v1("org", "oldr", "test-plugin.wasm").await;

    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 0, "{check}");
    assert_eq!(check["incompatible_count"], 2, "{check}");
    let by_key = |key: &str| {
        check["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["plugin_key"] == key)
            .cloned()
            .unwrap()
    };
    let contract_item = by_key(&badc);
    assert_eq!(contract_item["compatible"], false);
    assert_eq!(contract_item["incompatibility"], "contract_mismatch");
    assert_eq!(
        contract_item["requires_contract"],
        "atomic-router:provider@0.1.0"
    );
    let router_item = by_key(&oldr);
    assert_eq!(router_item["compatible"], false);
    assert_eq!(router_item["incompatibility"], "router_too_old");
    assert_eq!(router_item["requires_router"], "99.0.0");

    // Case 2: applying an incompatible candidate is 409 conflict details.reason=incompatible.
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&badc)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["reason"], "incompatible");
    assert_eq!(
        body["error"]["details"]["requires_contract"],
        "atomic-router:provider@0.1.0"
    );
    assert_eq!(
        body["error"]["message"],
        format!(
            "{badc} update v2.0.0 requires provider contract atomic-router:provider@0.1.0; the running router provides {}",
            atomic_router_provider_host::bindings::CONTRACT
        )
    );
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&oldr)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "incompatible");
    assert_eq!(body["error"]["details"]["requires_router"], "99.0.0");
    assert_eq!(
        body["error"]["message"],
        format!(
            "{oldr} update v2.0.0 requires router >= 99.0.0 (running {})",
            env!("CARGO_PKG_VERSION")
        )
    );

    // update-all skips incompatible candidates and reports them.
    let (status, result) = p
        .request(reqwest::Method::POST, "/plugins/update-all", None, true)
        .await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["updated_count"], 0);
    assert_eq!(result["failed_count"], 0);
    let results = result["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert!(
        results
            .iter()
            .all(|outcome| outcome["status"] == "skipped" && outcome["reason"] == "incompatible")
    );
}

#[tokio::test]
async fn p28_same_or_older_version_offers_nothing_and_cross_key_is_left_to_replace() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    let registry = MockRegistry::new(vec![
        RegistryCandidate {
            plugin_key: Some("github:org/same:test-plugin.wasm".to_string()),
            asset: "test-plugin.wasm".to_string(),
            version: "v1.0.0".to_string(),
            source: "github:org/same:v1.0.0:test-plugin.wasm".to_string(),
            contract: None,
            sha256: None,
            min_router_version: None,
            registry: "github:org/registry".to_string(),
        },
        RegistryCandidate {
            plugin_key: Some("github:org/older:test-plugin.wasm".to_string()),
            asset: "test-plugin.wasm".to_string(),
            version: "v0.9.0".to_string(),
            source: "github:org/older:v0.9.0:test-plugin.wasm".to_string(),
            contract: None,
            sha256: None,
            min_router_version: None,
            registry: "github:org/registry".to_string(),
        },
        RegistryCandidate {
            plugin_key: Some("github:org/moved:test-plugin.wasm".to_string()),
            asset: "test-plugin.wasm".to_string(),
            version: "v2.0.0".to_string(),
            source: "github:org/plugins:v2.0.0:test-plugin.wasm".to_string(),
            contract: None,
            sha256: None,
            min_router_version: None,
            registry: "github:org/registry".to_string(),
        },
    ]);
    let p = InProcess::start(registry, true, 21_600).await;
    let same = p.install_v1("org", "same", "test-plugin.wasm").await;
    let _ = p.install_v1("org", "older", "test-plugin.wasm").await;
    let _ = p.install_v1("org", "moved", "test-plugin.wasm").await;
    let local_key = "local:demo";
    p.control
        .install_bytes(
            "/tmp/demo.wasm",
            support::test_plugin_wasm_bytes(),
            Duration::from_secs(30),
        )
        .await
        .ok();

    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["items"].as_array().unwrap().len(), 0, "{check}");

    // Case 4: no update row → 409 conflict details.reason=no_update.
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&same)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "no_update");
    assert_eq!(
        body["error"]["message"],
        format!("no compatible update is available for {same}")
    );

    // Unknown plugin → 404 not_found.
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            "/plugins/unknown-plugin/update",
            None,
            true,
        )
        .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
    let _ = local_key;
}

#[tokio::test]
async fn p28_checksum_mismatch_and_bad_contract_keep_the_previous_plugin() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    let wasm = support::test_plugin_wasm_bytes();
    let mut candidate = allowed("org", "repo").remove(0);
    candidate.sha256 = Some("0".repeat(64));
    let registry = MockRegistry::new(vec![candidate]);
    let p = InProcess::start(registry.clone(), true, 21_600).await;
    let key = p.install_v1("org", "repo", "test-plugin.wasm").await;
    let slug = naming::slug(&key);
    let data_file = p
        .control
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("data")
        .join("keep.txt");
    std::fs::write(&data_file, "keep").unwrap();
    let (status, _) = p
        .request(
            reqwest::Method::PUT,
            &format!("/settings/{}/behavior", pid(&key)),
            Some(json!({ "value": "kept" })),
            true,
        )
        .await;
    assert_eq!(status, 200);

    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 1, "{check}");

    // Case 7: sha256 mismatch → 502 install_failed stage verify, previous untouched, row kept.
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&key)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "verify");
    assert_eq!(body["error"]["details"]["reason"], "checksum_mismatch");
    assert_eq!(body["error"]["details"]["expected"], "0".repeat(64));
    assert_eq!(
        body["error"]["details"]["actual"],
        naming::sha256_hex(&wasm)
    );
    let plugin = p.control.db.get_plugin(&key).unwrap().unwrap();
    assert_eq!(plugin.version.as_deref(), Some("v1.0.0"));
    let (status, row) = p
        .request(reqwest::Method::GET, "/plugins/updates", None, true)
        .await;
    assert_eq!(status, 200, "{row}");
    assert_eq!(row["available_count"], 1, "row still offered: {row}");
    assert_eq!(row["items"][0]["last_error"]["kind"], "checksum");

    // Case 6: index declares the right sha256 but the downloaded wasm has a bad contract →
    // 409 incompatible, previous kept (no apply_plugin_incompatible clobber).
    let mut bad = allowed("org", "repo").remove(0);
    bad.sha256 = Some(naming::sha256_hex(&incompatible_wasm()));
    *registry.candidates.lock().unwrap() = vec![bad];
    mock::set_asset_bytes("v2.0.0", incompatible_wasm());
    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 1, "{check}");
    let (status, body) = p
        .request(
            reqwest::Method::POST,
            &format!("/plugins/{}/update", pid(&key)),
            None,
            true,
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["reason"], "incompatible");
    assert!(
        body["error"]["details"]["requires_contract"].is_string(),
        "{body}"
    );
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("the previous version was kept"),
        "{body}"
    );
    let plugin = p.control.db.get_plugin(&key).unwrap().unwrap();
    assert_eq!(plugin.status.as_str(), "active");
    assert_eq!(plugin.version.as_deref(), Some("v1.0.0"));
    let (_, settings) = p
        .request(
            reqwest::Method::GET,
            &format!("/settings?plugin_id={}", pid(&key)),
            None,
            true,
        )
        .await;
    assert!(
        settings["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "behavior" && item["value"] == "kept"),
        "settings kept: {settings}"
    );
    assert_eq!(std::fs::read_to_string(&data_file).unwrap(), "keep");
    mock::set_asset_bytes("v2.0.0", wasm);
}

#[tokio::test]
async fn p28_update_all_orders_dependencies_first_and_continues_after_failure() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    mock::set_asset_status("v3.0.0", 500);
    let mut candidates = Vec::new();
    for (asset, version, source_tag) in [
        ("a.wasm", "v2.0.0", "v2.0.0"),
        ("b.wasm", "v2.0.0", "v2.0.0"),
        ("c.wasm", "v3.0.0", "v3.0.0"),
        ("d.wasm", "v2.0.0", "v2.0.0"),
    ] {
        candidates.push(RegistryCandidate {
            plugin_key: Some(format!("github:org/repo:{asset}")),
            asset: asset.to_string(),
            version: version.to_string(),
            source: format!("github:org/repo:{source_tag}:{asset}"),
            contract: Some(atomic_router_provider_host::bindings::CONTRACT.to_string()),
            sha256: None,
            min_router_version: None,
            registry: "github:org/registry".to_string(),
        });
    }
    candidates[3].contract = Some("atomic-router:provider@0.1.0".to_string());
    let registry = MockRegistry::new(candidates);
    let p = InProcess::start(registry, true, 21_600).await;
    let a = p.install_v1("org", "repo", "a.wasm").await;
    let b = p.install_v1("org", "repo", "b.wasm").await;
    let c = p.install_v1("org", "repo", "c.wasm").await;
    let _d = p.install_v1("org", "repo", "d.wasm").await;
    // A depends on B.
    let mut plugin_a = p.control.db.get_plugin(&a).unwrap().unwrap();
    plugin_a.dependencies = vec!["github:org/repo:v1:b.wasm".to_string()];
    p.control.db.upsert_plugin(&plugin_a).unwrap();

    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 3, "{check}");
    assert_eq!(check["incompatible_count"], 1, "{check}");

    let (status, result) = p
        .request(reqwest::Method::POST, "/plugins/update-all", None, true)
        .await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["updated_count"], 2, "{result}");
    assert_eq!(result["failed_count"], 1, "{result}");
    let results = result["results"].as_array().unwrap();
    let statuses: Vec<(&str, &str)> = results
        .iter()
        .map(|outcome| {
            (
                outcome["plugin_key"].as_str().unwrap(),
                outcome["status"].as_str().unwrap(),
            )
        })
        .collect();
    // Dependency B (or independent C) first, never A before B; incompatible D skipped.
    let pos = |key: &str| statuses.iter().position(|(name, _)| *name == key).unwrap();
    assert!(pos(&b) < pos(&a), "{statuses:?}");
    assert_eq!(statuses[pos(&a)], (a.as_str(), "updated"), "{results:?}");
    assert_eq!(statuses[pos(&b)], (b.as_str(), "updated"), "{results:?}");
    assert_eq!(statuses[pos(&c)], (c.as_str(), "failed"), "{results:?}");
    let failed = &results[pos(&c)];
    assert_eq!(failed["error"]["code"], "install_failed", "{failed}");
    assert_eq!(failed["error"]["details"]["stage"], "fetch", "{failed}");
    assert_eq!(
        results.last().unwrap()["plugin_key"],
        "github:org/repo:d.wasm"
    );
    assert_eq!(results.last().unwrap()["status"], "skipped");
    assert_eq!(results.last().unwrap()["reason"], "incompatible");
    assert_eq!(
        p.control
            .db
            .get_plugin(&a)
            .unwrap()
            .unwrap()
            .version
            .as_deref(),
        Some("v2.0.0")
    );
    assert_eq!(
        p.control
            .db
            .get_plugin(&b)
            .unwrap()
            .unwrap()
            .version
            .as_deref(),
        Some("v2.0.0")
    );
    assert_eq!(
        p.control
            .db
            .get_plugin(&c)
            .unwrap()
            .unwrap()
            .version
            .as_deref(),
        Some("v1.0.0")
    );
}

#[tokio::test]
async fn p28_concurrency_disabled_and_offline_backoff() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    // Disabled: check returns enabled=false with zero registry/network calls; applies 409.
    let registry = MockRegistry::new(allowed("org", "repo"));
    let disabled = InProcess::start(registry.clone(), false, 21_600).await;
    let (status, check) = disabled
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["enabled"], false, "{check}");
    assert_eq!(registry.calls(), 0, "no registry call when disabled");
    assert_eq!(mock::total_latest_hits(), 0, "no github call when disabled");
    let (status, body) = disabled
        .request(reqwest::Method::POST, "/plugins/update-all", None, true)
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "update_disabled");
    let (status, body) = disabled
        .request(reqwest::Method::POST, "/plugins/any/update", None, true)
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "update_disabled");

    // Concurrency (cases 10 + check single-flight) against a delayed asset.
    let registry = MockRegistry::new(allowed("org", "repo"));
    let p = InProcess::start(registry.clone(), true, 21_600).await;
    let key = p.install_v1("org", "repo", "test-plugin.wasm").await;
    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 1);

    // Two parallel check calls share one registry refresh.
    registry.delay_ms.store(250, Ordering::SeqCst);
    let before = registry.calls();
    let (left, right) = tokio::join!(p.updates.check_now(true), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        p.updates.check_now(true).await
    });
    let _ = (left, right);
    assert_eq!(registry.calls() - before, 1, "check is single-flight");

    mock::set_asset_delay("v2.0.0", Duration::from_millis(400));
    let first = p.updates.clone();
    let second = p.updates.clone();
    let key_a = key.clone();
    let key_b = key.clone();
    let (one, two) = tokio::join!(
        tokio::spawn(async move { first.update_one(&key_a).await }),
        async {
            tokio::time::sleep(Duration::from_millis(80)).await;
            tokio::spawn(async move { second.update_one(&key_b).await }).await
        }
    );
    let one = one.expect("join");
    let two = two.expect("join");
    let (ok, conflict) = match (one, two) {
        (Ok(value), Err(error)) | (Err(error), Ok(value)) => (value, error),
        other => panic!("expected one success and one conflict, got {other:?}"),
    };
    assert_eq!(ok["version"], "v2.0.0");
    assert_eq!(conflict.code, "conflict");
    assert_eq!(
        conflict.details.as_ref().unwrap()["reason"],
        "update_in_progress"
    );
    mock::set_asset_delay("v2.0.0", Duration::ZERO);

    // update-all single-flight: one 200, one 409 update_all_in_progress.
    let mut next = allowed("org", "repo").remove(0);
    next.version = "v3.0.0".to_string();
    next.source = "github:org/repo:v3.0.0:test-plugin.wasm".to_string();
    *registry.candidates.lock().unwrap() = vec![next];
    let (status, check) = p
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 1, "{check}");
    mock::set_asset_delay("v3.0.0", Duration::from_millis(400));
    let a = p.updates.clone();
    let b = p.updates.clone();
    let (all_one, all_two) =
        tokio::join!(tokio::spawn(async move { a.update_all().await }), async {
            tokio::time::sleep(Duration::from_millis(80)).await;
            tokio::spawn(async move { b.update_all().await }).await
        });
    let all_one = all_one.expect("join").expect("first update_all");
    assert_eq!(all_one["updated_count"], 1, "{all_one}");
    let all_two = all_two.expect("join");
    assert_eq!(all_two.as_ref().unwrap_err().code, "conflict");
    assert_eq!(
        all_two.unwrap_err().details.unwrap()["reason"],
        "update_all_in_progress"
    );
    mock::set_asset_delay("v3.0.0", Duration::ZERO);

    // Offline / failing registry: last_error.kind=network, backoff 1h ±10%, cached rows stay.
    mock::reset();
    let mut candidate = allowed("org", "repo").remove(0);
    candidate.version = "v3.0.0".to_string();
    candidate.source = "github:org/repo:v3.0.0:test-plugin.wasm".to_string();
    let registry = MockRegistry::new(vec![candidate]);
    let offline = InProcess::start(registry.clone(), true, 21_600).await;
    let key = offline.install_v1("org", "repo", "test-plugin.wasm").await;
    let (status, check) = offline
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["available_count"], 1, "{check}");
    registry.set_fail(Some(RegistryError::new(
        "network",
        Some("github:org/registry".to_string()),
        "registry unreachable",
    )));
    let (status, failed) = offline
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{failed}");
    assert_eq!(failed["last_error"]["kind"], "network", "{failed}");
    assert_ne!(failed["last_error"]["kind"], "other");
    assert_eq!(failed["available_count"], 1, "cached rows stay: {failed}");
    assert_eq!(failed["items"][0]["plugin_key"], key.as_str());
    let next = failed["next_check_at"].as_str().expect("next_check_at");
    let retry_at = failed["last_error"]["retry_at"].as_str().expect("retry_at");
    assert_eq!(next, retry_at);
    let meta = offline.control.db.get_plugin_update_meta().unwrap();
    assert_eq!(meta.failures, 1);
    let delay = meta.next_check_at.unwrap() - meta.checked_at.unwrap();
    assert!(
        (3_240_000..=3_960_000).contains(&delay),
        "backoff ~1h ±10%: {delay}"
    );
    // A successful check clears the failure state.
    registry.set_fail(None);
    let (status, ok) = offline
        .request(reqwest::Method::POST, "/plugins/updates/check", None, true)
        .await;
    assert_eq!(status, 200, "{ok}");
    assert!(ok["last_error"].is_null(), "{ok}");
    assert!(ok["next_check_at"].is_string(), "{ok}");
    let meta = offline.control.db.get_plugin_update_meta().unwrap();
    assert_eq!(meta.failures, 0);
}

#[tokio::test]
async fn p28_routes_auth_envelopes_and_static_priority() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    let registry = MockRegistry::new(allowed("org", "repo"));
    let p = InProcess::start(registry, true, 21_600).await;
    // Missing bearer → 401; the static /plugins/updates route wins over /plugins/{plugin_id}.
    let (status, body) = p
        .request(reqwest::Method::GET, "/plugins/updates", None, false)
        .await;
    assert_eq!(status, 401, "{body}");
    let (status, body) = p
        .request(reqwest::Method::GET, "/plugins/updates", None, true)
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["items"].is_array(), "{body}");
    assert!(body["available_count"].is_number(), "{body}");

    // A plugin installed with asset stem `updates` does not shadow GET /plugins/updates.
    let source = "github:org/repo:v1:updates.wasm";
    p.control
        .install_bytes(
            source,
            support::test_plugin_wasm_bytes(),
            Duration::from_secs(30),
        )
        .await
        .expect("install updates.wasm");
    let (status, body) = p
        .request(reqwest::Method::GET, "/plugins/updates", None, true)
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["items"].is_array(), "{body}");
    let (status, body) = p
        .request(
            reqwest::Method::GET,
            &format!("/plugins/{}", pid("github:org/repo:updates.wasm")),
            None,
            true,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["plugin"]["plugin_key"], "github:org/repo:updates.wasm");

    // Wrong method on the static route is 405 (not a plugin id lookup).
    let (status, body) = p
        .request(reqwest::Method::DELETE, "/plugins/updates", None, true)
        .await;
    assert_eq!(status, 405, "{body}");
    assert_eq!(body["error"]["code"], "method_not_allowed");

    // MCP parity on the in-process control.
    let listed = p
        .control
        .call_admin_op("admin_plugins_updates", json!({}))
        .await
        .expect("op exists")
        .expect("call ok");
    assert!(listed["items"].is_array());
    let checked = p
        .control
        .call_admin_op("admin_plugins_updates_check", json!({}))
        .await
        .expect("op exists")
        .expect("call ok");
    assert_eq!(checked["enabled"], true);
    let all = p
        .control
        .call_admin_op("admin_plugins_update_all", json!({}))
        .await
        .expect("op exists")
        .expect("call ok");
    assert!(all["results"].is_array());
    let missing = p
        .control
        .call_admin_op("admin_plugins_update", json!({ "plugin_id": "nope" }))
        .await
        .expect("op exists");
    assert_eq!(missing.unwrap_err().code, "not_found");
}

#[tokio::test]
async fn p28_binary_github_fallback_preserves_state_and_mcp_parity() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    init_shared();
    let org = "org";
    let repo = "fallback";
    mock::set_latest(org, repo, "v2.0.0");
    let base = mock::url();
    let config = "[update]\nenabled = true\ncheck_interval_s = 0\nplugin_check_interval_s = 0\nupdate_plugins = false\n";
    let h = Harness::start_with_env(config, &[("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())]);
    let admin_base = format!("http://{}", h.admin_addr);
    let token = h.admin_token.clone();
    let source_v1 = format!("github:{org}/{repo}:v1.0.0:test-plugin.wasm");
    let key = format!("github:{org}/{repo}:test-plugin.wasm");
    let slug = naming::slug(&key);

    // Install v1 with a setting value, then an operator price and a data file.
    let (status, installed) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins",
        Some(
            json!({ "source": source_v1, "settings": { "api_key": "secret", "behavior": "keep" } }),
        ),
    )
    .await;
    assert_eq!(status, 200, "{installed}");
    assert_eq!(installed["version"], "v1.0.0");
    assert!(installed["update"].is_null(), "{installed}");
    let plugin_id = installed["id"].as_str().unwrap().to_string();
    let (status, body) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::PUT,
        &format!("/models/{}/chat/test-chat/price", pid(&plugin_id)),
        Some(json!({ "price": { "currency": "USD", "rules": [{ "measure": "input_tokens", "rate": 7.0, "per": 1000.0 }] } })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let data_file = h
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("data")
        .join("keep.txt");
    std::fs::write(&data_file, "kept-by-update").unwrap();

    // Case 14: one /releases/latest redirect per distinct (org, repo).
    let (status, check) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/updates/check",
        None,
    )
    .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(mock::latest_hits(org, repo), 1, "{check}");
    assert_eq!(check["available_count"], 1, "{check}");
    let item = &check["items"][0];
    assert_eq!(item["origin"], "github", "{check}");
    assert_eq!(item["version"], "v2.0.0");
    assert_eq!(item["contract"], Value::Null);
    assert_eq!(
        item["sha256"],
        naming::sha256_hex(&support::test_plugin_wasm_bytes()),
        "GitHub candidates pin the downloaded asset sha256 (S4)"
    );
    assert_eq!(item["verified"], true);
    assert_eq!(item["compatible"], true);
    assert_eq!(item["requires_router"], Value::Null);
    assert_eq!(
        item["source"],
        format!("github:{org}/{repo}:v2.0.0:test-plugin.wasm")
    );

    // Case 12: plugin_check_interval_s = 0 → no background check (manual still works).
    let (status, check2) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/updates/check",
        None,
    )
    .await;
    assert_eq!(status, 200, "{check2}");
    assert_eq!(mock::latest_hits(org, repo), 2, "manual check refreshes");

    // GET /plugins carries `update`.
    let (status, plugins) =
        admin_req(&admin_base, &token, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(status, 200, "{plugins}");
    assert_eq!(
        plugins["items"][0]["update"]["version"], "v2.0.0",
        "{plugins}"
    );

    // Apply through the short ref; state survives.
    let (status, updated) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/test-plugin/update",
        None,
    )
    .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["version"], "v2.0.0");
    assert_eq!(
        updated["source_ref"],
        format!("github:{org}/{repo}:v2.0.0:test-plugin.wasm")
    );
    assert!(updated["update"].is_null(), "{updated}");
    let (status, settings) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::GET,
        &format!("/settings?plugin_id={}", pid(&key)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{settings}");
    let behavior = settings["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "behavior")
        .expect("behavior");
    assert_eq!(behavior["value"], "keep", "{settings}");
    let (_, models) = admin_req(&admin_base, &token, reqwest::Method::GET, "/models", None).await;
    let model = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["plugin_key"] == key.as_str() && item["declared_name"] == "test-chat")
        .expect("chat model");
    assert_eq!(model["price_source"], "operator", "{model}");
    assert_eq!(model["price"]["rules"][0]["rate"], 7.0, "{model}");
    assert_eq!(
        std::fs::read_to_string(&data_file).unwrap(),
        "kept-by-update"
    );

    // Case 15: ops 26–29 callable as MCP tools.
    let mcp_url = h.mcp_url("/mcp");
    let updates = mcp_call(&mcp_url, "admin_plugins_updates", json!({})).await;
    let payload: Value =
        serde_json::from_str(updates["result"]["content"][0]["text"].as_str().unwrap())
            .expect("json");
    assert!(payload["items"].is_array(), "{payload}");
    assert_eq!(payload["available_count"], 0, "{payload}");
    let check = mcp_call(&mcp_url, "admin_plugins_updates_check", json!({})).await;
    let payload: Value =
        serde_json::from_str(check["result"]["content"][0]["text"].as_str().unwrap())
            .expect("json");
    assert_eq!(payload["enabled"], true, "{payload}");
    let update_all = mcp_call(&mcp_url, "admin_plugins_update_all", json!({})).await;
    let payload: Value =
        serde_json::from_str(update_all["result"]["content"][0]["text"].as_str().unwrap())
            .expect("json");
    assert_eq!(payload["updated_count"], 0, "{payload}");
    assert!(payload["results"].is_array(), "{payload}");
    let update = mcp_call(
        &mcp_url,
        "admin_plugins_update",
        json!({ "plugin_id": "test-plugin" }),
    )
    .await;
    let text = update["result"]["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    assert!(
        update["result"]["isError"] == true || payload["error"]["code"] == "conflict",
        "{update}"
    );
}

#[tokio::test]
async fn p28_binary_disabled_makes_zero_requests_and_applies_409() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    init_shared();
    let hits_before = mock::total_latest_hits();
    let base = mock::url();
    let config =
        "[update]\nenabled = false\ncheck_interval_s = 0\nplugin_check_interval_s = 21600\n";
    let h = Harness::start_with_env(config, &[("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())]);
    let admin_base = format!("http://{}", h.admin_addr);
    let token = h.admin_token.clone();
    let (status, check) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/updates/check",
        None,
    )
    .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(check["enabled"], false, "{check}");
    assert_eq!(check["items"].as_array().unwrap().len(), 0);
    assert_eq!(
        mock::total_latest_hits(),
        hits_before,
        "zero network when disabled"
    );
    let (status, body) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/test-plugin/update",
        None,
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "update_disabled");
    let (status, body) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/update-all",
        None,
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "update_disabled");
    let (status, listed) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::GET,
        "/plugins/updates",
        None,
    )
    .await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["enabled"], false, "{listed}");
}

#[tokio::test]
async fn p28_binary_github_fallback_etag_like_reuse_and_shared_repo_request() {
    let _serial = SERIAL.lock().await;
    mock::reset();
    init_shared();
    let org = "org";
    let repo = "shared";
    mock::set_latest(org, repo, "v2.0.0");
    let base = mock::url();
    let config = "[update]\nenabled = true\ncheck_interval_s = 0\nplugin_check_interval_s = 0\nupdate_plugins = false\n";
    let h = Harness::start_with_env(config, &[("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())]);
    let admin_base = format!("http://{}", h.admin_addr);
    let token = h.admin_token.clone();
    // Two plugins in the same repo → one /releases/latest request per check.
    for asset in ["one.wasm", "two.wasm"] {
        let (status, body) = admin_req(
            &admin_base,
            &token,
            reqwest::Method::POST,
            "/plugins",
            Some(json!({ "source": format!("github:{org}/{repo}:v1.0.0:{asset}"), "settings": { "api_key": "k" } })),
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }
    mock::reset();
    mock::set_latest(org, repo, "v2.0.0");
    let (status, check) = admin_req(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins/updates/check",
        None,
    )
    .await;
    assert_eq!(status, 200, "{check}");
    assert_eq!(
        mock::latest_hits(org, repo),
        1,
        "one request for the repo: {check}"
    );
    assert_eq!(check["items"].as_array().unwrap().len(), 2, "{check}");
    let _ = HashMap::<String, String>::new();
}

/// The boot wiring uses the real `StoreRegistryIndex` over the `registries` table (S1
/// seam, D265/D281): a synced registry row feeds candidates without any mock trait.
#[tokio::test]
async fn p28_store_registry_index_reads_real_registry_rows() {
    init_shared();
    let dir = tempfile::tempdir().expect("tempdir");
    let managed_dir = dir.path().join("managed");
    std::fs::create_dir_all(&managed_dir).expect("managed");
    let db = Arc::new(Db::open(&managed_dir.join("router.sqlite3")).expect("db"));
    let settings_source: Arc<dyn SettingsSource> = db.clone();
    let host = Arc::new(
        ProviderHost::new(
            HostConfig {
                cpu_budget_ms: 5_000,
                memory_mib: 256,
                max_instances: 4,
                describe_ms: 5_000,
                install_ms: 30_000,
                sync_ms: 30_000,
                tool_run_ms: 10_000,
                media_ms: 10_000,
                decision_ms: 10_000,
                audio_ms: 10_000,
                embedding_ms: 10_000,
                total_ms: 0,
            },
            settings_source,
        )
        .expect("host"),
    );
    let token = "p28-store-registry-token-0123456789abc".to_string();
    let control = Arc::new_cyclic(|weak| {
        let updates = Arc::new(PluginUpdates::new(
            weak.clone(),
            21_600,
            Arc::new(atomic_router_control::registries::StoreRegistryIndex::new(
                weak.clone(),
            )),
            true,
        ));
        Control::new(
            db.clone(),
            host.clone(),
            managed_dir.clone(),
            token.clone(),
            64 * 1024 * 1024,
            0,
            1024 * 1024,
            0.0,
            "month".to_string(),
            Arc::new(AtomicU64::new(0)),
        )
        .with_registries(vec!["github:org/repo".to_string()], 21_600, 15_000)
        .with_plugin_updates(updates)
    });
    let asset = "atomic_router_provider_test.wasm";
    let source_v1 = format!("github:org/repo:v1.0.0:{asset}");
    control
        .install_bytes(
            &source_v1,
            support::test_plugin_wasm_bytes(),
            Duration::from_secs(30),
        )
        .await
        .expect("install v1");
    let key = format!("github:org/repo:{asset}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let index = json!({
        "schema": 1,
        "name": "org/repo",
        "plugins": [{
            "id": "test",
            "name": "Test",
            "description": "test plugin",
            "author": "aimlapi",
            "version": "v2.0.0",
            "contract": "0.4.0",
            "min_router_version": "0.0.1",
            "asset": asset,
            "sha256": naming::sha256_hex(&support::test_plugin_wasm_bytes()),
            "size_bytes": support::test_plugin_wasm_bytes().len() as u64,
            "dependencies": [],
        }],
    })
    .to_string();
    db.insert_registry(&RegistryRow {
        id: "github:org/repo".to_string(),
        kind: "custom".to_string(),
        state: "active".to_string(),
        repo: "org/repo".to_string(),
        index_json: Some(index.clone()),
        etag: None,
        index_sha256: Some(naming::sha256_hex(index.as_bytes())),
        plugin_count: 1,
        synced_at: now,
        last_checked_at: now,
        sync_error: None,
        added_at: now,
        updated_at: now,
    })
    .expect("insert registry");
    let store_index =
        atomic_router_control::registries::StoreRegistryIndex::new(Arc::downgrade(&control));
    let cands = RegistryIndex::candidates(&store_index, false).await;
    assert_eq!(cands.len(), 1, "{cands:?}");
    assert_eq!(cands[0].as_ref().expect("ok").len(), 1, "{cands:?}");
    let check = control
        .plugin_updates
        .as_ref()
        .expect("attached")
        .check_now(false)
        .await;
    assert_eq!(check["available_count"], 1, "{check}");
    let item = &check["items"][0];
    assert_eq!(item["plugin_key"], key.as_str());
    assert_eq!(item["version"], "v2.0.0");
    assert_eq!(item["origin"], "registry");
    assert_eq!(item["registry"], "github:org/repo");
    assert_eq!(item["source"], format!("github:org/repo:v2.0.0:{asset}"));
}
