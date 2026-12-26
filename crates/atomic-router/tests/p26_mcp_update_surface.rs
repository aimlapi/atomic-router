//! P26 MCP update surfacing (D247, data-shapes §7): the static `instructions` sentence,
//! the `update` object on `search_tool` and `admin_connect_info` only when an update is
//! known, `_meta["io.atomic-router/update"]` on every successful `tools/call` result
//! (never on error results), and the MCP update admin ops parity with REST.

mod harness;
mod support;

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

async fn mcp_rpc(h: &Harness, method: &str, mut params: Value) -> (u16, Value) {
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
    if method == "tools/call"
        && let Some(name) = params.get("name").and_then(Value::as_str)
    {
        request = request.header("Mcp-Name", name);
    }
    let response = request.send().await.expect("mcp request");
    let status = response.status().as_u16();
    let text = response.text().await.expect("mcp body");
    (status, parse_jsonrpc(&text))
}

async fn mcp_call(h: &Harness, name: &str, arguments: Value) -> Value {
    let (status, body) = mcp_rpc(
        h,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body
}

fn content_json(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("content text");
    serde_json::from_str(text).expect("content JSON")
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

fn update_meta(response: &Value) -> Option<&Value> {
    response["result"]
        .get("_meta")
        .and_then(|meta| meta.get("io.atomic-router/update"))
}

fn update_section() -> String {
    let pubkey = support::TEST_UPDATE_PUBKEY.replace('\n', "\\n");
    format!(
        "[update]\nenabled = true\ncheck_interval_s = 0\nchannel = \"stable\"\nupdate_plugins = false\nminisign_pubkey = \"{pubkey}\"\n"
    )
}

#[tokio::test]
async fn p26_instructions_carry_the_static_update_sentence() {
    let h = Harness::start();
    let response = reqwest::Client::new()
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
        .expect("initialize");
    assert_eq!(response.status().as_u16(), 200);
    let init = parse_jsonrpc(&response.text().await.unwrap());
    let instructions = init["result"]["instructions"]
        .as_str()
        .expect("instructions");
    assert!(
        instructions.contains(
            "Call `admin_update_info` to check for a newer router release. If a tool result includes `update.available=true`, offer the user to apply it from the Admin UI (or `admin_update_apply`)."
        ),
        "instructions: {instructions}"
    );
    // The sentence is static: no volatile version/update state in instructions.
    assert!(!instructions.contains("9.9.9"), "{instructions}");
}

#[tokio::test]
async fn p26_update_surface_is_absent_when_up_to_date() {
    let h = Harness::start();
    let search = mcp_call(&h, "search_tool", json!({ "query": "image" })).await;
    assert_eq!(search["result"]["isError"], false, "{search}");
    let search_json = content_json(&search);
    assert!(
        search_json.get("update").is_none(),
        "no update field when up to date: {search_json}"
    );
    assert!(
        update_meta(&search).is_none(),
        "no update _meta when up to date: {search}"
    );

    let (status, connect) = admin_request(&h, reqwest::Method::GET, "/connect", None).await;
    assert_eq!(status, 200, "{connect}");
    assert!(
        connect.get("update").is_none(),
        "no update field on connect info when up to date: {connect}"
    );
    let connect_mcp = mcp_call(&h, "admin_connect_info", json!({})).await;
    let connect_mcp_json = content_json(&connect_mcp);
    assert!(connect_mcp_json.get("update").is_none());
    assert!(update_meta(&connect_mcp).is_none());

    // A successful admin tools/call (aliases list) carries no update _meta.
    let aliases = mcp_call(&h, "admin_aliases_list", json!({})).await;
    assert_eq!(aliases["result"]["isError"], false, "{aliases}");
    assert!(update_meta(&aliases).is_none(), "{aliases}");

    // An error result never carries update _meta either.
    let error = mcp_call(
        &h,
        "admin_plugins_get",
        json!({ "plugin_id": "local:missing" }),
    )
    .await;
    assert_eq!(error["result"]["isError"], true, "{error}");
    assert!(update_meta(&error).is_none(), "{error}");
}

#[tokio::test]
async fn p26_update_surface_present_when_staged_and_cleared_after_ignore() {
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())];
    let h = Harness::start_with_env(&update_section(), &envs);

    // No update yet: absent.
    let before = mcp_call(&h, "search_tool", json!({ "query": "image" })).await;
    assert!(content_json(&before).get("update").is_none());

    // Check stages the signed 9.9.9 fixture.
    let (status, checked) =
        admin_request(&h, reqwest::Method::POST, "/update/check", Some(json!({}))).await;
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["status"], "staged", "{checked}");

    let expected_update = json!({
        "available": true,
        "current_version": env!("CARGO_PKG_VERSION"),
        "version": "9.9.9",
        "staged": true,
        "release_url": format!("{base}/aimlapi/atomic-router/releases/tag/v9.9.9"),
        "admin_url": format!("http://{}/api/v1/admin", h.admin_addr),
    });
    let expected_meta = json!({
        "available": true,
        "version": "9.9.9",
        "staged": true,
    });

    // search_tool JSON text gains the update object and its successful result carries _meta.
    let search = mcp_call(&h, "search_tool", json!({ "query": "image" })).await;
    assert_eq!(search["result"]["isError"], false, "{search}");
    let search_json = content_json(&search);
    assert_eq!(search_json["update"], expected_update, "{search_json}");
    assert_eq!(update_meta(&search), Some(&expected_meta), "{search}");

    // admin_connect_info (REST + MCP) gains the same update object.
    let (status, connect) = admin_request(&h, reqwest::Method::GET, "/connect", None).await;
    assert_eq!(status, 200, "{connect}");
    assert_eq!(connect["update"], expected_update, "{connect}");
    let connect_mcp = mcp_call(&h, "admin_connect_info", json!({})).await;
    assert_eq!(content_json(&connect_mcp)["update"], expected_update);
    assert_eq!(update_meta(&connect_mcp), Some(&expected_meta));

    // admin_update_info via MCP: content equals REST, result carries _meta.
    let (status, rest_info) = admin_request(&h, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200, "{rest_info}");
    let info = mcp_call(&h, "admin_update_info", json!({})).await;
    assert_eq!(info["result"]["isError"], false, "{info}");
    assert_eq!(content_json(&info), rest_info);
    assert_eq!(update_meta(&info), Some(&expected_meta), "{info}");

    // Any other successful tool result carries the same _meta (only known tools).
    let aliases = mcp_call(&h, "admin_aliases_list", json!({})).await;
    assert_eq!(update_meta(&aliases), Some(&expected_meta), "{aliases}");

    // Error results never carry the update _meta.
    let error = mcp_call(
        &h,
        "admin_plugins_get",
        json!({ "plugin_id": "local:missing" }),
    )
    .await;
    assert_eq!(error["result"]["isError"], true, "{error}");
    assert!(update_meta(&error).is_none(), "{error}");

    // MCP admin_update_ignore clears the update; the ignore result itself has no meta and
    // subsequent results lose the update object / _meta.
    let ignored = mcp_call(&h, "admin_update_ignore", json!({ "version": "9.9.9" })).await;
    assert_eq!(ignored["result"]["isError"], false, "{ignored}");
    let ignored_json = content_json(&ignored);
    assert_eq!(ignored_json["ignored_version"], "9.9.9", "{ignored_json}");
    assert_eq!(ignored_json["status"], "idle", "{ignored_json}");
    assert!(update_meta(&ignored).is_none(), "{ignored}");

    let after = mcp_call(&h, "search_tool", json!({ "query": "image" })).await;
    assert!(content_json(&after).get("update").is_none(), "{after}");
    assert!(update_meta(&after).is_none(), "{after}");
    let (status, connect) = admin_request(&h, reqwest::Method::GET, "/connect", None).await;
    assert_eq!(status, 200);
    assert!(connect.get("update").is_none(), "{connect}");

    // MCP ignore with a bad version is an error result with details.field = version.
    let bad = mcp_call(&h, "admin_update_ignore", json!({ "version": "nope" })).await;
    assert_eq!(bad["result"]["isError"], true, "{bad}");
    let bad_json = content_json(&bad);
    assert_eq!(bad_json["error"]["code"], "invalid_request", "{bad_json}");
    assert_eq!(
        bad_json["error"]["details"]["field"], "version",
        "{bad_json}"
    );
}

