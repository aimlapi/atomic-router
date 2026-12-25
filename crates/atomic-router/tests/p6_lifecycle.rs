//! P6 named tests (spec/implementation-plan.md "Test plan — named cases") plus coverage
//! extras for bundled skills, boot default plugins, retention prune and the telemetry drop.

mod harness;
mod support;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_provider_host::{HostConfig, ProviderHost};
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, PluginStatus, RequestKind, RequestStatus, WireFormat,
};
use atomic_router_store::Db;
use atomic_router_store::rows::{AttemptRow, RequestRow};
use harness::Harness;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

// --- shared helpers --------------------------------------------------------------------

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
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

async fn admin_post(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::POST, path, Some(body)).await
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::PUT, path, Some(body)).await
}

async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> (String, String) {
    let wasm = support::test_plugin_wasm_bytes();
    let path = h.home.path().join(format!("{name}.wasm"));
    std::fs::write(&path, wasm).expect("write plugin copy");
    let base = support::base(upstream_id);
    let (status, body) = admin_post(
        h,
        "/plugins",
        json!({
            "source": path.to_string_lossy(),
            "settings": { "upstream_url": base },
        }),
    )
    .await;
    assert_eq!(status, 200, "install {name} failed: {body}");
    assert_eq!(body["status"], "active", "{body}");
    (body["id"].as_str().unwrap().to_string(), base)
}

async fn set_setting(h: &Harness, plugin_id: &str, name: &str, value: Value) {
    let (status, body) = admin_put(
        h,
        &format!("/settings/{}/{}", pid(plugin_id), name),
        json!({ "value": value }),
    )
    .await;
    assert_eq!(status, 200, "set {name} failed: {body}");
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

/// Sends one stateless 2026-07-28 JSON-RPC request to `/mcp` with the required SEP-2243
/// headers (`Mcp-Method`, plus `Mcp-Name` for `tools/call` and `resources/read`).
async fn mcp_rpc(h: &Harness, method: &str, mut params: Value) -> (u16, HeaderMap, Value) {
    if let Some(map) = params.as_object_mut() {
        map.insert("_meta".to_string(), mcp_meta());
    }
    let mut request = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", method)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        }));
    let name_header = match method {
        "tools/call" => params
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        "resources/read" => params
            .get("uri")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    };
    if let Some(name) = name_header {
        request = request.header("Mcp-Name", name);
    }
    let response = request.send().await.expect("mcp request");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.expect("mcp body");
    (status, headers, parse_jsonrpc(&text))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn request_row(id: &str, started_at: i64) -> RequestRow {
    RequestRow {
        id: id.to_string(),
        started_at,
        finished_at: started_at + 5,
        kind: RequestKind::Chat,
        wire_format: WireFormat::OpenaiChat,
        model: Some("test-chat".to_string()),
        status: RequestStatus::Ok,
        http_status: Some(200),
        latency_ms: 5,
        tokens_in: 1,
        tokens_out: 2,
        cached_tokens_in: 0,
        cost_usd: 0.0,
        error_code: None,
        error_message: None,
        attempts: 1,
        tool_rounds: 0,
        prompt_tokens_router: None,
        prompt_tokens_merged_tools: None,
        prompt_tokens_client: None,
        media_output: None,
    }
}

fn attempt_row(request_id: &str, started_at: i64) -> AttemptRow {
    AttemptRow {
        id: format!("{request_id}-a"),
        request_id: request_id.to_string(),
        attempt_index: 0,
        kind: AttemptKind::Model,
        plugin_id: Some("local:x".to_string()),
        provider_model: Some("test-chat".to_string()),
        entry: None,
        status: AttemptStatus::Ok,
        http_status: None,
        latency_ms: 5,
        tokens_in: 1,
        tokens_out: 2,
        cached_tokens_in: 0,
        cost_usd: 0.0,
        usage: None,
        error_code: None,
        error_message: None,
        started_at,
    }
}

/// One process-wide HTTP stub on the test plugin's default `upstream_url`
/// (`http://127.0.0.1:18080`) answering `GET /install` 200 so install hooks with no
/// settings succeed (the test plugin's default upstream_url).
fn install_stub() {
    static STUB: OnceLock<()> = OnceLock::new();
    STUB.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:18080")
            .expect("bind 127.0.0.1:18080 install stub");
        listener.set_nonblocking(true).expect("nonblocking stub");
        std::thread::Builder::new()
            .name("p6-install-stub".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("stub runtime");
                runtime.block_on(async move {
                    let listener =
                        tokio::net::TcpListener::from_std(listener).expect("tokio stub listener");
                    let app = axum::Router::new().route(
                        "/install",
                        axum::routing::get(|| async { axum::Json(json!({})) }),
                    );
                    let _ = axum::serve(listener, app).await;
                });
            })
            .expect("spawn install stub thread");
    });
}

