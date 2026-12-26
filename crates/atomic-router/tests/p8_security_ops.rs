//! P8: security and self-hosting ops (issues #9, #10, #16; D135, D136) — MCP reveal gate,
//! 0600 state files, MCP Host allowlist, health/ready/metrics, admin token rotation and
//! validation, admin-op audit logs, local install cleanup, alias charset, opt-in data-plane
//! auth/CORS/rate limit.

mod harness;
mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
};
use atomic_router_store::Db;
use atomic_router_store::rows::{AttemptRow, RequestRow};
use harness::{BIN, Harness, base_config, run_config};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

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
    token: Option<&str>,
) -> (u16, HeaderMap, Value) {
    let mut request =
        reqwest::Client::new().request(method, h.admin_url(&format!("/api/v1/admin{path}")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, headers, body)
}

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    let (status, _, body) =
        admin_request(h, reqwest::Method::GET, path, None, Some(&h.admin_token)).await;
    (status, body)
}

async fn admin_post(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    let (status, _, body) = admin_request(
        h,
        reqwest::Method::POST,
        path,
        Some(body),
        Some(&h.admin_token),
    )
    .await;
    (status, body)
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    let (status, _, body) = admin_request(
        h,
        reqwest::Method::PUT,
        path,
        Some(body),
        Some(&h.admin_token),
    )
    .await;
    (status, body)
}

/// Copies the test-plugin wasm to a per-test stem and installs it (`local:<name>`).
async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> String {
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
    body["id"].as_str().unwrap().to_string()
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
        return serde_json::from_str(trimmed).unwrap_or(Value::Null);
    }
    trimmed
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .map(|data| serde_json::from_str(data).unwrap_or(Value::Null))
        .unwrap_or(Value::Null)
}

/// One MCP `tools/call` with optional Host override and bearer token; returns status,
/// headers and the body text.
async fn mcp_call_raw(
    h: &Harness,
    name: &str,
    arguments: Value,
    host: Option<&str>,
    bearer: Option<&str>,
) -> (u16, HeaderMap, String) {
    let params = json!({
        "name": name,
        "arguments": arguments,
        "_meta": mcp_meta(),
    });
    let mut request = reqwest::Client::new()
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
        }));
    if let Some(host) = host {
        request = request.header(reqwest::header::HOST, host);
    }
    if let Some(token) = bearer {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.expect("mcp request");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.expect("mcp body");
    (status, headers, text)
}

/// Calls an MCP admin tool with no Host override and no bearer; returns the typed result
/// JSON (panics on transport/tool errors).
async fn mcp_admin(h: &Harness, name: &str, arguments: Value) -> Value {
    let (status, _, text) = mcp_call_raw(h, name, arguments, None, None).await;
    assert_eq!(status, 200, "{name}: {text}");
    let body = parse_jsonrpc(&text);
    let result = body
        .get("result")
        .unwrap_or_else(|| panic!("{name}: no result: {body}"));
    assert_eq!(result["isError"], json!(false), "{name}: {body}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).expect("tool JSON")
}

fn finding<'a>(items: &'a Value, name: &str) -> &'a Value {
    items["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == name)
        .unwrap_or_else(|| panic!("setting {name} not found in {items}"))
}

