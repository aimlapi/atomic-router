//! P4 named tests (spec/implementation-plan.md "Test plan — named cases") plus coverage
//! extras for the MCP plane: Streamable HTTP tools, `search_tool`, admin parity, skill
//! resources and lazy refresh.

mod harness;
mod support;

use std::time::{Duration, Instant};

use atomic_router_shared::naming;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
};
use atomic_router_store::rows::{AttemptRow, RequestRow};
use harness::Harness;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

const ADMIN_TOOLS: [&str; 40] = [
    "admin_plugins_list",
    "admin_plugins_get",
    "admin_plugins_install",
    "admin_plugins_remove",
    "admin_plugins_refresh",
    "admin_plugins_updates",
    "admin_plugins_updates_check",
    "admin_plugins_update",
    "admin_plugins_update_all",
    "admin_settings_list",
    "admin_settings_set",
    "admin_aliases_list",
    "admin_aliases_set",
    "admin_aliases_remove",
    "admin_models_list",
    "admin_models_set_price",
    "admin_models_reset_price",
    "admin_tools_list",
    "admin_tools_search",
    "admin_tools_set_price",
    "admin_tools_reset_price",
    "admin_records_list",
    "admin_records_get",
    "admin_connect_info",
    "admin_update_info",
    "admin_update_check",
    "admin_update_apply",
    "admin_update_ignore",
    "admin_analytics_query",
    "admin_registries_list",
    "admin_registries_get",
    "admin_registries_add",
    "admin_registries_remove",
    "admin_registries_sync",
    "admin_registries_plugins",
    "admin_plugin_oauth_start",
    "admin_plugin_oauth_status",
    "admin_plugin_oauth_complete",
    "admin_plugin_oauth_disconnect",
    "admin_plugin_oauth_cancel",
];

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

async fn admin_delete(h: &Harness, path: &str) -> (u16, Value) {
    let (status, _, body) =
        admin_request(h, reqwest::Method::DELETE, path, None, Some(&h.admin_token)).await;
    (status, body)
}

/// Copies the test-plugin wasm to a per-test stem and installs it (`local:<name>`).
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