#[derive(Clone)]
struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
    type Writer = CaptureWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl std::io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// --- p6_bundled_skills -----------------------------------------------------------------

#[tokio::test]
async fn p6_bundled_skills() {
    let h = Harness::start();
    let (_plugin_id, _) = install_plugin(&h, "skills", "skills1").await;
    let plugin_uri = "skill://local_skills/test-skill/SKILL.md";
    let router_uri = "skill://router/atomic-router/SKILL.md";
    let plugins_uri = "skill://router/atomic-router-plugins/SKILL.md";
    let security_uri = "skill://router/atomic-router-security/SKILL.md";
    let add_uri = "skill://router/add-a-plugin/SKILL.md";

    // initialize: instructions name all four bundled skills and the read path (D47, D153).
    let init = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "p6", "version": "1.0"},
            },
        }))
        .send()
        .await
        .expect("initialize");
    assert_eq!(init.status(), 200);
    let init: Value = init.json().await.expect("initialize JSON");
    let instructions = init["result"]["instructions"]
        .as_str()
        .expect("instructions");
    for needle in [
        "atomic-router",
        "atomic-router-plugins",
        "atomic-router-security",
        "add-a-plugin",
        "skills/get",
        "resources/read",
        "search_tool",
    ] {
        assert!(
            instructions.contains(needle),
            "instructions missing {needle}: {instructions}"
        );
    }

    // skills/list: the four bundled router skills + the plugin skill, ordered by URI.
    let (status, _, list) = mcp_rpc(&h, "skills/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    let skills = list["result"]["skills"].as_array().unwrap();
    let uris: Vec<&str> = skills
        .iter()
        .map(|skill| skill["uri"].as_str().unwrap())
        .collect();
    assert_eq!(
        uris,
        vec![plugin_uri, add_uri, plugins_uri, security_uri, router_uri],
        "{list}"
    );

    let bundled = skills
        .iter()
        .find(|skill| skill["uri"] == router_uri)
        .expect("bundled atomic-router skill");
    assert_eq!(bundled["frontmatter"]["name"], "atomic-router");
    assert!(
        bundled["frontmatter"]["description"]
            .as_str()
            .unwrap()
            .contains("router")
    );
    let add = skills
        .iter()
        .find(|skill| skill["uri"] == add_uri)
        .expect("bundled add-a-plugin skill");
    assert_eq!(add["frontmatter"]["name"], "add-a-plugin");
    let plugin = skills
        .iter()
        .find(|skill| skill["uri"] == plugin_uri)
        .expect("plugin skill");
    assert_eq!(plugin["frontmatter"]["name"], "test-skill");

    // skills/get by URI (bundled and plugin).
    for uri in [router_uri, plugins_uri, security_uri, add_uri, plugin_uri] {
        let (status, _, get) = mcp_rpc(&h, "skills/get", json!({"uri": uri})).await;
        assert_eq!(status, 200, "{uri}: {get}");
        assert_eq!(get["result"]["skill"]["uri"], uri, "{get}");
    }

    // resources/list: one SKILL.md resource per skill.
    let (status, _, resources_list) = mcp_rpc(&h, "resources/list", json!({})).await;
    assert_eq!(status, 200, "{resources_list}");
    let listed = resources_list["result"]["resources"].as_array().unwrap();
    assert_eq!(listed.len(), 5, "{resources_list}");
    for uri in [router_uri, plugins_uri, security_uri, add_uri, plugin_uri] {
        let resource = listed
            .iter()
            .find(|resource| resource["uri"] == uri)
            .unwrap_or_else(|| panic!("resource {uri} missing: {resources_list}"));
        assert_eq!(resource["mimeType"], "text/markdown");
    }

    // resources/read: bundled skills come from the embedded files, plugin skills from the
    // slug's row.
    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": router_uri})).await;
    assert_eq!(status, 200, "{read}");
    let contents = &read["result"]["contents"][0];
    assert_eq!(contents["uri"], router_uri);
    assert_eq!(contents["mimeType"], "text/markdown");
    let router_text = contents["text"].as_str().unwrap();
    for needle in [
        "/v1/models",
        "search_tool",
        "admin_",
        "add-a-plugin",
        "atomic-router-plugins",
        "atomic-router-security",
    ] {
        assert!(
            router_text.contains(needle),
            "atomic-router skill missing {needle}"
        );
    }

    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": add_uri})).await;
    assert_eq!(status, 200, "{read}");
    let add_text = read["result"]["contents"][0]["text"].as_str().unwrap();
    for needle in [
        "atomic-router:provider@0.2.0",
        "admin_plugins_install",
        "wasm32-wasip2",
    ] {
        assert!(
            add_text.contains(needle),
            "add-a-plugin skill missing {needle}"
        );
    }

    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": plugins_uri})).await;
    assert_eq!(status, 200, "{read}");
    let plugins_text = read["result"]["contents"][0]["text"].as_str().unwrap();
    for needle in [
        "catalog_ttl_s",
        "admin_plugins_refresh",
        "call-plugin",
        "merge_max",
    ] {
        assert!(
            plugins_text.contains(needle),
            "atomic-router-plugins skill missing {needle}"
        );
    }

    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": security_uri})).await;
    assert_eq!(status, 200, "{read}");
    let security_text = read["result"]["contents"][0]["text"].as_str().unwrap();
    for needle in ["admin_*", "reveal", "confirmation", "budget_usd"] {
        assert!(
            security_text.contains(needle),
            "atomic-router-security skill missing {needle}"
        );
    }

    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": plugin_uri})).await;
    assert_eq!(status, 200, "{read}");
    assert!(
        read["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Test skill body.")
    );

    // Unknown router skill / non-SKILL.md path → resource not found.
    let (_, _, missing) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://router/atomic-router/OTHER.md"}),
    )
    .await;
    assert_eq!(missing["error"]["code"], -32602, "{missing}");

    // Bundled skills are embedded in the binary, not rows in `skills` (D104).
    let db = Db::open(&h.database_path).expect("open db");
    let rows = db.list_skills().expect("list skills");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].name, "test-skill");
}