// ---------------------------------------------------------------------------------------
// #9 — MCP reveal gate, state file permissions
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p8_mcp_reveal_is_masked_by_default() {
    let h = Harness::start();
    let plugin_id = install_plugin(&h, "reveal1", "reveal1").await;
    set_setting(&h, &plugin_id, "api_key", json!("super-secret-key-123")).await;

    // REST reveal with the admin bearer keeps returning plaintext (unchanged).
    let (status, body) = admin_get(
        &h,
        &format!("/settings?plugin_id={}&reveal=true", pid(&plugin_id)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(finding(&body, "api_key")["value"], "super-secret-key-123");
    let (status, body) = admin_get(&h, &format!("/settings?plugin_id={}", pid(&plugin_id))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(finding(&body, "api_key")["value"], "••••");

    // MCP reveal=true without the admin bearer is masked (same masked shape as
    // reveal=false: value = "••••" for a set secret, null when unset).
    let masked = mcp_admin(
        &h,
        "admin_settings_list",
        json!({ "plugin_id": plugin_id, "reveal": true }),
    )
    .await;
    assert_eq!(finding(&masked, "api_key")["value"], "••••");
    assert_eq!(finding(&masked, "upstream_url")["kind"], "url");
    assert!(
        finding(&masked, "upstream_url")["value"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1")
    );

    // A wrong bearer does not unlock reveal either.
    let (status, _, text) = mcp_call_raw(
        &h,
        "admin_settings_list",
        json!({ "plugin_id": plugin_id, "reveal": true }),
        None,
        Some("wrong-token"),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let wrong = parse_jsonrpc(&text);
    let wrong_json: Value =
        serde_json::from_str(wrong["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(finding(&wrong_json, "api_key")["value"], "••••");

    // The admin bearer on the MCP request authorizes reveal.
    let (status, _, text) = mcp_call_raw(
        &h,
        "admin_settings_list",
        json!({ "plugin_id": plugin_id, "reveal": true }),
        None,
        Some(&h.admin_token),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let authorized = parse_jsonrpc(&text);
    let authorized_json: Value =
        serde_json::from_str(authorized["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        finding(&authorized_json, "api_key")["value"],
        "super-secret-key-123"
    );
}

#[tokio::test]
async fn p8_mcp_reveal_secrets_config_unlocks_reveal() {
    let h = Harness::start_with("[mcp]\nreveal_secrets = true\n");
    let plugin_id = install_plugin(&h, "reveal2", "reveal2").await;
    set_setting(&h, &plugin_id, "api_key", json!("config-unlocked-secret")).await;

    let body = mcp_admin(
        &h,
        "admin_settings_list",
        json!({ "plugin_id": plugin_id, "reveal": true }),
    )
    .await;
    assert_eq!(finding(&body, "api_key")["value"], "config-unlocked-secret");
    let masked = mcp_admin(&h, "admin_settings_list", json!({ "plugin_id": plugin_id })).await;
    assert_eq!(finding(&masked, "api_key")["value"], "••••");
}

#[tokio::test]
async fn p8_state_db_and_sidecars_are_0600() {
    let h = Harness::start();
    for suffix in ["", "-wal", "-shm"] {
        let path = format!("{}{}", h.database_path.display(), suffix);
        let metadata = std::fs::metadata(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mode = metadata.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{path} mode must be 0600, got {mode:o}");
    }
    let token_mode = std::fs::metadata(h.managed_dir.join("admin.token"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(token_mode, 0o600);

    // An existing world-readable database is tightened on open.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("router.sqlite3");
    std::fs::write(&path, b"").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let _db = Db::open(&path).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

// ---------------------------------------------------------------------------------------
// #10 — MCP Host allowlist
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p8_mcp_host_allowlist_default_and_configured() {
    let h = Harness::start();
    let (status, _, text) = mcp_call_raw(
        &h,
        "admin_plugins_list",
        json!({}),
        Some("evil.example"),
        None,
    )
    .await;
    assert_eq!(status, 403, "{text}");
    assert!(text.contains("Host header is not allowed"), "{text}");

    // The loopback Host (reqwest default) still works.
    let (status, _, text) = mcp_call_raw(&h, "admin_plugins_list", json!({}), None, None).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(parse_jsonrpc(&text)["result"]["isError"], json!(false));

    // `[mcp] allowed_hosts` admits configured hostnames only.
    let configured = Harness::start_with("[mcp]\nallowed_hosts = [\"router.lan\"]\n");
    let port = configured.mcp_addr.rsplit(':').next().unwrap();
    let (status, _, text) = mcp_call_raw(
        &configured,
        "admin_plugins_list",
        json!({}),
        Some(&format!("router.lan:{port}")),
        None,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let (status, _, _) = mcp_call_raw(
        &configured,
        "admin_plugins_list",
        json!({}),
        Some(&format!("other.lan:{port}")),
        None,
    )
    .await;
    assert_eq!(status, 403);
    let logs = configured.stderr_lines().join("\n");
    assert!(logs.contains("mcp Host allowlist"), "{logs}");
    assert!(logs.contains("router.lan"), "{logs}");
}

#[tokio::test]
async fn p8_mcp_wildcard_bind_accepts_lan_ip_literals() {
    let h = Harness::start_with_config_text(|managed, database| {
        base_config(managed, database).replace("127.0.0.1:0", "0.0.0.0:0")
    });
    assert!(h.mcp_addr.starts_with("0.0.0.0:"), "{}", h.mcp_addr);
    let port: u16 = h.mcp_addr.rsplit(':').next().unwrap().parse().unwrap();
    let url = format!("http://127.0.0.1:{port}/mcp");

    let call = |host: String| {
        let url = url.clone();
        async move {
            let response = reqwest::Client::new()
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", "tools/call")
                .header("Mcp-Name", "admin_plugins_list")
                .header(reqwest::header::HOST, host)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "admin_plugins_list",
                        "arguments": {},
                        "_meta": mcp_meta(),
                    },
                }))
                .send()
                .await
                .expect("mcp request");
            (response.status().as_u16(), response.text().await.unwrap())
        }
    };

    // LAN IP literal, loopback and localhost are allowed on a wildcard bind.
    for host in [
        format!("192.168.1.53:{port}"),
        format!("10.0.0.7:{port}"),
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
    ] {
        let (status, text) = call(host.clone()).await;
        assert_eq!(status, 200, "Host {host}: {text}");
    }
    // A hostname is not an IP literal: rejected unless configured.
    let (status, text) = call(format!("evil.example:{port}")).await;
    assert_eq!(status, 403, "{text}");
    assert!(text.contains("Host header is not allowed"), "{text}");

    let logs = h.stderr_lines().join("\n");
    assert!(logs.contains("mcp Host allowlist"), "{logs}");
    assert!(logs.contains("<any-ip-literal>"), "{logs}");
}

// ---------------------------------------------------------------------------------------
// #16 — ops hardening
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p8_non_loopback_bind_logs_warn() {
    let h = Harness::start_with_config_text(|managed, database| {
        base_config(managed, database).replace("127.0.0.1:0", "0.0.0.0:0")
    });
    let lines = h.stderr_lines();
    let warn_lines: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("non-loopback"))
        .collect();
    assert_eq!(warn_lines.len(), 3, "stderr:\n{}", lines.join("\n"));
    assert!(warn_lines.iter().any(|line| line.contains("data plane")));
    assert!(warn_lines.iter().any(|line| line.contains("MCP plane")));
    assert!(warn_lines.iter().any(|line| line.contains("admin REST")));

    // The default loopback bind logs no such warning.
    let quiet = Harness::start();
    assert!(
        !quiet
            .stderr_lines()
            .iter()
            .any(|line| line.contains("non-loopback"))
    );
}

async fn get_text(_h: &Harness, url: &str) -> (u16, HeaderMap, String) {
    let response = reqwest::Client::new().get(url).send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.unwrap();
    (status, headers, text)
}

#[tokio::test]
async fn p8_health_ready_and_metrics() {
    let h = Harness::start();

    // /healthz and /readyz: small JSON 200 without auth on all three listeners.
    for url in [
        h.data_url("/healthz"),
        h.admin_url("/healthz"),
        h.mcp_url("/healthz"),
    ] {
        let (status, headers, text) = get_text(&h, &url).await;
        assert_eq!(status, 200, "{url}: {text}");
        assert_eq!(headers["content-type"], "application/json", "{url}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"status": "ok"})
        );
    }
    for url in [
        h.data_url("/readyz"),
        h.admin_url("/readyz"),
        h.mcp_url("/readyz"),
    ] {
        let (status, _, text) = get_text(&h, &url).await;
        assert_eq!(status, 200, "{url}: {text}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"status": "ready"})
        );
    }

    // Seed one record so metrics have something to report.
    let db = harness::open_db(&h);
    let request = RequestRow {
        id: "019a0000-0000-7000-8000-000000000001".to_string(),
        started_at: 1,
        finished_at: 2,
        kind: RequestKind::Chat,
        wire_format: WireFormat::OpenaiChat,
        model: Some("test-chat".to_string()),
        status: RequestStatus::Ok,
        http_status: Some(200),
        latency_ms: 1,
        tokens_in: 1,
        tokens_out: 1,
        cached_tokens_in: 0,
        cost_usd: 0.5,
        error_code: None,
        error_message: None,
        attempts: 1,
        tool_rounds: 0,
        prompt_tokens_router: None,
        prompt_tokens_merged_tools: None,
        prompt_tokens_client: None,
        media_output: None,
    };
    let attempt = AttemptRow {
        id: "019a0000-0000-7000-8000-000000000002".to_string(),
        request_id: request.id.clone(),
        attempt_index: 0,
        kind: AttemptKind::Model,
        plugin_id: Some("local:x".to_string()),
        provider_model: Some("m".to_string()),
        entry: None,
        status: AttemptStatus::Ok,
        http_status: None,
        latency_ms: 1,
        tokens_in: 1,
        tokens_out: 1,
        cached_tokens_in: 0,
        cost_usd: 0.5,
        usage: None,
        error_code: None,
        error_message: None,
        started_at: 1,
    };
    db.insert_request(&request, &[attempt]).unwrap();
    drop(db);

    let (status, headers, text) = get_text(&h, &h.admin_url("/metrics")).await;
    assert_eq!(status, 200, "{text}");
    assert!(
        headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/plain"),
        "{:?}",
        headers["content-type"]
    );
    assert!(text.contains("atomic_router_uptime_seconds"), "{text}");
    assert!(
        text.contains("atomic_router_requests_total{kind=\"chat\"} 1"),
        "{text}"
    );
    assert!(
        text.contains("atomic_router_request_errors_total 0"),
        "{text}"
    );
    assert!(
        text.contains("atomic_router_cost_usd_total 0.500000"),
        "{text}"
    );
    assert!(
        !text.contains(&h.admin_token),
        "metrics must not leak the admin token"
    );

    // The SPA fallback still serves client routes — /healthz and /metrics are not swallowed.
    let (status, headers, text) = get_text(&h, &h.admin_url("/some/client/route")).await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    assert!(text.contains("<div id=\"root\">"));

    // Admin REST still requires the bearer.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/plugins"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn p8_admin_token_rotation_and_min_length() {
    let h = Harness::start();
    let old = h.admin_token.clone();
    let (status, _) = admin_get(&h, "/plugins").await;
    assert_eq!(status, 200);

    let output = std::process::Command::new(BIN)
        .arg("rotate-admin-token")
        .arg("--config")
        .arg(&h.config_path)
        .env("HOME", h.home.path())
        .output()
        .expect("run rotate-admin-token");
    assert!(
        output.status.success(),
        "rotate failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let token_path = h.managed_dir.join("admin.token");
    let new = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_string();
    assert_ne!(new, old, "rotation writes a fresh token");
    assert_eq!(new.len(), 64);
    assert!(new.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // The running router picks up the new token without a restart; the old one is 401.
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 401);
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&new)).await;
    assert_eq!(status, 200);

    // A too-short admin.token fails boot with a clear message.
    let home = tempfile::tempdir().unwrap();
    let managed = home.path().join("managed");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("admin.token"), "short-token\n").unwrap();
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        base_config(&managed, &home.path().join("router.sqlite3")),
    )
    .unwrap();
    let output = run_config(home.path(), &config_path);
    assert!(!output.status.success(), "short admin token must fail boot");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("admin token"), "{stderr}");
    assert!(stderr.contains("at least 32"), "{stderr}");
}

async fn wait_for_stderr(h: &Harness, needle: &str) -> String {
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let lines = h.stderr_lines();
        if let Some(line) = lines.iter().find(|line| line.contains(needle)) {
            return line.clone();
        }
        if Instant::now() >= deadline {
            panic!("stderr never contained {needle:?}:\n{}", lines.join("\n"));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn p8_admin_ops_are_audit_logged() {
    let h = Harness::start();
    let (status, _) = admin_get(&h, "/plugins").await;
    assert_eq!(status, 200);
    let rest_line = wait_for_stderr(&h, "admin_plugins_list").await;
    assert!(rest_line.contains("admin op"), "{rest_line}");
    assert!(rest_line.contains("surface=\"rest\""), "{rest_line}");
    assert!(rest_line.contains("ok=true"), "{rest_line}");

    let _ = mcp_admin(&h, "admin_plugins_list", json!({})).await;
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let lines = h.stderr_lines();
        if let Some(line) = lines
            .iter()
            .find(|line| line.contains("admin_plugins_list") && line.contains("surface=\"mcp\""))
        {
            assert!(line.contains("admin op"), "{line}");
            assert!(line.contains("ok=true"), "{line}");
            break;
        }
        assert!(Instant::now() < deadline, "no MCP audit line: {lines:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // A failing admin op logs ok=false with the error code.
    let (status, _) = admin_get(&h, "/plugins/nope").await;
    assert_eq!(status, 404);
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let lines = h.stderr_lines();
        if let Some(line) = lines.iter().find(|line| {
            line.contains("admin_plugins_get")
                && line.contains("surface=\"rest\"")
                && line.contains("ok=false")
        }) {
            assert!(line.contains("not_found"), "{line}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no failure audit line: {lines:#?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn p8_local_plugin_install_failures_are_400_and_clean_up() {
    let h = Harness::start();

    let missing = h.home.path().join("missing.wasm");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": missing.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");

    let garbage = h.home.path().join("p8garbage.wasm");
    std::fs::write(&garbage, b"definitely not wasm").unwrap();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": garbage.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");
    assert!(
        !h.managed_dir.join("plugins/local_p8garbage").exists(),
        "failed local install leaves no plugins/<slug> dir"
    );
    let (_, list) = admin_get(&h, "/plugins").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    let db = harness::open_db(&h);
    assert!(db.list_models().unwrap().is_empty());
    assert!(db.list_entries().unwrap().is_empty());
    drop(db);

    // A failing install hook on a fresh local install also removes the plugin directory.
    let upstream_id = "p8hook";
    support::set_install_status(upstream_id, 500);
    let wasm = support::test_plugin_wasm_bytes();
    let hook_wasm = h.home.path().join("p8hook.wasm");
    std::fs::write(&hook_wasm, wasm).unwrap();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({
            "source": hook_wasm.to_string_lossy(),
            "settings": { "upstream_url": support::base(upstream_id) },
        }),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "install");
    assert!(
        !h.managed_dir.join("plugins/local_p8hook").exists(),
        "failed fresh install must not leave plugins/local_p8hook"
    );
    let db = harness::open_db(&h);
    assert!(db.list_plugins().unwrap().is_empty());
    assert!(db.list_models().unwrap().is_empty());
}

#[tokio::test]
async fn p8_alias_charset_validation() {
    let h = Harness::start();
    let plugin_id = install_plugin(&h, "alias1", "alias1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;

    for bad in ["a%20b", "a%25b", "%20"] {
        let (status, body) = admin_put(
            &h,
            &format!("/aliases/{bad}"),
            json!({ "target": "test-chat" }),
        )
        .await;
        assert_eq!(status, 400, "alias {bad}: {body}");
        assert_eq!(body["error"]["code"], "invalid_request");
        assert_eq!(body["error"]["details"]["field"], "alias");
    }

    // The accepted charset round-trips through the REST path and routes as a model name.
    let (status, body) =
        admin_put(&h, "/aliases/fast-chat", json!({ "target": "test-chat" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["alias"], "fast-chat");
    let (_, aliases) = admin_get(&h, "/aliases").await;
    assert_eq!(aliases["items"][0]["alias"], "fast-chat");
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "fast-chat",
            "messages": [{"role": "user", "content": "hi"}],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn p8_data_plane_tokens_and_cors() {
    let h = Harness::start_with(
        "[auth]\ndata_tokens = [\"secret-token-1\"]\n\n[cors]\nallowed_origins = [\"https://app.example\"]\n",
    );
    let client = reqwest::Client::new();

    // No token / wrong token → 401 unauthorized in the OpenAI envelope with X-Request-Id.
    for request in [
        client.get(h.data_url("/v1/models")),
        client
            .get(h.data_url("/v1/models"))
            .bearer_auth("wrong-token"),
    ] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 401);
        assert!(response.headers().contains_key("x-request-id"));
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], "unauthorized");
    }

    // Authorization: Bearer and x-api-key both authenticate.
    let response = client
        .get(h.data_url("/v1/models"))
        .bearer_auth("secret-token-1")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let response = client
        .get(h.data_url("/v1/models"))
        .header("x-api-key", "secret-token-1")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert!(
        body.get("has_more").is_some(),
        "x-api-key yields the Anthropic shape"
    );

    // /healthz stays unauthenticated.
    let (status, _, _) = get_text(&h, &h.data_url("/healthz")).await;
    assert_eq!(status, 200);

    // CORS preflight for an allowed origin.
    let response = client
        .request(reqwest::Method::OPTIONS, h.data_url("/v1/chat/completions"))
        .header("Origin", "https://app.example")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "https://app.example"
    );
    assert!(
        response.headers()["access-control-allow-methods"]
            .to_str()
            .unwrap()
            .contains("POST")
    );

    // An allowed Origin on an actual request gets ACAO; a foreign origin gets none.
    let response = client
        .get(h.data_url("/v1/models"))
        .bearer_auth("secret-token-1")
        .header("Origin", "https://app.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "https://app.example"
    );
    let response = client
        .get(h.data_url("/v1/models"))
        .bearer_auth("secret-token-1")
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    // Default config (no [cors]): OPTIONS stays 405 and no CORS headers appear.
    let plain = Harness::start();
    let response = client
        .request(reqwest::Method::OPTIONS, plain.data_url("/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let response = client
        .get(plain.data_url("/v1/models"))
        .header("Origin", "https://app.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
}

#[tokio::test]
async fn p8_mcp_require_token() {
    let h = Harness::start_with(
        "[mcp]\nrequire_token = true\n\n[auth]\ndata_tokens = [\"secret-token-1\", \"secret-token-2\"]\n",
    );
    let client = reqwest::Client::new();
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1.0"},
        },
    });

    // initialize and tools/call without a token (or with a wrong one) → 401 unauthorized
    // in the data-plane envelope; `initialize` is included (D211).
    for token in [None, Some("wrong-token")] {
        let mut request = client
            .post(h.mcp_url("/mcp"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .json(&initialize);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 401);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], "unauthorized");
        assert_eq!(body["error"]["type"], "unauthorized");
    }
    let (status, _, text) = mcp_call_raw(&h, "admin_plugins_list", json!({}), None, None).await;
    assert_eq!(status, 401, "{text}");
    assert_eq!(parse_jsonrpc(&text)["error"]["code"], "unauthorized");

    // Either configured token authenticates via Authorization: Bearer or x-api-key.
    let response = client
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .bearer_auth("secret-token-1")
        .json(&initialize)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let init = parse_jsonrpc(&response.text().await.unwrap());
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");

    let (status, _, text) = mcp_call_raw(
        &h,
        "admin_plugins_list",
        json!({}),
        None,
        Some("secret-token-2"),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(parse_jsonrpc(&text)["result"]["isError"], json!(false));

    let response = client
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "admin_plugins_list")
        .header("x-api-key", "secret-token-1")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "admin_plugins_list", "arguments": {}, "_meta": mcp_meta()},
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = parse_jsonrpc(&response.text().await.unwrap());
    assert_eq!(body["result"]["isError"], json!(false), "{body}");

    // GET /mcp is authenticated first: no token → 401, with a token → 405 Allow: POST.
    let response = client.get(h.mcp_url("/mcp")).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .get(h.mcp_url("/mcp"))
        .bearer_auth("secret-token-1")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    assert_eq!(response.headers()["allow"], "POST");

    // /healthz on the MCP listener stays unauthenticated.
    let (status, _, _) = get_text(&h, &h.mcp_url("/healthz")).await;
    assert_eq!(status, 200);

    // `require_token = true` with empty `[auth] data_tokens` is a config error at boot.
    let home = tempfile::tempdir().unwrap();
    let managed = home.path().join("managed");
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}/router.sqlite3\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n\n[mcp]\nrequire_token = true\n",
            managed.display(),
            managed.display(),
        ),
    )
    .unwrap();
    let output = Command::new(BIN)
        .arg("--config")
        .arg(&config_path)
        .env("HOME", home.path())
        .output()
        .expect("run binary");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("mcp.require_token"), "{stderr}");
}