async fn mcp_tools_call(h: &Harness, name: &str, arguments: Value) -> (u16, HeaderMap, Value) {
    mcp_rpc(
        h,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

/// Parses a successful `CallToolResult`'s text JSON and asserts `isError == false`.
fn mcp_result_json(response: &Value, label: &str) -> Value {
    let result = response
        .get("result")
        .unwrap_or_else(|| panic!("{label}: no MCP result: {response}"));
    assert_eq!(
        result["isError"],
        json!(false),
        "{label}: MCP error: {response}"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{label}: no text content: {response}"));
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("{label}: MCP text content is not JSON ({error}): {text}"))
}

async fn wait_for_record(h: &Harness, id: &str) -> (Value, Vec<Value>) {
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let db = harness::open_db(h);
        if let Some(request) = db.get_record(id).expect("get record") {
            let attempts = db.list_attempts(id).expect("list attempts");
            let request_value = serde_json::to_value(record_json(&request)).unwrap();
            let attempt_values = attempts
                .iter()
                .map(|attempt| serde_json::to_value(attempt_json(attempt)).unwrap())
                .collect();
            return (request_value, attempt_values);
        }
        if Instant::now() >= deadline {
            panic!("request record {id} was not written in time");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn record_json(row: &RequestRow) -> Value {
    json!({
        "id": row.id, "started_at": row.started_at, "finished_at": row.finished_at,
        "kind": row.kind.as_str(), "wire_format": row.wire_format.as_str(), "model": row.model,
        "status": row.status.as_str(), "http_status": row.http_status, "latency_ms": row.latency_ms,
        "tokens_in": row.tokens_in, "tokens_out": row.tokens_out,
        "cached_tokens_in": row.cached_tokens_in, "cost_usd": row.cost_usd,
        "error_code": row.error_code, "error_message": row.error_message,
        "attempts": row.attempts, "tool_rounds": row.tool_rounds,
        "media_output": row.media_output,
    })
}

fn attempt_json(row: &AttemptRow) -> Value {
    json!({
        "id": row.id, "request_id": row.request_id, "attempt_index": row.attempt_index,
        "kind": row.kind.as_str(), "plugin_id": row.plugin_id, "provider_model": row.provider_model,
        "entry": row.entry, "status": row.status.as_str(), "http_status": row.http_status,
        "latency_ms": row.latency_ms, "tokens_in": row.tokens_in, "tokens_out": row.tokens_out,
        "cached_tokens_in": row.cached_tokens_in, "cost_usd": row.cost_usd, "usage": row.usage,
        "error_code": row.error_code, "error_message": row.error_message,
        "started_at": row.started_at,
    })
}

fn strip_volatile(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in ["installed_at", "updated_at", "described_at", "refreshed_at"] {
                map.remove(key);
            }
            for item in map.values_mut() {
                strip_volatile(item);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_volatile(item);
            }
        }
        _ => {}
    }
}

fn price(rules: &[(&str, f64, f64)]) -> Value {
    json!({
        "currency": "USD",
        "rules": rules.iter().map(|(measure, rate, per)| json!({
            "measure": measure, "rate": rate, "per": per
        })).collect::<Vec<_>>(),
    })
}

fn sample_request(
    id: &str,
    started_at: i64,
    kind: RequestKind,
    wire_format: WireFormat,
    model: Option<&str>,
    status: RequestStatus,
    http_status: Option<i64>,
) -> RequestRow {
    RequestRow {
        id: id.to_string(),
        started_at,
        finished_at: started_at + 25,
        kind,
        wire_format,
        model: model.map(str::to_string),
        status,
        http_status,
        latency_ms: 25,
        tokens_in: 7,
        tokens_out: 3,
        cached_tokens_in: 1,
        cost_usd: 0.125,
        error_code: if status == RequestStatus::Ok {
            None
        } else {
            Some("boom".to_string())
        },
        error_message: if status == RequestStatus::Ok {
            None
        } else {
            Some("failed".to_string())
        },
        attempts: 1,
        tool_rounds: 0,
        prompt_tokens_router: None,
        prompt_tokens_merged_tools: None,
        prompt_tokens_client: None,
        media_output: None,
    }
}

fn sample_attempt(request_id: &str, index: i64, kind: AttemptKind) -> AttemptRow {
    AttemptRow {
        id: format!("{request_id}-attempt-{index}"),
        request_id: request_id.to_string(),
        attempt_index: index,
        kind,
        plugin_id: Some("local:x".to_string()),
        provider_model: if kind == AttemptKind::Model {
            Some("m".to_string())
        } else {
            None
        },
        entry: if kind == AttemptKind::Model {
            None
        } else {
            Some("echo".to_string())
        },
        status: AttemptStatus::Ok,
        http_status: None,
        latency_ms: 12,
        tokens_in: 4,
        tokens_out: 2,
        cached_tokens_in: 1,
        cost_usd: 0.125,
        usage: Some(json!({"measures": {"calls": 1}})),
        error_code: None,
        error_message: None,
        started_at: 1000,
    }
}

// ---------------------------------------------------------------------------------------
// Named P4 tests
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p4_admin_rest_auth() {
    let h = Harness::start();
    let client = reqwest::Client::new();

    let response = client
        .get(h.admin_url("/api/v1/admin/plugins"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");
    assert!(body["error"]["message"].is_string());
    assert!(body["error"].get("details").is_none());

    let response = client
        .get(h.admin_url("/api/v1/admin/models"))
        .bearer_auth("wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    let response = client
        .get(h.admin_url("/api/v1/admin/tools"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    let (status, body) = admin_get(&h, "/plugins").await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"items": []}));
}

async fn assert_parity(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
    mcp: &str,
    args: Value,
) -> Value {
    let (status, _, rest) = admin_request(h, method, path, body, Some(&h.admin_token)).await;
    assert_eq!(status, 200, "{mcp} REST failed: {rest}");
    let (status, _, mcp_response) = mcp_tools_call(h, mcp, args).await;
    assert_eq!(status, 200, "{mcp} MCP HTTP failed: {mcp_response}");
    let mcp_body = mcp_result_json(&mcp_response, mcp);
    let mut a = rest.clone();
    let mut b = mcp_body.clone();
    strip_volatile(&mut a);
    strip_volatile(&mut b);
    assert_eq!(a, b, "{mcp} REST/MCP parity mismatch");
    rest
}

#[tokio::test]
async fn p4_admin_all_ops_parity() {
    let h = Harness::start();
    let wasm = support::test_plugin_wasm_bytes();
    let source_path = h.home.path().join("parity.wasm");
    std::fs::write(&source_path, &wasm).unwrap();
    let base = support::base("parity");
    let install_args = json!({
        "source": source_path.to_string_lossy(),
        "settings": { "upstream_url": base },
    });

    // 3 — admin_plugins_install (REST then MCP on the same source).
    let (status, _, rest_install) = admin_request(
        &h,
        reqwest::Method::POST,
        "/plugins",
        Some(install_args.clone()),
        Some(&h.admin_token),
    )
    .await;
    assert_eq!(status, 200, "{rest_install}");
    assert_eq!(rest_install["status"], "active");
    let plugin_id = rest_install["id"].as_str().unwrap().to_string();
    let (status, _, mcp_install) = mcp_tools_call(&h, "admin_plugins_install", install_args).await;
    assert_eq!(status, 200);
    let mut a = rest_install.clone();
    let mut b = mcp_result_json(&mcp_install, "admin_plugins_install");
    strip_volatile(&mut a);
    strip_volatile(&mut b);
    assert_eq!(a, b, "admin_plugins_install parity");

    // tools/list contains every admin tool, search_tool and the catalog entries sorted.
    let (status, list_headers, list) = mcp_rpc(&h, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    assert!(
        !list_headers.contains_key("x-request-id"),
        "only tools/call carries X-Request-Id"
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for admin in ADMIN_TOOLS {
        assert!(names.contains(&admin), "missing admin tool {admin}");
    }
    assert!(names.contains(&"search_tool"));
    assert!(names.contains(&naming::mcp_name("local:parity", "echo").as_str()));
    assert!(names.contains(&naming::mcp_name("local:parity", "image").as_str()));
    assert_eq!(names.len(), 43);
    // tools/list order (D204): search_tool first, then admin tools sorted, then catalog.
    assert_eq!(names[0], "search_tool");
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("admin_"))
            .count(),
        40
    );
    let rest = &names[1..];
    let mut sorted = rest.to_vec();
    sorted.sort();
    assert_eq!(rest, sorted, "admin then catalog tools sorted by name");

    // 1 — admin_plugins_list
    assert_parity(
        &h,
        reqwest::Method::GET,
        "/plugins",
        None,
        "admin_plugins_list",
        json!({}),
    )
    .await;
    // 2 — admin_plugins_get
    assert_parity(
        &h,
        reqwest::Method::GET,
        &format!("/plugins/{}", pid(&plugin_id)),
        None,
        "admin_plugins_get",
        json!({"plugin_id": plugin_id}),
    )
    .await;
    // 5 — admin_plugins_refresh
    assert_parity(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        Some(json!({})),
        "admin_plugins_refresh",
        json!({"plugin_id": plugin_id}),
    )
    .await;
    // 6 — admin_settings_list
    let settings = assert_parity(
        &h,
        reqwest::Method::GET,
        &format!("/settings?plugin_id={}", pid(&plugin_id)),
        None,
        "admin_settings_list",
        json!({"plugin_id": plugin_id}),
    )
    .await;
    assert_eq!(settings["items"].as_array().unwrap().len(), 4);
    assert_parity(
        &h,
        reqwest::Method::GET,
        "/settings?reveal=true",
        None,
        "admin_settings_list",
        json!({"reveal": true}),
    )
    .await;
    // 7 — admin_settings_set
    let setting = assert_parity(
        &h,
        reqwest::Method::PUT,
        &format!("/settings/{}/behavior", pid(&plugin_id)),
        Some(json!({"value": "ok"})),
        "admin_settings_set",
        json!({"plugin_id": plugin_id, "name": "behavior", "value": "ok"}),
    )
    .await;
    assert_eq!(setting["name"], "behavior");
    // 8 — admin_aliases_list
    assert_parity(
        &h,
        reqwest::Method::GET,
        "/aliases",
        None,
        "admin_aliases_list",
        json!({}),
    )
    .await;
    // 9 — admin_aliases_set
    assert_parity(
        &h,
        reqwest::Method::PUT,
        "/aliases/parity",
        Some(json!({"target": "test-chat"})),
        "admin_aliases_set",
        json!({"alias": "parity", "target": "test-chat"}),
    )
    .await;
    // 10 — admin_aliases_remove
    let (status, rest_removed) = admin_delete(&h, "/aliases/parity").await;
    assert_eq!(status, 200);
    assert_eq!(rest_removed, json!({"removed": true}));
    let (status, _, mcp_set) = mcp_tools_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "parity", "target": "test-chat"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        mcp_result_json(&mcp_set, "admin_aliases_set")["alias"],
        "parity"
    );
    let (status, _, mcp_removed) =
        mcp_tools_call(&h, "admin_aliases_remove", json!({"alias": "parity"})).await;
    assert_eq!(status, 200);
    assert_eq!(
        mcp_result_json(&mcp_removed, "admin_aliases_remove"),
        rest_removed
    );
    // 11 — admin_models_list
    let models = assert_parity(
        &h,
        reqwest::Method::GET,
        "/models",
        None,
        "admin_models_list",
        json!({}),
    )
    .await;
    assert!(models["items"].as_array().unwrap().len() >= 6);
    // 12 — admin_models_set_price
    let paid = price(&[("input_tokens", 9.0, 1000.0)]);
    assert_parity(
        &h,
        reqwest::Method::PUT,
        &format!("/models/{}/chat/test-chat/price", pid(&plugin_id)),
        Some(json!({"price": paid})),
        "admin_models_set_price",
        json!({
            "plugin_id": plugin_id, "surface": "chat",
            "declared_name": "test-chat", "price": paid,
        }),
    )
    .await;
    // 13 — admin_models_reset_price
    assert_parity(
        &h,
        reqwest::Method::DELETE,
        &format!("/models/{}/chat/test-chat/price", pid(&plugin_id)),
        None,
        "admin_models_reset_price",
        json!({"plugin_id": plugin_id, "surface": "chat", "declared_name": "test-chat"}),
    )
    .await;
    // 14 — admin_tools_list
    let tools = assert_parity(
        &h,
        reqwest::Method::GET,
        "/tools",
        None,
        "admin_tools_list",
        json!({}),
    )
    .await;
    assert_eq!(tools["items"].as_array().unwrap().len(), 2);
    // 15 — admin_tools_search
    let search = assert_parity(
        &h,
        reqwest::Method::GET,
        "/tools/search?q=echo&limit=5",
        None,
        "admin_tools_search",
        json!({"q": "echo", "limit": 5}),
    )
    .await;
    assert_eq!(search["items"].as_array().unwrap().len(), 1);
    // 16 — admin_tools_set_price
    let calls = price(&[("calls", 0.5, 1.0)]);
    assert_parity(
        &h,
        reqwest::Method::PUT,
        &format!("/tools/{}/tool/echo/price", pid(&plugin_id)),
        Some(json!({"price": calls})),
        "admin_tools_set_price",
        json!({
            "plugin_id": plugin_id, "kind": "tool",
            "local_name": "echo", "price": calls,
        }),
    )
    .await;
    // 17 — admin_tools_reset_price
    assert_parity(
        &h,
        reqwest::Method::DELETE,
        &format!("/tools/{}/tool/echo/price", pid(&plugin_id)),
        None,
        "admin_tools_reset_price",
        json!({"plugin_id": plugin_id, "kind": "tool", "local_name": "echo"}),
    )
    .await;

    // 20 — admin_connect_info (REST + MCP return the same URL/key/snippet JSON).
    let connect = assert_parity(
        &h,
        reqwest::Method::GET,
        "/connect",
        None,
        "admin_connect_info",
        json!({}),
    )
    .await;
    assert_eq!(connect["client_key"]["mode"], "any");
    assert_eq!(connect["client_key"]["sample"], "atomic-router-local");

    // 18 + 19 — records list/get (one inserted record with an attempt).
    let db = harness::open_db(&h);
    let request = sample_request(
        "parity-record",
        1234,
        RequestKind::Chat,
        WireFormat::OpenaiChat,
        Some("test-chat"),
        RequestStatus::Ok,
        Some(200),
    );
    let attempt = sample_attempt("parity-record", 0, AttemptKind::Model);
    db.insert_request(&request, &[attempt]).unwrap();
    let list = assert_parity(
        &h,
        reqwest::Method::GET,
        "/records?limit=10",
        None,
        "admin_records_list",
        json!({"limit": 10}),
    )
    .await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let record = assert_parity(
        &h,
        reqwest::Method::GET,
        "/records/parity-record",
        None,
        "admin_records_get",
        json!({"id": "parity-record"}),
    )
    .await;
    assert_eq!(record["attempts"].as_array().unwrap().len(), 1);

    // 4 — admin_plugins_remove on two installed copies (REST removes one, MCP the other).
    let (other_id, _) = install_plugin(&h, "parity_rm", "parity_rm").await;
    let (status, rest_removed) = admin_delete(&h, &format!("/plugins/{}", pid(&other_id))).await;
    assert_eq!(status, 200);
    assert_eq!(rest_removed, json!({"removed": true}));
    let (status, _, mcp_removed) =
        mcp_tools_call(&h, "admin_plugins_remove", json!({"plugin_id": plugin_id})).await;
    assert_eq!(status, 200);
    assert_eq!(
        mcp_result_json(&mcp_removed, "admin_plugins_remove"),
        rest_removed
    );
}

#[tokio::test]
async fn p4_price_edit() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "price", "price1").await;
    let plugin_path = format!("/plugins/{}", pid(&plugin_id));
    let (_, plugin) = admin_get(&h, &plugin_path).await;
    let refreshed_at = plugin["plugin"]["described_at"].clone();

    // Plugin default: test-chat input 1/1000 + output 2/1000 = 3.0 USD per canonical call.
    let (status, models) = admin_get(&h, "/models").await;
    assert_eq!(status, 200);
    let chat = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["declared_name"] == "test-chat")
        .unwrap()
        .clone();
    assert_eq!(chat["price_source"], "plugin");
    assert_eq!(chat["plugin_price"], chat["price"]);
    assert_eq!(chat["sort_price"], 3.0);
    assert_eq!(chat["refreshed_at"], refreshed_at);
    let original_price = chat["price"].clone();

    // Set an operator price: sort_price is recomputed and refreshed_at is untouched.
    let operator_price = price(&[("input_tokens", 10.0, 1000.0)]);
    let model_path = format!("/models/{}/chat/test-chat/price", pid(&plugin_id));
    let (status, model) = admin_put(&h, &model_path, json!({"price": operator_price})).await;
    assert_eq!(status, 200, "{model}");
    assert_eq!(model["price_source"], "operator");
    assert_eq!(model["price"], operator_price);
    assert_eq!(model["plugin_price"], original_price);
    assert_eq!(model["sort_price"], 10.0);
    assert_eq!(model["refreshed_at"], refreshed_at);

    // Refresh keeps the operator price (plugin_price is refreshed, price is not).
    let (status, refreshed) = admin_post(&h, &format!("{plugin_path}/refresh"), json!({})).await;
    assert_eq!(status, 200, "{refreshed}");
    let (_, models) = admin_get(&h, "/models").await;
    let chat = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["declared_name"] == "test-chat")
        .unwrap();
    assert_eq!(chat["price_source"], "operator");
    assert_eq!(chat["price"], operator_price);
    assert_eq!(chat["plugin_price"], original_price);
    assert_eq!(chat["sort_price"], 10.0);

    // Reset restores the plugin price and its sort_price.
    let (status, reset) = admin_delete(&h, &model_path).await;
    assert_eq!(status, 200, "{reset}");
    assert_eq!(reset["price_source"], "plugin");
    assert_eq!(reset["price"], original_price);
    assert_eq!(reset["plugin_price"], original_price);
    assert_eq!(reset["sort_price"], 3.0);

    // Tool entries: operator edit survives refresh, reset restores, sort_price reorders.
    let (_, tools) = admin_get(&h, "/tools").await;
    let names: Vec<&str> = tools["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["local_name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["echo", "image"]);
    assert_eq!(tools["items"][0]["sort_price"], 0.01);

    let calls_price = price(&[("calls", 5.0, 1.0)]);
    let tool_path = format!("/tools/{}/tool/echo/price", pid(&plugin_id));
    let (status, entry) = admin_put(&h, &tool_path, json!({"price": calls_price})).await;
    assert_eq!(status, 200, "{entry}");
    assert_eq!(entry["price_source"], "operator");
    assert_eq!(entry["sort_price"], 5.0);
    assert_eq!(entry["plugin_price"]["rules"][0]["rate"], 0.01);
    let (status, fresh) = admin_post(&h, &format!("{plugin_path}/refresh"), json!({})).await;
    assert_eq!(status, 200, "{fresh}");
    let (_, tools) = admin_get(&h, "/tools").await;
    let order: Vec<&str> = tools["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["local_name"].as_str().unwrap())
        .collect();
    assert_eq!(order, vec!["image", "echo"], "sort_price orders tools_list");
    assert_eq!(tools["items"][1]["price_source"], "operator");
    assert_eq!(tools["items"][1]["sort_price"], 5.0);
    let (status, reset) = admin_delete(&h, &tool_path).await;
    assert_eq!(status, 200, "{reset}");
    assert_eq!(reset["price_source"], "plugin");
    assert_eq!(reset["sort_price"], 0.01);

    // Invalid prices → 400 invalid_request with details.field = price.
    for bad in [
        json!({"currency": "EUR", "rules": []}),
        json!({"currency": "USD", "rules": [{"measure": "input_tokens", "rate": -1.0, "per": 1.0}]}),
        json!({"currency": "USD", "rules": [{"measure": "input_tokens", "rate": 1.0, "per": 0.0}]}),
        json!({"currency": "USD", "rules": [{"measure": "", "rate": 1.0, "per": 1.0}]}),
        json!({"currency": "USD", "rules": (0..65).map(|_| json!({"measure": "calls", "rate": 1.0, "per": 1.0})).collect::<Vec<_>>()}),
    ] {
        let (status, body) = admin_put(&h, &model_path, json!({"price": bad})).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");
        assert_eq!(body["error"]["details"]["field"], "price");
    }
    let (status, body) = admin_put(
        &h,
        &format!("/models/{}/chat/nope/price", pid(&plugin_id)),
        json!({"price": price(&[("calls", 1.0, 1.0)])}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(body["error"]["details"]["resource"], "model");
    let (status, body) = admin_put(
        &h,
        &format!("/models/{}/bogus/test-chat/price", pid(&plugin_id)),
        json!({"price": price(&[("calls", 1.0, 1.0)])}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "surface");
    let (status, body) = admin_put(
        &h,
        &format!("/tools/{}/bogus/echo/price", pid(&plugin_id)),
        json!({"price": price(&[("calls", 1.0, 1.0)])}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "kind");
    let (status, body) =
        admin_delete(&h, &format!("/tools/{}/tool/nope/price", pid(&plugin_id))).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["details"]["resource"], "tool");
}

#[tokio::test]
async fn p4_search_tool_fts() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "search", "search1").await;
    let echo_name = naming::mcp_name("local:search", "echo");
    let image_name = naming::mcp_name("local:search", "image");

    async fn search(h: &Harness, args: Value) -> (u16, Value) {
        let (status, _, response) = mcp_tools_call(h, "search_tool", args).await;
        if status != 200 {
            return (status, response);
        }
        if response.get("result").is_none() {
            return (status, response);
        }
        let result = &response["result"];
        assert_eq!(result["isError"], json!(false), "{response}");
        let text = result["content"][0]["text"].as_str().unwrap();
        (status, serde_json::from_str(text).unwrap())
    }

    // Mapping: name is the registered mcp_name, plus description, plugin_id, score.
    let (_, body) = search(&h, json!({"query": "echo"})).await;
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["name"], echo_name);
    assert_eq!(results[0]["description"], "Echo the arguments back");
    assert_eq!(results[0]["plugin_id"], plugin_id);
    assert_eq!(results[0]["price"]["currency"], "USD");
    assert_eq!(results[0]["price"]["rules"][0]["measure"], "calls");
    assert_eq!(results[0]["sort_price"], json!(0.01));
    assert!(results[0]["score"].is_number());
    assert!(
        results[0]["score"].as_f64().unwrap() <= 0.0,
        "bm25 score: {}",
        results[0]
    );

    // Case-insensitive and multi-term AND (every term quoted).
    let (_, body) = search(&h, json!({"query": "ECHO arguments"})).await;
    assert_eq!(body["results"][0]["name"], echo_name);
    // Natural queries OR/prefix match (D204): both entries share the word `image`/`echo`.
    let (_, body) = search(&h, json!({"query": "echo image"})).await;
    let names: Vec<&str> = body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{body}");
    assert!(names.contains(&echo_name.as_str()));
    assert!(names.contains(&image_name.as_str()));
    let (_, body) = search(&h, json!({"query": "echo OR image"})).await;
    assert_eq!(body["results"].as_array().unwrap().len(), 2);
    // A natural sentence finds image tools by prefix/OR matching (stopwords ignored).
    let (_, body) = search(&h, json!({"query": "generate an image of a cat"})).await;
    let results = body["results"].as_array().unwrap();
    assert!(
        results.iter().any(|r| r["name"] == image_name.as_str()),
        "{body}"
    );
    assert!(
        !results.iter().any(|r| r["name"] == echo_name.as_str()),
        "{body}"
    );
    let (_, body) = search(&h, json!({"query": "ec\"ho"})).await;
    assert!(
        body["results"].is_array(),
        "inner quotes are doubled, not a syntax error"
    );
    let (_, body) = search(&h, json!({"query": "image"})).await;
    assert_eq!(body["results"][0]["name"], image_name);

    // Empty/whitespace query → no results and a short hint; zero-result queries hint too.
    for query in ["", "   ", "zzzznotfound"] {
        let (_, body) = search(&h, json!({"query": query})).await;
        assert_eq!(body["results"], json!([]), "query {query:?}");
        assert!(
            body["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("tools/list")),
            "query {query:?}: {body}"
        );
    }

    // "object" appears in both entries' schema_text; default lists both, ranked by bm25
    // ascending with equal-score ties by mcp_name ascending, limit clamped to 1..50.
    let (_, body) = search(&h, json!({"query": "object"})).await;
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    let names: Vec<&str> = results
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&echo_name.as_str()));
    assert!(names.contains(&image_name.as_str()));
    let score0 = results[0]["score"].as_f64().unwrap();
    let score1 = results[1]["score"].as_f64().unwrap();
    assert!(score0 <= score1, "bm25 ascending: {score0} <= {score1}");
    let (_, body) = search(&h, json!({"query": "object", "limit": 0})).await;
    assert_eq!(
        body["results"].as_array().unwrap().len(),
        1,
        "limit clamps to 1"
    );
    let (_, body) = search(&h, json!({"query": "object", "limit": 1})).await;
    assert_eq!(body["results"].as_array().unwrap().len(), 1);
    let (_, body) = search(&h, json!({"query": "object", "limit": 999})).await;
    assert_eq!(
        body["results"].as_array().unwrap().len(),
        2,
        "limit clamps to 50"
    );

    // Missing query → JSON-RPC -32602 invalid params.
    let (status, _, response) = mcp_tools_call(&h, "search_tool", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(response["error"]["code"], -32602, "{response}");

    // REST admin_tools_search parity + argument validation.
    let (status, body) = admin_get(&h, "/tools/search?q=echo").await;
    assert_eq!(status, 200);
    assert_eq!(body["items"][0]["name"], echo_name);
    assert_eq!(body["items"][0]["sort_price"], json!(0.01));
    assert_eq!(body["items"][0]["price"]["currency"], "USD");
    let (status, body) = admin_get(&h, "/tools/search?q=object&limit=0").await;
    assert_eq!(status, 200);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    let (status, body) = admin_get(&h, "/tools/search").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "q");
    let (status, body) = admin_get(&h, "/tools/search?q=echo&limit=abc").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "limit");
}