#[tokio::test]
async fn p26_mcp_update_check_and_apply_parity() {
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())];
    let h = Harness::start_with_env(&update_section(), &envs);

    // Nothing staged: MCP admin_update_apply is a conflict with details.reason.
    let apply = mcp_call(&h, "admin_update_apply", json!({})).await;
    assert_eq!(apply["result"]["isError"], true, "{apply}");
    let err = content_json(&apply);
    assert_eq!(err["error"]["code"], "conflict", "{err}");
    assert_eq!(
        err["error"]["details"]["reason"], "update_not_staged",
        "{err}"
    );

    // MCP admin_update_check stages 9.9.9 and matches the REST GET /update state.
    let checked = mcp_call(&h, "admin_update_check", json!({})).await;
    assert_eq!(checked["result"]["isError"], false, "{checked}");
    let mcp_checked = content_json(&checked);
    assert_eq!(mcp_checked["status"], "staged", "{mcp_checked}");
    assert_eq!(mcp_checked["latest"]["version"], "9.9.9", "{mcp_checked}");
    let (status, rest_info) = admin_request(&h, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200, "{rest_info}");
    assert_eq!(mcp_checked, rest_info);
    assert_eq!(
        update_meta(&checked),
        Some(&json!({"available": true, "version": "9.9.9", "staged": true}))
    );
}