#[tokio::test]
async fn p8_data_plane_rate_limit() {
    let h = Harness::start_with("[limits]\nrate_limit_rpm = 2\n");
    let client = reqwest::Client::new();
    // The fixed window resets at the minute boundary (`now_ms / 60_000`); wait for a
    // fresh window so the three requests below never straddle a rollover (F10).
    harness::wait_for_fresh_rate_window().await;
    // With auth off the bucket is keyed `"anonymous"`: arbitrary client-supplied keys
    // cannot mint fresh buckets.
    for token in ["random-1", "random-2"] {
        let response = client
            .get(h.data_url("/v1/models"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
    let response = client
        .get(h.data_url("/v1/models"))
        .bearer_auth("random-3")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 429);
    assert!(response.headers().contains_key("x-request-id"));
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .expect("Retry-After header on rate-limit 429");
    let retry_after: u64 = retry_after.parse().expect("Retry-After is integer seconds");
    assert!((1..=60).contains(&retry_after), "{retry_after}");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "rate_limited");
    assert_eq!(body["error"]["type"], "rate_limited");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("rate limit"),
        "{body}"
    );
    // /healthz is never rate limited.
    let (status, _, _) = get_text(&h, &h.data_url("/healthz")).await;
    assert_eq!(status, 200);
}