async fn models_list(h: &Harness) -> Vec<(String, String)> {
    let (_, body) = admin_get(h, "/models").await;
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["declared_name"].as_str().unwrap().to_string(),
                m["name"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

async fn canonical_models(h: &Harness) -> Vec<String> {
    let response = reqwest::Client::new()
        .get(h.data_url("/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect()
}

async fn chat_status(h: &Harness, model: &str) -> u16 {
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": model,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false,
        }))
        .send()
        .await
        .unwrap();
    response.status().as_u16()
}

#[tokio::test]
async fn p4_aliases() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "aliases", "aliases1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;

    // Initially: canonical names, no aliases.
    assert!(
        canonical_models(&h)
            .await
            .contains(&"test-chat".to_string())
    );
    assert_eq!(chat_status(&h, "test-embed").await, 404);

    // Set alias gpt → test-chat: the alias resolves in routing; models keep test-chat.
    let (status, alias) = admin_put(&h, "/aliases/gpt", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{alias}");
    assert_eq!(alias["alias"], "gpt");
    assert_eq!(alias["target"], "test-chat");
    assert!(alias["updated_at"].as_i64().unwrap() > 0);
    let (_, list) = admin_get(&h, "/aliases").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["alias"], "gpt");
    assert_eq!(chat_status(&h, "gpt").await, 200);
    assert!(!canonical_models(&h).await.contains(&"gpt".to_string()));

    // Shadowing a real model name is legal: test-embed → test-chat renames the
    // plugin-declared test-embed model to test-chat (D72).
    let (status, shadow) =
        admin_put(&h, "/aliases/test-embed", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{shadow}");
    let models = models_list(&h).await;
    assert!(
        models
            .iter()
            .any(|(declared, name)| declared == "test-embed" && name == "test-chat"),
        "{models:?}"
    );
    let names = canonical_models(&h).await;
    assert!(!names.contains(&"test-embed".to_string()));
    assert_eq!(
        chat_status(&h, "test-embed").await,
        200,
        "alias shadows the embedding model"
    );

    // Bad targets → 400 invalid_request with details.field = target.
    let (status, body) = admin_put(&h, "/aliases/bad", json!({"target": "nope"})).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "target");
    let (status, body) = admin_put(&h, "/aliases/bad", json!({"target": "gpt"})).await;
    assert_eq!(status, 400, "target is itself an alias key: {body}");
    assert_eq!(body["error"]["details"]["field"], "target");
    let (status, body) = admin_put(&h, "/aliases/test-chat", json!({"target": "test-chat"})).await;
    assert_eq!(status, 400, "alias == target: {body}");
    assert_eq!(body["error"]["details"]["field"], "target");

    // Removing the shadow restores the canonical list and the model name.
    let (status, removed) = admin_delete(&h, "/aliases/test-embed").await;
    assert_eq!(status, 200);
    assert_eq!(removed, json!({"removed": true}));
    assert!(
        canonical_models(&h)
            .await
            .contains(&"test-embed".to_string())
    );
    let models = models_list(&h).await;
    assert!(
        models
            .iter()
            .any(|(declared, name)| declared == "test-embed" && name == "test-embed"),
        "{models:?}"
    );
    assert_eq!(chat_status(&h, "test-embed").await, 404);
    let (status, body) = admin_delete(&h, "/aliases/nope").await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(body["error"]["details"]["resource"], "alias");
    let (status, _) = admin_delete(&h, "/aliases/gpt").await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn p4_records_filters() {
    let h = Harness::start();
    let db = harness::open_db(&h);

    let mut a = sample_request(
        "req-a",
        1000,
        RequestKind::Chat,
        WireFormat::OpenaiChat,
        Some("m1"),
        RequestStatus::Ok,
        Some(200),
    );
    a.attempts = 2;
    a.tool_rounds = 1;
    a.cost_usd = 0.5;
    db.insert_request(
        &a,
        &[
            sample_attempt("req-a", 1, AttemptKind::Tool),
            sample_attempt("req-a", 0, AttemptKind::Model),
        ],
    )
    .unwrap();
    db.insert_request(
        &sample_request(
            "req-b",
            1000,
            RequestKind::McpTool,
            WireFormat::Mcp,
            None,
            RequestStatus::Error,
            None,
        ),
        &[sample_attempt("req-b", 0, AttemptKind::Tool)],
    )
    .unwrap();
    db.insert_request(
        &sample_request(
            "req-c",
            2000,
            RequestKind::Embedding,
            WireFormat::OpenaiEmbeddings,
            Some("m2"),
            RequestStatus::Ok,
            Some(200),
        ),
        &[],
    )
    .unwrap();
    db.insert_request(
        &sample_request(
            "req-d",
            500,
            RequestKind::Chat,
            WireFormat::OpenaiChat,
            Some("m2"),
            RequestStatus::Cancelled,
            Some(499),
        ),
        &[],
    )
    .unwrap();
    db.insert_request(
        &sample_request(
            "req-e",
            500,
            RequestKind::Chat,
            WireFormat::OpenaiChat,
            Some("m1"),
            RequestStatus::Ok,
            Some(200),
        ),
        &[],
    )
    .unwrap();

    let ids = |body: &Value| -> Vec<String> {
        body["items"]
            .as_array()
            .unwrap_or_else(|| panic!("no items: {body}"))
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    };

    let (status, body) = admin_get(&h, "/records").await;
    assert_eq!(status, 200);
    assert_eq!(
        ids(&body),
        vec!["req-c", "req-b", "req-a", "req-e", "req-d"],
        "started_at DESC, id DESC"
    );
    // mcp_tool rows carry the first attempt entry name; other kinds are null.
    let entry_for = |id: &str| {
        body["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["id"] == id)
            .map(|item| item["entry"].clone())
            .expect("record")
    };
    assert_eq!(entry_for("req-b"), json!("echo"));
    assert!(entry_for("req-a").is_null());
    assert!(entry_for("req-c").is_null());

    // limit and exclusive before cursor (including equal-started_at ties).
    let (_, body) = admin_get(&h, "/records?limit=2").await;
    assert_eq!(ids(&body), vec!["req-c", "req-b"]);
    let (_, body) = admin_get(&h, "/records?before=1000:req-b").await;
    assert_eq!(ids(&body), vec!["req-a", "req-e", "req-d"]);
    let (_, body) = admin_get(&h, "/records?before=1000:req-a").await;
    assert_eq!(ids(&body), vec!["req-e", "req-d"]);
    let (_, body) = admin_get(&h, "/records?before=500:req-e").await;
    assert_eq!(ids(&body), vec!["req-d"]);
    let (_, body) = admin_get(&h, "/records?limit=2&before=1000:req-b").await;
    assert_eq!(ids(&body), vec!["req-a", "req-e"]);

    // Filters: model, kind, status, and combinations.
    let (_, body) = admin_get(&h, "/records?model=m1").await;
    assert_eq!(ids(&body), vec!["req-a", "req-e"]);
    let (_, body) = admin_get(&h, "/records?kind=chat").await;
    assert_eq!(ids(&body), vec!["req-a", "req-e", "req-d"]);
    let (_, body) = admin_get(&h, "/records?status=error").await;
    assert_eq!(ids(&body), vec!["req-b"]);
    let (_, body) = admin_get(&h, "/records?kind=chat&status=ok&model=m1").await;
    assert_eq!(ids(&body), vec!["req-a", "req-e"]);

    // Limit clamps to 1..500; bad query values are 400 invalid_request with field.
    let (_, body) = admin_get(&h, "/records?limit=0").await;
    assert_eq!(ids(&body), vec!["req-c"]);
    let (_, body) = admin_get(&h, "/records?limit=1000").await;
    assert_eq!(ids(&body).len(), 5);
    let (status, body) = admin_get(&h, "/records?limit=abc").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "limit");
    let (status, body) = admin_get(&h, "/records?before=bad").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "before");
    let (status, body) = admin_get(&h, "/records?before=x:req-a").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "before");
    let (status, body) = admin_get(&h, "/records?kind=bogus").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "kind");
    let (status, body) = admin_get(&h, "/records?status=bogus").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "status");

    // Get with attempts ordered by attempt_index ascending.
    let (status, body) = admin_get(&h, "/records/req-a").await;
    assert_eq!(status, 200, "{body}");
    let request = &body["request"];
    assert_eq!(request["id"], "req-a");
    assert_eq!(request["kind"], "chat");
    assert_eq!(request["wire_format"], "openai_chat");
    assert_eq!(request["model"], "m1");
    assert!(request["entry"].is_null());
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["attempts"], 2);
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(request["cost_usd"], 0.5);
    let attempts = body["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["attempt_index"], 0);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["provider_model"], "m");
    assert_eq!(attempts[0]["usage"], json!({"measures": {"calls": 1}}));
    assert_eq!(attempts[1]["attempt_index"], 1);
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["entry"], "echo");

    let (status, body) = admin_get(&h, "/records/nope").await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(
        body["error"]["details"],
        json!({"resource": "record", "id": "nope"})
    );

    // Same filters through the MCP admin tool.
    let (_, _, response) = mcp_tools_call(
        &h,
        "admin_records_list",
        json!({"kind": "chat", "status": "ok", "limit": 10}),
    )
    .await;
    let body = mcp_result_json(&response, "admin_records_list");
    assert_eq!(ids(&body), vec!["req-a", "req-e"]);
}