// --- p6_boot_default_plugin ------------------------------------------------------------

#[tokio::test]
async fn p6_boot_default_plugin() {
    install_stub();
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("db"));
    let host = Arc::new(
        ProviderHost::new(
            HostConfig {
                cpu_budget_ms: 5_000,
                memory_mib: 256,
                max_instances: 8,
                describe_ms: 5_000,
                install_ms: 30_000,
                sync_ms: 180_000,
                tool_run_ms: 60_000,
                media_ms: 300_000,
                decision_ms: 30_000,
                audio_ms: 300_000,
                embedding_ms: 30_000,
                total_ms: 600_000,
            },
            db.clone(),
        )
        .expect("host"),
    );
    let control = atomic_router_control::Control::new(
        db.clone(),
        host,
        dir.path().to_path_buf(),
        "token".to_string(),
        64 * 1024 * 1024,
        10_000,
        10 * 1024 * 1024,
        0.0,
        "month".to_string(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    );

    let fail_id = "github:org/fail:v1:test-plugin.wasm";
    let good_id = "github:org/repo:v1:test-plugin.wasm";
    let incompatible_id = "github:org/incompat:v1:test-plugin.wasm";
    let second_id = "github:org/second:v1:test-plugin.wasm";
    let good_key = "github:org/repo:test-plugin.wasm";
    let incompatible_key = "github:org/incompat:test-plugin.wasm";
    let wasm = support::test_plugin_wasm_bytes();
    let incompatible = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../conformance/fixtures/wasm/incompatible.wasm"),
    )
    .expect("incompatible.wasm fixture");

    let calls: Mutex<HashMap<String, usize>> = Mutex::new(HashMap::new());
    let fetch = |id: &str| -> Result<Vec<u8>, String> {
        *calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(id.to_string())
            .or_default() += 1;
        match id {
            "github:org/repo:v1:test-plugin.wasm" => Ok(wasm.clone()),
            "github:org/second:v1:test-plugin.wasm" => Ok(wasm.clone()),
            "github:org/incompat:v1:test-plugin.wasm" => Ok(incompatible.clone()),
            other => Err(format!("network down for {other}")),
        }
    };

    let logs = Arc::new(Mutex::new(Vec::<u8>::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(CaptureWriter(logs.clone()))
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let ids: Vec<String> = [fail_id, good_id, incompatible_id, second_id]
        .iter()
        .map(|id| (*id).to_string())
        .collect();
    atomic_router::boot_default_plugins(&ids, &fetch, &control).await;

    let plugins = db.list_plugins().expect("list plugins");
    let good = plugins
        .iter()
        .find(|plugin| plugin.plugin_key == good_key)
        .unwrap_or_else(|| panic!("missing plugin installed: {plugins:?}"));
    assert_eq!(good.id, good_id);
    assert_eq!(good.status, PluginStatus::Active);
    assert_eq!(good.source.as_str(), "github");
    assert_eq!(good.version.as_deref(), Some("v1"));
    assert!(good.described_at > 0);
    assert!(good.hosts.iter().any(|host| host == "127.0.0.1"));
    assert!(
        db.get_model(
            good_key,
            atomic_router_shared::surface::Surface::Chat,
            "test-chat"
        )
        .unwrap()
        .is_some()
    );

    let second = plugins
        .iter()
        .find(|plugin| plugin.plugin_key == "github:org/second:test-plugin.wasm")
        .expect("second plugin installed");
    assert_eq!(second.status, PluginStatus::Active);

    // Incompatible: record written, no catalog rows, no data dir (D84/D105).
    let incompatible_row = plugins
        .iter()
        .find(|plugin| plugin.plugin_key == incompatible_key)
        .expect("incompatible record");
    assert_eq!(incompatible_row.status, PluginStatus::Incompatible);
    assert_eq!(incompatible_row.contract, "");
    assert_eq!(incompatible_row.described_at, 0);
    assert!(incompatible_row.hosts.is_empty());
    let incompatible_data = dir
        .path()
        .join("plugins")
        .join(&incompatible_row.slug)
        .join("data");
    assert!(
        !incompatible_data.exists(),
        "incompatible install has no data dir"
    );
    assert!(
        dir.path()
            .join("plugins")
            .join(&incompatible_row.slug)
            .join("module.wasm")
            .exists()
    );

    // The failing id is absent and the other ids installed (failure warns and continues).
    assert!(
        !plugins
            .iter()
            .any(|plugin| plugin.plugin_key == "github:org/fail:test-plugin.wasm")
    );
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.get(good_id), Some(&1));
        assert_eq!(calls.get(second_id), Some(&1));
        assert_eq!(calls.get(incompatible_id), Some(&1));
        assert_eq!(calls.get(fail_id), Some(&1));
    }
    let captured = String::from_utf8(
        logs.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    )
    .unwrap();
    assert!(
        captured.contains("boot default plugin fetch failed"),
        "missing fetch warning: {captured}"
    );
    assert!(captured.contains("network down"), "{captured}");

    // A second boot pass skips every installed key (any tag) and never changes it.
    atomic_router::boot_default_plugins(&ids, &fetch, &control).await;
    {
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls.get(good_id),
            Some(&1),
            "installed key must be skipped"
        );
        assert_eq!(calls.get(second_id), Some(&1));
        assert_eq!(calls.get(incompatible_id), Some(&1));
        assert_eq!(
            calls.get(fail_id),
            Some(&2),
            "missing key is retried next boot"
        );
    }

    // M-5: missing default plugins are fetched concurrently (bounded workers). A barrier
    // of 2 only releases if two fetches overlap.
    let barrier = std::sync::Barrier::new(2);
    let par_fetch = |id: &str| -> Result<Vec<u8>, String> {
        if id.contains("par1") || id.contains("par2") {
            barrier.wait();
            Ok(wasm.clone())
        } else {
            Err(format!("unexpected id {id}"))
        }
    };
    let par_ids = vec![
        "github:org/par1:v1:test-plugin.wasm".to_string(),
        "github:org/par2:v1:test-plugin.wasm".to_string(),
    ];
    atomic_router::boot_default_plugins(&par_ids, &par_fetch, &control).await;
    let plugins = db.list_plugins().expect("list plugins");
    assert!(
        plugins
            .iter()
            .any(|plugin| plugin.plugin_key == "github:org/par1:test-plugin.wasm")
    );
    assert!(
        plugins
            .iter()
            .any(|plugin| plugin.plugin_key == "github:org/par2:test-plugin.wasm")
    );
}