#[allow(dead_code)]
fn _unused(_: &Path) {}

#[tokio::test]
async fn p8_incompatible_update_keeps_existing_data_dir() {
    let h = Harness::start();
    let upstream_id = "p8incompat";
    let plugin_id = install_plugin(&h, "p8incompat", upstream_id).await;
    assert_eq!(plugin_id, "local:p8incompat");
    let data_dir = h.managed_dir.join("plugins/local_p8incompat/data");
    std::fs::write(data_dir.join("state.txt"), "keep").unwrap();

    // Reinstall the same local key with the incompatible fixture wasm.
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../conformance/fixtures/wasm/incompatible.wasm");
    let wasm = std::fs::read(&fixture).expect("incompatible fixture");
    let path = h.home.path().join("p8incompat.wasm");
    std::fs::write(&path, wasm).unwrap();
    let (status, body) =
        admin_post(&h, "/plugins", json!({ "source": path.to_string_lossy() })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "incompatible", "{body}");
    assert_eq!(
        std::fs::read_to_string(data_dir.join("state.txt")).unwrap(),
        "keep",
        "an update to an incompatible module keeps the plugin's data dir"
    );
}

#[tokio::test]
async fn p8_admin_token_file_fails_closed() {
    let h = Harness::start();
    let old = h.admin_token.clone();
    let token_path = h.managed_dir.join("admin.token");
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 200);

    // S-03: deleting, truncating or corrupting the token file revokes the boot token.
    std::fs::remove_file(&token_path).unwrap();
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 401, "missing admin.token must fail closed");
    std::fs::write(&token_path, "").unwrap();
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 401, "empty admin.token must fail closed");
    std::fs::write(&token_path, "short-token\n").unwrap();
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 401, "malformed admin.token must fail closed");

    // A valid rotated token file authenticates again.
    let new_token = "b".repeat(64);
    std::fs::write(&token_path, format!("{new_token}\n")).unwrap();
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&old)).await;
    assert_eq!(status, 401);
    let (status, _, _) =
        admin_request(&h, reqwest::Method::GET, "/plugins", None, Some(&new_token)).await;
    assert_eq!(status, 200);

    // The WARN names the file and the rotate command.
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let lines = h.stderr_lines().join("\n");
        if lines.contains("admin token file is invalid")
            && lines.contains("rotate-admin-token")
            && lines.contains("admin.token")
        {
            break;
        }
        assert!(Instant::now() < deadline, "missing warning: {lines}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn p8_mcp_rate_limit_and_cors() {
    let h = Harness::start_with(
        "[limits]\nrate_limit_rpm = 2\n\n[cors]\nallowed_origins = [\"https://app.example\"]\n",
    );
    let client = reqwest::Client::new();
    // Fresh fixed rate-limit window so the three requests never straddle a rollover.
    harness::wait_for_fresh_rate_window().await;
    // S-06: preflight OPTIONS is answered before auth/token checks with CORS headers.
    let preflight = client
        .request(reqwest::Method::OPTIONS, h.mcp_url("/mcp"))
        .header("Origin", "https://app.example")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert_eq!(
        preflight
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("https://app.example")
    );

    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1.0"},
        },
    });
    for attempt in 0..2 {
        let response = client
            .post(h.mcp_url("/mcp"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("Origin", "https://app.example")
            .json(&initialize)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "attempt {attempt}");
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("https://app.example")
        );
    }
    let limited = client
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Origin", "https://app.example")
        .json(&initialize)
        .send()
        .await
        .unwrap();
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().contains_key("retry-after"));
    assert_eq!(
        limited
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("https://app.example")
    );
    let body: Value = limited.json().await.unwrap();
    assert_eq!(body["error"]["code"], "rate_limited");
}