async fn flaky_chat(h: &Harness) -> reqwest::Response {
    reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false,
        }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn p4_settings_hot_swap() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "hotswap", "hotswap1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;

    // Hold the upstream chat response so the invocation is in flight after its settings
    // snapshot was taken, then swap the setting: the in-flight invocation keeps its
    // snapshot (it read behavior=ok and forwards), the next one sees behavior=error.
    support::set_surface_delay("hotswap1", "chat", Duration::from_millis(3000));
    let in_flight = tokio::spawn({
        let url = h.data_url("/v1/chat/completions");
        async move {
            reqwest::Client::new()
                .post(url)
                .json(&json!({
                    "model": "test-chat",
                    "messages": [{"role": "user", "content": "hi"}],
                    "stream": false,
                }))
                .send()
                .await
                .unwrap()
        }
    });
    let deadline = Instant::now() + harness::ready_timeout();
    while support::recorded_payloads("hotswap1", "chat").is_empty() {
        assert!(
            Instant::now() < deadline,
            "in-flight request never reached upstream"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    set_setting(&h, &plugin_id, "behavior", json!("error")).await;
    let response = in_flight.await.unwrap();
    assert_eq!(
        response.status(),
        200,
        "in-flight invocation kept the old snapshot (ok)"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello");

    // The next invocation sees the new value.
    let response = flaky_chat(&h).await;
    assert_eq!(
        response.status(),
        500,
        "next invocation sees behavior=error"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_error");

    // {"value": null} clears back to the default (ok).
    let (status, cleared) = admin_put(
        &h,
        &format!("/settings/{}/behavior", pid(&plugin_id)),
        json!({"value": null}),
    )
    .await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["value"].is_null());
    let (_, list) = admin_get(&h, &format!("/settings?plugin_id={}", pid(&plugin_id))).await;
    let behavior = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "behavior")
        .unwrap();
    assert!(behavior["value"].is_null());
    let response = flaky_chat(&h).await;
    assert_eq!(
        response.status(),
        200,
        "cleared value falls back to the default"
    );

    // Clearing the required api_key → configuration_error (missing_setting).
    set_setting(&h, &plugin_id, "api_key", json!(null)).await;
    let response = flaky_chat(&h).await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "configuration_error");
}