// --- p6_retention_prune ----------------------------------------------------------------

#[tokio::test]
async fn p6_retention_prune() {
    let now = now_ms();

    // The prune function: old requests removed, attempts cascade, 0 keeps forever.
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(&dir.path().join("router.sqlite3")).expect("db");
    let old = now - 31 * DAY_MS;
    let recent = now - 29 * DAY_MS;
    db.insert_request(&request_row("old", old), &[attempt_row("old", old)])
        .unwrap();
    db.insert_request(
        &request_row("recent", recent),
        &[attempt_row("recent", recent)],
    )
    .unwrap();
    assert_eq!(
        atomic_router_telemetry::prune::prune_records(&db, 30, now).unwrap(),
        1
    );
    assert!(db.get_record("old").unwrap().is_none());
    assert!(
        db.list_attempts("old").unwrap().is_empty(),
        "attempts cascade"
    );
    assert!(db.get_record("recent").unwrap().is_some());
    assert_eq!(db.list_attempts("recent").unwrap().len(), 1);

    let ancient = 1;
    db.insert_request(
        &request_row("ancient", ancient),
        &[attempt_row("ancient", ancient)],
    )
    .unwrap();
    assert_eq!(
        atomic_router_telemetry::prune::prune_records(&db, 0, now).unwrap(),
        0
    );
    assert!(db.get_record("ancient").unwrap().is_some());
    assert_eq!(db.list_attempts("ancient").unwrap().len(), 1);
    drop(db);

    // Boot prune: an old row seeded into the database before start is removed at boot,
    // attempts cascade, the recent row stays.
    let home = tempfile::tempdir().expect("temp home");
    let managed_dir = home.path().join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let config_path = home.path().join("config.toml");
    let seeded = Db::open(&database_path).expect("seed db");
    seeded
        .insert_request(
            &request_row("boot-old", now - 40 * DAY_MS),
            &[attempt_row("boot-old", now - 40 * DAY_MS)],
        )
        .unwrap();
    seeded
        .insert_request(
            &request_row("boot-recent", now),
            &[attempt_row("boot-recent", now)],
        )
        .unwrap();
    drop(seeded);
    let mut config = harness::base_config(&managed_dir, &database_path);
    config.push_str("\n[telemetry]\nretention_days = 30\n");
    std::fs::write(&config_path, config).expect("write config");
    let h = Harness::spawn_env(home, managed_dir, database_path.clone(), config_path, &[]);
    let db = Db::open(&h.database_path).expect("open boot db");
    assert!(
        db.get_record("boot-old").unwrap().is_none(),
        "old request must be pruned at boot"
    );
    assert!(db.list_attempts("boot-old").unwrap().is_empty());
    assert!(db.get_record("boot-recent").unwrap().is_some());
    assert_eq!(db.list_attempts("boot-recent").unwrap().len(), 1);
}