#[tokio::test]
async fn p8_mcp_tools_call_enforces_spend_budget() {
    let h = Harness::start_with("[limits]\nbudget_usd = 0.005\nbudget_period = \"total\"\n");
    let plugin_id = install_plugin(&h, "mcpprice", "price1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let opaque = json!({
        "schema": "atomic-router.opaque.response/v1",
        "content": [{"type": "text", "text": "ok"}],
        "is_error": false,
        "usage": {"measures": {"calls": 1}},
    })
    .to_string();
    support::script_surface("price1", "tool", opaque.clone());
    support::script_surface("price1", "tool", opaque.clone());
    let name = atomic_router_shared::naming::mcp_name("local:mcpprice", "echo");
    let (status, _, text) = mcp_call_raw(&h, &name, json!({}), None, None).await;
    assert_eq!(status, 200, "{text}");
    let first = parse_jsonrpc(&text);
    assert_eq!(first["result"]["isError"], json!(false), "{first}");
    assert_eq!(support::recorded_payloads("price1", "tool").len(), 1);

    // S-01: the priced echo cost 0.01 >= budget 0.005, so the next catalog tool call is
    // rejected before the plugin/upstream is invoked.
    let (status, _, text) = mcp_call_raw(&h, &name, json!({}), None, None).await;
    assert_eq!(status, 200, "{text}");
    let second = parse_jsonrpc(&text);
    assert_eq!(second["result"]["isError"], json!(true), "{second}");
    let message = second["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("budget_exceeded"), "{message}");
    assert!(message.contains("budget_usd"), "{message}");
    assert_eq!(
        support::recorded_payloads("price1", "tool").len(),
        1,
        "second call must not reach the plugin"
    );

    // D245: zero-price entries bypass the spend budget (a zero-rate rule or no rule); a
    // priced entry still gets the gate.
    let tool_price_path = format!("/tools/{}/tool/echo/price", pid(&plugin_id));
    let (status, body) = admin_put(
        &h,
        &tool_price_path,
        json!({"price": {
            "currency": "USD",
            "rules": [{"measure": "calls", "rate": 0.0, "per": 1.0}],
        }}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["price_source"], "operator", "{body}");
    assert_eq!(body["sort_price"], 0.0, "{body}");
    support::script_surface("price1", "tool", opaque.clone());
    let (status, _, text) = mcp_call_raw(&h, &name, json!({}), None, None).await;
    assert_eq!(status, 200, "{text}");
    let third = parse_jsonrpc(&text);
    assert_eq!(third["result"]["isError"], json!(false), "{third}");
    assert_eq!(support::recorded_payloads("price1", "tool").len(), 2);

    let (status, body) = admin_put(
        &h,
        &tool_price_path,
        json!({"price": {"currency": "USD", "rules": []}}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    support::script_surface("price1", "tool", opaque);
    let (status, _, text) = mcp_call_raw(&h, &name, json!({}), None, None).await;
    assert_eq!(status, 200, "{text}");
    let fourth = parse_jsonrpc(&text);
    assert_eq!(fourth["result"]["isError"], json!(false), "{fourth}");
    assert_eq!(support::recorded_payloads("price1", "tool").len(), 3);
}