#[tokio::test]
async fn p4_admin_errors() {
    let h = Harness::start_with_env(
        "",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &support::base_url())],
    );
    let (plugin_id, _) = install_plugin(&h, "errors", "errors1").await;

    // 404 not_found details {resource, id}.
    for (method, path, resource, id) in [
        (
            reqwest::Method::GET,
            "/plugins/nope".to_string(),
            "plugin",
            "nope",
        ),
        (
            reqwest::Method::DELETE,
            "/aliases/nope".to_string(),
            "alias",
            "nope",
        ),
        (
            reqwest::Method::GET,
            "/records/nope".to_string(),
            "record",
            "nope",
        ),
        (
            reqwest::Method::PUT,
            format!("/settings/{}/nope", pid(&plugin_id)),
            "plugin", // resolved plugin id is valid: checked separately below
            "x",
        ),
    ] {
        if resource == "plugin" {
            continue;
        }
        let body = if method == reqwest::Method::PUT {
            Some(json!({"value": "x"}))
        } else {
            None
        };
        let (status, _, response) =
            admin_request(&h, method, &path, body, Some(&h.admin_token)).await;
        assert_eq!(status, 404, "{path}: {response}");
        assert_eq!(response["error"]["code"], "not_found");
        assert_eq!(
            response["error"]["details"],
            json!({"resource": resource, "id": id}),
            "{path}"
        );
    }
    let (status, body) = admin_get(&h, "/plugins/nope").await;
    assert_eq!(status, 404);
    assert_eq!(
        body["error"]["details"],
        json!({
            "resource": "plugin",
            "id": "nope",
            "candidates": ["errors"],
            "hint": "installed plugins: errors",
        })
    );
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/nope", pid(&plugin_id)),
        json!({"value": "x"}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(
        body["error"]["details"],
        json!({
            "resource": "setting",
            "id": "nope",
            "plugin_id": plugin_id,
            "hint": format!("call admin_settings_list?plugin_id={plugin_id} to list settings"),
            "docs": "https://github.com/aimlapi/atomic-router/blob/main/docs/usage.md",
        })
    );
    let (status, body) = admin_put(
        &h,
        &format!("/models/{}/chat/nope/price", pid(&plugin_id)),
        json!({"price": price(&[("calls", 1.0, 1.0)])}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["details"]["resource"], "model");
    let (status, body) = admin_put(
        &h,
        &format!("/tools/{}/tool/nope/price", pid(&plugin_id)),
        json!({"price": price(&[("calls", 1.0, 1.0)])}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["details"]["resource"], "tool");

    // 400 invalid_request details {field}.
    let (status, body) = admin_post(&h, "/plugins", json!({})).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/behavior", pid(&plugin_id)),
        json!({"value": 5}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "value");
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/upstream_url", pid(&plugin_id)),
        json!({"value": "not a url"}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "value");
    let (status, body) = admin_put(&h, "/aliases/x", json!({"target": "missing"})).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "target");
    let (status, body) = admin_put(
        &h,
        &format!("/models/{}/chat/test-chat/price", pid(&plugin_id)),
        json!({"price": {"currency": "EUR", "rules": []}}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "price");
    let (status, body) = admin_get(&h, "/records?limit=abc").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["details"]["field"], "limit");

    // 409 conflict {slug}: two local stems that normalize to the same slug.
    let wasm = support::test_plugin_wasm_bytes();
    let dir_a = h.home.path().join("a");
    let dir_b = h.home.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    std::fs::write(dir_a.join("Case.wasm"), &wasm).unwrap();
    std::fs::write(dir_b.join("case.wasm"), &wasm).unwrap();
    let base = support::base("errors_slug");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({
            "source": dir_a.join("Case.wasm").to_string_lossy(),
            "settings": {"upstream_url": base},
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["slug"], "local_case");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({
            "source": dir_b.join("case.wasm").to_string_lossy(),
            "settings": {"upstream_url": base},
        }),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["details"],
        json!({
            "slug": "local_case",
            "hint": "another plugin with the same file stem or asset is installed — remove it first (admin_plugins_remove <plugin id>) or rename the file",
        })
    );

    // 409 conflict {mcp_name}: a plugin key whose entry mcp_name normalizes into the
    // reserved `admin_*` namespace.
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({"source": "github:admin/repo:v1:plugin.wasm"}),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["details"],
        json!({
            "mcp_name": "admin_repo__plugin_wasm__echo",
            "hint": "two plugins declare the same tool name \"admin_repo__plugin_wasm__echo\" — remove or rename one of the plugins",
        })
    );

    // 409 conflict {mcp_name}: the same normalized name across two plugins whose slugs
    // differ (`cross.y` vs `cross_y` normalize to the same `local_cross_y__echo`).
    let dotted = h.home.path().join("cross.y.wasm");
    let underscored = h.home.path().join("cross_y.wasm");
    std::fs::write(&dotted, &wasm).unwrap();
    std::fs::write(&underscored, &wasm).unwrap();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({
            "source": dotted.to_string_lossy(),
            "settings": {"upstream_url": support::base("cross1")},
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["slug"], "local_cross.y");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({
            "source": underscored.to_string_lossy(),
            "settings": {"upstream_url": support::base("cross2")},
        }),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["details"],
        json!({
            "mcp_name": "local_cross_y__echo",
            "hint": "two plugins declare the same tool name \"local_cross_y__echo\" — remove or rename one of the plugins",
        })
    );

    // 409 conflict {mcp_name}: same-descriptor collision (two entries normalize to one
    // mcp_name) as produced by catalog::prepare on the admin install path.
    let db = harness::open_db(&h);
    let entry = |name: &str| {
        json!({
            "kind": "tool",
            "manifest": {
                "name": name,
                "description": "x",
                "input_schema": {"type": "object"},
                "output_schema": null,
                "tags": [],
                "price": {"currency": "USD", "rules": []},
            },
        })
    };
    let descriptor = json!({
        "contract": "atomic-router:provider@0.4.0",
        "models": [],
        "entries": [entry("Echo"), entry("echo")],
        "skills": [],
        "settings": [],
        "hosts": [],
        "dependencies": [],
        "catalog_ttl_s": 0,
    });
    let error = atomic_router_catalog::prepare(&db, "local:collide", &descriptor, 1)
        .expect_err("same-descriptor mcp_name collision");
    assert_eq!(error.code, "conflict");
    assert_eq!(error.status, 409);
    assert_eq!(
        error.details,
        Some(json!({
            "mcp_name": "local_collide__echo",
            "hint": "two plugins declare the same tool name \"local_collide__echo\" — remove or rename one of the plugins",
        }))
    );
}