// --- p6_telemetry_drop -----------------------------------------------------------------

#[tokio::test]
async fn p6_telemetry_drop() {
    let h = Harness::start_with("[limits]\ntelemetry_queue = 1\n");
    let (plugin_id, _) = install_plugin(&h, "drop", "drop1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let client = reqwest::Client::new();
    let body = json!({
        "model": "test-chat",
        "messages": [{"role": "user", "content": "hi"}]
    });
    let needle = "telemetry drop: queue full dropped=1";
    let mut found = h.stderr_lines().iter().any(|line| line.contains(needle));
    for _batch in 0..4 {
        if found {
            break;
        }
        let mut tasks = Vec::new();
        for _ in 0..64 {
            let client = client.clone();
            let url = h.data_url("/v1/chat/completions");
            let body = body.clone();
            tasks.push(tokio::spawn(async move {
                let response = client
                    .post(url)
                    .json(&body)
                    .send()
                    .await
                    .expect("chat request while the telemetry queue is full");
                let status = response.status().as_u16();
                let _ = response.bytes().await;
                status
            }));
        }
        for task in tasks {
            assert_eq!(task.await.expect("task"), 200, "full queue still answers");
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if h.stderr_lines().iter().any(|line| line.contains(needle)) {
                found = true;
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    assert!(
        found,
        "stderr missing `{needle}`; stderr:\n{}",
        h.stderr_lines().join("\n")
    );
}

// --- extra: boot default plugin over the real GitHub fetch path ------------------------

#[tokio::test]
async fn p6_boot_default_plugin_http() {
    install_stub();
    let github_base = support::base_url();
    let h = Harness::start_with_env(
        "[plugins]\ndefault = [\"github:org/repo:v1:test-plugin.wasm\"]\n",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str())],
    );
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["plugin_key"], "github:org/repo:test-plugin.wasm");
    assert_eq!(items[0]["id"], "github:org/repo:v1:test-plugin.wasm");
    assert_eq!(items[0]["status"], "active");
    assert_eq!(items[0]["source"], "github");
    assert_eq!(items[0]["version"], "v1");
    assert!(items[0]["described_at"].as_i64().unwrap() > 0);
}
