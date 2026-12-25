//! P21 (F11): MCP error-mapping and hint branches — unknown `admin_*` tool did-you-mean
//! (`closest_names`), a module trap over MCP (`wasm_trap`), an invalid opaque module
//! envelope over MCP (`chain_exhausted`), a blob resource content block, and a lazy-refresh
//! failure on an unknown tool.

mod harness;
mod support;

use atomic_router_shared::naming;
use harness::Harness;
use serde_json::{Value, json};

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

async fn mcp_tools_call(h: &Harness, name: &str, arguments: Value) -> Value {
    let mut params = json!({ "name": name, "arguments": arguments });
    if let Some(map) = params.as_object_mut() {
        map.insert("_meta".to_string(), mcp_meta());
    }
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
    assert_eq!(response.status().as_u16(), 200);
    let text = response.text().await.expect("mcp body");
    parse_jsonrpc(&text)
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

async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> (String, String, String) {
    let wasm = support::test_plugin_wasm_bytes();
    let path = h.home.path().join(format!("{name}.wasm"));
    std::fs::write(&path, wasm).expect("write plugin copy");
    let base = support::base(upstream_id);
    let (status, body) = admin_request(
        h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({
            "source": path.to_string_lossy(),
            "settings": { "upstream_url": base },
        })),
    )
    .await;
    assert_eq!(status, 200, "install {name} failed: {body}");
    assert_eq!(body["status"], "active", "{body}");
    let slug = body["slug"].as_str().unwrap().to_string();
    (body["id"].as_str().unwrap().to_string(), base, slug)
}

async fn set_setting(h: &Harness, plugin_id: &str, name: &str, value: Value) {
    let (status, body) = admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/settings/{}/{}", plugin_id, name),
        Some(json!({ "value": value })),
    )
    .await;
    assert_eq!(status, 200, "set {name} failed: {body}");
}

#[tokio::test]
async fn p21_mcp_unknown_admin_tool_did_you_mean() {
    let h = Harness::start();
    let response = mcp_tools_call(&h, "admin_plugins_lst", json!({})).await;
    let error = &response["error"];
    assert_eq!(error["code"], -32602, "{response}");
    let message = error["message"].as_str().expect("message");
    assert!(
        message.contains(&"unknown tool: admin_plugins_lst".to_string()),
        "{message}"
    );
    assert!(message.contains("did you mean"), "{message}");
    assert!(message.contains("admin_plugins_list"), "{message}");
    let candidates: Vec<&str> = error["data"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(candidates.contains(&"admin_plugins_list"), "{candidates:?}");
    assert!(candidates.len() <= 5, "{candidates:?}");

    // A far-off name still carries the admin candidates closest to it, or none.
    let response = mcp_tools_call(&h, "admin_zzzzzzzzzzzzzzzzzzzz", json!({})).await;
    assert_eq!(response["error"]["code"], -32602, "{response}");
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown tool"),
        "{response}"
    );
}

#[tokio::test]
async fn p21_mcp_tool_trap_and_invalid_opaque_envelope() {
    let h = Harness::start();
    let (plugin_id, base, _slug) = install_plugin(&h, "mcpfail", "mcpfail").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let echo = naming::mcp_name("local:mcpfail", "echo");

    // Invalid opaque module envelope (upstream body forwarded verbatim) → chain_exhausted.
    support::script_surface("mcpfail", "tool", "not a json envelope");
    let response = mcp_tools_call(&h, &echo, json!({"message": "ping"})).await;
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    let error: Value = serde_json::from_str(text).expect("structured error text");
    assert_eq!(error["error"]["code"], "chain_exhausted", "{response}");
    let _ = &base;

    // Provider pass-through error over MCP carries `details.provider` (D203).
    set_setting(&h, &plugin_id, "behavior", json!("error")).await;
    let response = mcp_tools_call(&h, &echo, json!({"message": "ping"})).await;
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    let error: Value = serde_json::from_str(text).expect("structured error text");
    assert_eq!(error["error"]["code"], "upstream_error", "{response}");
    assert_eq!(
        error["error"]["details"]["provider"], plugin_id,
        "{response}"
    );

    // Module trap over MCP → wasm_trap.
    set_setting(&h, &plugin_id, "behavior", json!("trap")).await;
    let response = mcp_tools_call(&h, &echo, json!({"message": "ping"})).await;
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    let error: Value = serde_json::from_str(text).expect("structured error text");
    assert_eq!(error["error"]["code"], "wasm_trap", "{response}");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("wasm trap"),
        "{response}"
    );
}

#[tokio::test]
async fn p21_mcp_blob_resource_content_block() {
    let h = Harness::start();
    let (plugin_id, _base, _slug) = install_plugin(&h, "mcpblob", "mcpblob").await;
    set_setting(&h, &plugin_id, "api_key", json!("k")).await;
    let echo = naming::mcp_name("local:mcpblob", "echo");
    support::script_surface(
        "mcpblob",
        "tool",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [
                {"type": "resource", "uri": "file:///blob.bin", "mimeType": "application/octet-stream", "blob": "aGk="},
                {"type": "resource", "uri": "file:///text.txt", "text": "hello"},
                {"type": "text", "text": "plain"}
            ],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
    let response = mcp_tools_call(&h, &echo, json!({"message": "ping"})).await;
    assert_eq!(response["result"]["isError"], json!(false), "{response}");
    let content = response["result"]["content"].as_array().expect("content");
    assert_eq!(content.len(), 3, "{response}");
    assert_eq!(
        content[0]["resource"],
        json!({"uri": "file:///blob.bin", "mimeType": "application/octet-stream", "blob": "aGk="}),
        "{response}"
    );
    assert_eq!(
        content[1]["resource"],
        json!({"uri": "file:///text.txt", "text": "hello"}),
        "{response}"
    );
    assert_eq!(content[2], json!({"type": "text", "text": "plain"}));
}

#[tokio::test]
async fn p21_mcp_lazy_refresh_timeout_returns_error_result() {
    // refresh_min_interval_ms = 0 triggers a lazy refresh on a miss; total_ms = 1 expires
    // during it → CallToolResult error naming the deadline (not a bare -32602).
    let h =
        Harness::start_with("[limits]\nrefresh_min_interval_ms = 0\n[timeouts]\ntotal_ms = 1\n");
    let (_plugin_id, _base, _slug) = install_plugin(&h, "mcplazy", "mcplazy").await;
    let unknown = naming::mcp_name("local:mcplazy", "missing");
    let response = mcp_tools_call(&h, &unknown, json!({})).await;
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    let error: Value = serde_json::from_str(text).expect("structured error text");
    assert_eq!(error["error"]["code"], "timeout", "{response}");
    assert_eq!(
        error["error"]["details"]["deadline"], "total_ms",
        "{response}"
    );
}