// ---------------------------------------------------------------------------------------
// Coverage extras: MCP tool calls, skills, lazy refresh
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p4_mcp_tool_call() {
    let h = Harness::start();
    let (plugin_id, base) = install_plugin(&h, "mcp", "mcp1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let echo_name = naming::mcp_name("local:mcp", "echo");
    let image_name = naming::mcp_name("local:mcp", "image");

    // initialize advertises the tools/resources/skills capabilities and instructions.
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
                "clientInfo": {"name": "test", "version": "1.0"},
            },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init.status(), 200);
    let init: Value = init.json().await.unwrap();
    let caps = &init["result"]["capabilities"];
    assert_eq!(caps["tools"]["listChanged"], false);
    assert!(caps["resources"].is_object());
    assert!(caps["extensions"]["io.modelcontextprotocol/skills"].is_object());
    assert_eq!(init["result"]["serverInfo"]["name"], "atomic-router");
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("atomic-router"));
    assert!(instructions.contains("atomic-router-plugins"));
    assert!(instructions.contains("atomic-router-security"));
    assert!(instructions.contains("add-a-plugin"));
    assert!(instructions.contains("search_tool"));
    assert!(instructions.contains("skills/get"));

    // tools/list carries the manifest description and inputSchema.
    let (status, _, list) = mcp_rpc(&h, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    let tools = list["result"]["tools"].as_array().unwrap();
    let echo_tool = tools
        .iter()
        .find(|t| t["name"] == echo_name.as_str())
        .expect("echo tool listed");
    assert_eq!(echo_tool["description"], "Echo the arguments back");
    assert_eq!(echo_tool["inputSchema"], json!({"type": "object"}));

    // Script a rich opaque response (flat resource block, per provider-contract).
    support::script_surface(
        "mcp1",
        "tool",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [
                {"type": "text", "text": "echoed"},
                {"type": "resource", "uri": "file://x", "mimeType": "text/markdown", "text": "body"}
            ],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );

    let (status, headers, response) =
        mcp_tools_call(&h, &echo_name, json!({"hello": "world"})).await;
    assert_eq!(status, 200, "{response}");
    let request_id = headers
        .get("x-request-id")
        .expect("tools/call carries X-Request-Id")
        .to_str()
        .unwrap()
        .to_string();
    let parsed = uuid::Uuid::parse_str(&request_id).expect("X-Request-Id is a UUID");
    assert_eq!(parsed.get_version_num(), 7, "X-Request-Id is UUIDv7");
    let result = &response["result"];
    assert_eq!(result["isError"], json!(false), "{response}");
    let content = result["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[0], json!({"type": "text", "text": "echoed"}));
    assert_eq!(content[1]["type"], "resource");
    assert_eq!(content[1]["resource"]["uri"], "file://x");
    assert_eq!(content[1]["resource"]["mimeType"], "text/markdown");
    assert_eq!(content[1]["resource"]["text"], "body");

    // The opaque request envelope carries the arguments unchanged.
    let payloads = support::recorded_payloads("mcp1", "tool");
    assert_eq!(payloads.len(), 1);
    assert_eq!(
        payloads[0],
        json!({
            "schema": "atomic-router.opaque.request/v1",
            "arguments": {"hello": "world"},
        })
    );

    // Request + attempt record written under the header id.
    let (request, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(request["id"], request_id);
    assert_eq!(request["kind"], "mcp_tool");
    assert_eq!(request["wire_format"], "mcp");
    assert!(request["model"].is_null());
    // Record list/get expose the tool entry name for mcp_tool rows (D208).
    let (status, detail) = admin_get(&h, &format!("/records/{request_id}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["request"]["entry"], "echo");
    let (status, listed) = admin_get(&h, "/records?kind=mcp_tool&limit=10").await;
    assert_eq!(status, 200, "{listed}");
    let listed_item = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == request_id.as_str())
        .expect("listed mcp_tool record");
    assert_eq!(listed_item["entry"], "echo");
    assert_eq!(request["status"], "ok");
    assert!(request["http_status"].is_null());
    assert_eq!(request["attempts"], 1);
    assert_eq!(request["tool_rounds"], 0);
    assert!(
        request["media_output"].is_null(),
        "non-media tool records carry no media_output"
    );
    assert!((request["cost_usd"].as_f64().unwrap() - 0.01).abs() < 1e-12);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["kind"], "tool");
    assert_eq!(attempts[0]["plugin_id"], plugin_id);
    assert_eq!(attempts[0]["entry"], "echo");
    assert!(attempts[0]["provider_model"].is_null());
    assert_eq!(attempts[0]["status"], "ok");
    assert!(attempts[0]["http_status"].is_null());
    assert_eq!(attempts[0]["usage"], json!({"measures": {"calls": 1.0}}));
    assert!((attempts[0]["cost_usd"].as_f64().unwrap() - 0.01).abs() < 1e-12);
    let _ = base;

    // Media entry: attempt kind media, entry = manifest.name.
    support::script_surface(
        "mcp1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{"url": "https://v3b.fal.media/pic.jpg", "width": 64, "height": 32,
                            "content_type": "image/jpeg"}]
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
    let (_, media_headers, media_response) =
        mcp_tools_call(&h, &image_name, json!({"prompt": "cat"})).await;
    let media_id = media_headers
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        media_response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("https://v3b.fal.media/pic.jpg")
    );
    let (media_request, media_attempts) = wait_for_record(&h, &media_id).await;
    assert_eq!(media_request["kind"], "mcp_tool");
    assert_eq!(media_attempts[0]["kind"], "media");
    assert_eq!(media_attempts[0]["entry"], "image");
    assert_eq!(
        media_request["media_output"],
        json!([{
            "url": "https://v3b.fal.media/pic.jpg",
            "kind": "image",
            "content_type": "image/jpeg",
            "width": 64,
            "height": 32
        }])
    );

    // Provider failure → CallToolResult isError:true with the router error JSON text.
    set_setting(&h, &plugin_id, "api_key", json!(null)).await;
    let (_, error_headers, error_response) = mcp_tools_call(&h, &echo_name, json!({"a": 1})).await;
    let error_id = error_headers
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(error_response["result"]["isError"], json!(true));
    let error_json: Value = serde_json::from_str(
        error_response["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(error_json["error"]["code"], "configuration_error");
    assert_eq!(error_json["error"]["details"]["plugin_id"], plugin_id);
    assert_eq!(error_json["error"]["details"]["setting"], "api_key");
    let (error_request, error_attempts) = wait_for_record(&h, &error_id).await;
    assert_eq!(error_request["status"], "error");
    assert_eq!(error_request["error_code"], "configuration_error");
    assert!(error_request["http_status"].is_null());
    assert_eq!(error_attempts[0]["status"], "error");
    assert_eq!(error_attempts[0]["http_status"], 400);
    assert_eq!(error_attempts[0]["error_code"], "configuration_error");
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;

    // Unknown tool name → JSON-RPC -32602; the tools/call still gets a fresh id.
    let (status, unknown_headers, unknown) =
        mcp_tools_call(&h, "definitely_not_a_tool", json!({})).await;
    assert_eq!(status, 200, "{unknown}");
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
    assert!(unknown_headers.get("x-request-id").is_some());

    // Admin tool via MCP needs no token and returns the REST JSON as text.
    let (_, _, admin_response) = mcp_tools_call(&h, "admin_plugins_list", json!({})).await;
    let admin_body = mcp_result_json(&admin_response, "admin_plugins_list");
    assert_eq!(admin_body["items"][0]["id"], plugin_id);

    // Admin tool error → CallToolResult isError:true with the admin envelope text.
    let (_, _, admin_error) =
        mcp_tools_call(&h, "admin_plugins_get", json!({"plugin_id": "nope"})).await;
    assert_eq!(admin_error["result"]["isError"], json!(true));
    let admin_error_json: Value = serde_json::from_str(
        admin_error["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(admin_error_json["error"]["code"], "not_found");
    assert_eq!(admin_error_json["error"]["details"]["resource"], "plugin");

    // search_tool via MCP.
    let (_, _, search_response) = mcp_tools_call(&h, "search_tool", json!({"query": "echo"})).await;
    let search = mcp_result_json(&search_response, "search_tool");
    assert_eq!(search["results"][0]["name"], echo_name);
}

#[tokio::test]
async fn p4_mcp_total_ms() {
    let h = Harness::start_with("[timeouts]\ntotal_ms = 80\n");
    let (plugin_id, _) = install_plugin(&h, "mcp_total", "mcp_total1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let echo_name = naming::mcp_name("local:mcp_total", "echo");
    support::set_surface_delay("mcp_total1", "tool", Duration::from_millis(3000));
    let (status, headers, response) = mcp_tools_call(&h, &echo_name, json!({"slow": true})).await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let error_json: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(error_json["error"]["code"], "timeout");
    assert_eq!(error_json["error"]["details"]["deadline"], "total_ms");
    let request_id = headers
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let (request, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["error_code"], "timeout");
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[0]["error_code"], "timeout");
    assert!(attempts[0]["http_status"].is_null());
}

#[tokio::test]
async fn p4_mcp_skills() {
    let h = Harness::start();
    let (_, _) = install_plugin(&h, "skills", "skills1").await;
    let skill_uri = "skill://local_skills/test-skill/SKILL.md";

    let (status, _, list) = mcp_rpc(&h, "skills/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    let skills = list["result"]["skills"].as_array().unwrap();
    // P6/D153: the four bundled router skills are served alongside the plugin skill.
    assert_eq!(skills.len(), 5, "{list}");
    let plugin_skill = skills
        .iter()
        .find(|skill| skill["uri"] == skill_uri)
        .expect("plugin skill listed");
    assert_eq!(plugin_skill["frontmatter"]["name"], "test-skill");
    assert_eq!(plugin_skill["frontmatter"]["description"], "A test skill");
    let resources = plugin_skill["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0]["uri"], skill_uri);
    assert!(
        resources[0]["digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
    assert!(resources[0]["size"].as_u64().unwrap() > 0);
    for uri in [
        "skill://router/atomic-router/SKILL.md",
        "skill://router/atomic-router-plugins/SKILL.md",
        "skill://router/atomic-router-security/SKILL.md",
        "skill://router/add-a-plugin/SKILL.md",
    ] {
        assert!(
            skills.iter().any(|skill| skill["uri"] == uri),
            "bundled skill {uri} listed: {list}"
        );
    }

    let (status, _, get) = mcp_rpc(&h, "skills/get", json!({"uri": skill_uri})).await;
    assert_eq!(status, 200, "{get}");
    assert_eq!(get["result"]["skill"]["uri"], skill_uri);
    assert_eq!(get["result"]["skill"]["frontmatter"]["name"], "test-skill");

    let (_, _, missing) = mcp_rpc(
        &h,
        "skills/get",
        json!({"uri": "skill://local_skills/nope/SKILL.md"}),
    )
    .await;
    assert_eq!(missing["error"]["code"], -32602, "{missing}");

    let (status, _, resources_list) = mcp_rpc(&h, "resources/list", json!({})).await;
    assert_eq!(status, 200, "{resources_list}");
    let listed = resources_list["result"]["resources"].as_array().unwrap();
    // P6/D153: four bundled router skills + the plugin skill.
    assert_eq!(listed.len(), 5);
    let plugin_resource = listed
        .iter()
        .find(|resource| resource["uri"] == skill_uri)
        .expect("plugin skill resource listed");
    assert_eq!(plugin_resource["mimeType"], "text/markdown");
    assert!(
        listed
            .iter()
            .any(|resource| resource["uri"] == "skill://router/atomic-router/SKILL.md")
    );
    assert!(
        listed
            .iter()
            .any(|resource| resource["uri"] == "skill://router/add-a-plugin/SKILL.md")
    );
    assert!(
        listed
            .iter()
            .any(|resource| resource["uri"] == "skill://router/atomic-router-plugins/SKILL.md")
    );
    assert!(
        listed
            .iter()
            .any(|resource| resource["uri"] == "skill://router/atomic-router-security/SKILL.md")
    );

    let (status, _, read) = mcp_rpc(&h, "resources/read", json!({"uri": skill_uri})).await;
    assert_eq!(status, 200, "{read}");
    let contents = read["result"]["contents"].as_array().unwrap();
    assert_eq!(contents[0]["uri"], skill_uri);
    assert_eq!(contents[0]["mimeType"], "text/markdown");
    assert!(
        contents[0]["text"]
            .as_str()
            .unwrap()
            .contains("Test skill body.")
    );

    let (_, _, missing_resource) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://local_skills/test-skill/OTHER.md"}),
    )
    .await;
    assert_eq!(
        missing_resource["error"]["code"], -32602,
        "{missing_resource}"
    );
}

#[tokio::test]
async fn p4_mcp_short_tool_names_and_skill_uris_resolve() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "skills", "skills1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let canonical_tool = naming::mcp_name("local:skills", "echo");
    let canonical_skill = "skill://local_skills/test-skill/SKILL.md";

    // skills/list lists the canonical URI for the local plugin.
    let (status, _, list) = mcp_rpc(&h, "skills/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    assert!(
        list["result"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .any(|skill| skill["uri"] == canonical_skill),
        "{list}"
    );

    // Short skill URIs resolve when exactly one owner has that skill, returning the
    // canonical URI.
    let (status, _, read) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://test-skill/SKILL.md"}),
    )
    .await;
    assert_eq!(status, 200, "{read}");
    let contents = &read["result"]["contents"][0];
    assert_eq!(contents["uri"], canonical_skill);
    assert!(
        contents["text"]
            .as_str()
            .unwrap()
            .contains("Test skill body.")
    );
    let (status, _, get) = mcp_rpc(
        &h,
        "skills/get",
        json!({"uri": "skill://test-skill/SKILL.md"}),
    )
    .await;
    assert_eq!(status, 200, "{get}");
    assert_eq!(
        get["result"]["skill"]["uri"], "skill://test-skill/SKILL.md",
        "{get}"
    );
    assert_eq!(
        get["result"]["skill"]["resources"][0]["uri"], "skill://test-skill/SKILL.md",
        "{get}"
    );
    let (status, _, read) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://test-skill/SKILL.md"}),
    )
    .await;
    assert_eq!(status, 200, "{read}");

    // Short declared tool name and exact registered name both call the entry.
    for name in ["echo", canonical_tool.as_str()] {
        let (status, _, response) = mcp_tools_call(&h, name, json!({})).await;
        assert_eq!(status, 200, "{name}: {response}");
        assert_eq!(
            response["result"]["isError"],
            json!(false),
            "{name}: {response}"
        );
        assert_eq!(
            response["result"]["content"][0],
            json!({"type": "text", "text": "ok"}),
            "{name}: {response}"
        );
    }

    // Unknown tool suggests the closest registered name; unknown skill resource lists
    // candidates; missing file inside a known skill suggests its files.
    let (_, _, unknown_tool) = mcp_tools_call(&h, "local_skills__ecoh", json!({})).await;
    assert_eq!(unknown_tool["error"]["code"], -32602, "{unknown_tool}");
    let message = unknown_tool["error"]["message"].as_str().unwrap();
    assert!(message.contains("did you mean"), "{unknown_tool}");
    assert!(message.contains(&canonical_tool), "{unknown_tool}");

    let (_, _, unknown_skill) =
        mcp_rpc(&h, "skills/get", json!({"uri": "skill://nope/SKILL.md"})).await;
    assert_eq!(unknown_skill["error"]["code"], -32602, "{unknown_skill}");
    let message = unknown_skill["error"]["message"].as_str().unwrap();
    assert!(message.contains(canonical_skill), "{unknown_skill}");
    assert!(
        message.contains("skill://router/atomic-router/SKILL.md"),
        "{unknown_skill}"
    );

    let (_, _, missing_file) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://local_skills/test-skill/NOPE.md"}),
    )
    .await;
    assert_eq!(missing_file["error"]["code"], -32602, "{missing_file}");
    let message = missing_file["error"]["message"].as_str().unwrap();
    assert!(message.contains("did you mean"), "{missing_file}");
    assert!(message.contains(canonical_skill), "{missing_file}");

    // A second owner with the same declared tool and skill name makes the short forms
    // ambiguous; the error lists both registered names / canonical URIs.
    let (second_id, _) = install_plugin(&h, "skills2", "skills2").await;
    set_setting(&h, &second_id, "api_key", json!("k")).await;
    let second_tool = naming::mcp_name("local:skills2", "echo");
    let (_, _, ambiguous_tool) = mcp_tools_call(&h, "echo", json!({})).await;
    assert_eq!(ambiguous_tool["error"]["code"], -32602, "{ambiguous_tool}");
    let message = ambiguous_tool["error"]["message"].as_str().unwrap();
    assert!(message.contains("ambiguous tool"), "{ambiguous_tool}");
    assert!(message.contains(&canonical_tool), "{ambiguous_tool}");
    assert!(message.contains(&second_tool), "{ambiguous_tool}");
    let (_, _, ambiguous_skill) = mcp_rpc(
        &h,
        "resources/read",
        json!({"uri": "skill://test-skill/SKILL.md"}),
    )
    .await;
    assert_eq!(
        ambiguous_skill["error"]["code"], -32602,
        "{ambiguous_skill}"
    );
    let message = ambiguous_skill["error"]["message"].as_str().unwrap();
    assert!(message.contains("ambiguous skill"), "{ambiguous_skill}");
    assert!(message.contains(canonical_skill), "{ambiguous_skill}");
    assert!(
        message.contains("skill://local_skills2/test-skill/SKILL.md"),
        "{ambiguous_skill}"
    );
    // Exact registered names and full skill URIs still work.
    for name in [canonical_tool.as_str(), second_tool.as_str()] {
        let (_, _, response) = mcp_tools_call(&h, name, json!({})).await;
        assert_eq!(
            response["result"]["isError"],
            json!(false),
            "{name}: {response}"
        );
    }
}

#[tokio::test]
async fn p4_mcp_lazy_refresh() {
    // refresh_min_interval_ms = 0: a miss triggers one lazy refresh, retries once.
    let h = Harness::start_with("[limits]\nrefresh_min_interval_ms = 0\n");
    let (plugin_id, _) = install_plugin(&h, "lazy", "lazy1").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let echo_name = naming::mcp_name("local:lazy", "echo");
    {
        let db = harness::open_db(&h);
        let plugin = db.get_plugin(&plugin_id).unwrap().unwrap();
        db.replace_entries(&plugin.plugin_key, &[]).unwrap();
    }
    let (status, _, response) = mcp_tools_call(&h, &echo_name, json!({})).await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["result"]["isError"], json!(false), "{response}");
    assert_eq!(
        response["result"]["content"][0],
        json!({"type": "text", "text": "ok"})
    );
    {
        let db = harness::open_db(&h);
        assert_eq!(
            db.list_entries().unwrap().len(),
            2,
            "lazy refresh restored the catalog"
        );
    }

    // Still unknown after the retry → JSON-RPC -32602.
    let (status, _, unknown) = mcp_tools_call(&h, "not_a_tool", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");

    // With a generous interval a fresh plugin is not re-described on a miss even on a
    // slow instrumented runner.
    let h2 = Harness::start_with("[limits]\nrefresh_min_interval_ms = 600000\n");
    let (plugin_id2, _) = install_plugin(&h2, "lazy2", "lazy2").await;
    set_setting(&h2, &plugin_id2, "api_key", json!("k")).await;
    {
        let db = harness::open_db(&h2);
        let plugin = db.get_plugin(&plugin_id2).unwrap().unwrap();
        db.replace_entries(&plugin.plugin_key, &[]).unwrap();
    }
    let echo2 = naming::mcp_name("local:lazy2", "echo");
    let (_, _, miss) = mcp_tools_call(&h2, &echo2, json!({})).await;
    assert_eq!(miss["error"]["code"], -32602, "{miss}");
    let db = harness::open_db(&h2);
    assert!(
        db.list_entries().unwrap().is_empty(),
        "no lazy refresh within the interval"
    );
}

#[tokio::test]
async fn p4_admin_rest_validation() {
    // Small configured body limit (D115): admin REST enforces Content-Type and the limit
    // like the data plane.
    let h = Harness::start_with("[limits]\nbody_limit_bytes = 4096\n");
    let (plugin_id, _) = install_plugin(&h, "validation", "validation1").await;
    assert!(!plugin_id.is_empty());
    let client = reqwest::Client::new();

    // POST/PUT with a wrong Content-Type → 415 unsupported_media_type, envelope has no details.
    let response = client
        .post(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .header(reqwest::header::CONTENT_TYPE, "text/plain")
        .body(r#"{"source":"/nope.wasm"}"#)
        .send()
        .await
        .expect("admin request");
    assert_eq!(response.status().as_u16(), 415);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unsupported_media_type", "{body}");
    assert!(body["error"].get("details").is_none(), "{body}");

    // Missing Content-Type on a PUT → 415 as well.
    let response = client
        .put(h.admin_url("/api/v1/admin/aliases/ct"))
        .bearer_auth(&h.admin_token)
        .body(r#"{"target":"test-chat"}"#)
        .send()
        .await
        .expect("admin request");
    assert_eq!(response.status().as_u16(), 415);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unsupported_media_type", "{body}");

    // A body over the configured body_limit_bytes → 413 payload_too_large (not 400).
    let big = json!({"target": "test-chat", "padding": "x".repeat(5000)});
    let response = client
        .put(h.admin_url("/api/v1/admin/aliases/big"))
        .bearer_auth(&h.admin_token)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(big.to_string())
        .send()
        .await
        .expect("admin request");
    assert_eq!(response.status().as_u16(), 413);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "payload_too_large", "{body}");
    assert!(body["error"].get("details").is_none(), "{body}");

    // Under the limit with a charset parameter works normally.
    let response = client
        .put(h.admin_url("/api/v1/admin/aliases/ct"))
        .bearer_auth(&h.admin_token)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(r#"{"target":"test-chat"}"#)
        .send()
        .await
        .expect("admin request");
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["alias"], "ct", "{body}");
    assert_eq!(body["target"], "test-chat", "{body}");
}
