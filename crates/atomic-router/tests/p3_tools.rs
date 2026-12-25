//! P3 named tests (spec/implementation-plan.md "Test plan — named cases") plus coverage
//! extras for the three chat formats and the tool-resolution loop.

mod harness;
mod support;

use std::time::{Duration, Instant};

use atomic_router_shared::surface::WireFormat;
use atomic_router_translation::{
    ChatStreamEncoder, Extensions, decode_chat_request, encode_chat_response,
};
use harness::Harness;
use serde_json::{Value, json};

const API_KEY: &str = "test-key";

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

/// Copies the test-plugin wasm to a per-test stem and installs it (`local:<name>`).
async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> (String, String) {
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
    (body["id"].as_str().unwrap().to_string(), base)
}

async fn set_setting(h: &Harness, plugin_id: &str, name: &str, value: Value) {
    let (status, body) = admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/settings/{}/{}", pid(plugin_id), name),
        Some(json!({ "value": value })),
    )
    .await;
    assert_eq!(status, 200, "set {name} failed: {body}");
}

async fn configure_plugin(h: &Harness, plugin_id: &str, behavior: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
    set_setting(h, plugin_id, "behavior", json!(behavior)).await;
}

async fn configure_ok(h: &Harness, plugin_id: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
}

fn mcp_name(stem: &str, tool: &str) -> String {
    format!("local_{stem}__{tool}")
}

fn chat_body(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": "hi"}],
        "stream": stream,
    })
}

fn db(h: &Harness) -> rusqlite::Connection {
    rusqlite::Connection::open(&h.database_path).expect("open db")
}

fn query_json(conn: &rusqlite::Connection, sql: &str) -> Vec<serde_json::Map<String, Value>> {
    let mut stmt = conn.prepare(sql).unwrap();
    let names: Vec<String> = stmt.column_names().map(str::to_string).collect();
    let rows = stmt
        .query_map([], |row| {
            let mut map = serde_json::Map::new();
            for (index, name) in names.iter().enumerate() {
                let value = match row.get_ref(index)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(number) => json!(number),
                    rusqlite::types::ValueRef::Real(number) => json!(number),
                    rusqlite::types::ValueRef::Text(text) => {
                        json!(String::from_utf8_lossy(text))
                    }
                    rusqlite::types::ValueRef::Blob(_) => Value::Null,
                };
                map.insert(name.clone(), value);
            }
            Ok(map)
        })
        .unwrap();
    rows.map(|row| row.unwrap()).collect()
}

async fn wait_for_request(h: &Harness, id: &str) -> (Value, Vec<Value>) {
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let conn = db(h);
        let requests = query_json(&conn, &format!("SELECT * FROM requests WHERE id = '{id}'"));
        if let Some(request) = requests.into_iter().next() {
            let attempts = query_json(
                &conn,
                &format!(
                    "SELECT * FROM request_attempts WHERE request_id = '{id}' ORDER BY attempt_index ASC"
                ),
            );
            return (
                Value::Object(request),
                attempts.into_iter().map(Value::Object).collect(),
            );
        }
        if Instant::now() >= deadline {
            panic!("request record {id} was not written in time");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn request_count(h: &Harness) -> i64 {
    db(h)
        .query_row("SELECT count(*) FROM requests", [], |row| row.get(0))
        .unwrap()
}

fn approx(actual: &Value, expected: f64) {
    let value = actual.as_f64().unwrap_or(f64::NAN);
    assert!(
        (value - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

/// Parses SSE frames (`data: <json>` lines; `event:` lines ignored, `[DONE]` recorded).
fn sse_events(text: &str) -> (Vec<Value>, bool) {
    let mut events = Vec::new();
    let mut done = false;
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("data:") else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.trim() == "[DONE]" {
            done = true;
        } else if !rest.is_empty() {
            events.push(serde_json::from_str::<Value>(rest).expect("sse payload is JSON"));
        }
    }
    (events, done)
}

fn header_str(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn chat_stream(events: &[Value]) -> String {
    let mut out = String::new();
    for event in events {
        out.push_str(&event.to_string());
        out.push('\n');
    }
    out
}

fn tool_call_events(id: &str, name: &str, arguments: &str) -> Vec<Value> {
    vec![
        json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_start",
               "index": 0, "id": id, "name": name}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_delta",
               "index": 0, "arguments_delta": arguments}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "finish", "reason": "tool_calls"}),
    ]
}

fn recorded_tool_result(payload: &Value) -> Option<&Value> {
    payload["messages"].as_array()?.iter().find_map(|message| {
        if message["role"] == "tool" {
            message["content"].as_array()?.first()
        } else {
            None
        }
    })
}

// ---------------------------------------------------------------------------------------
// Named P3 tests
// ---------------------------------------------------------------------------------------

#[test]
fn p3_golden_chat_formats() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../conformance/fixtures");
    for (dir_name, wire_format) in [
        ("openai_chat", WireFormat::OpenaiChat),
        ("openai_responses", WireFormat::OpenaiResponses),
        ("anthropic_messages", WireFormat::AnthropicMessages),
    ] {
        let dir = root.join(dir_name);
        let read = |name: &str| -> Value {
            let path = dir.join(name);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            serde_json::from_str(&text).expect("fixture is JSON")
        };

        let request = read("request_tool_call.json");
        let decoded = decode_chat_request(wire_format, &request["client_request"])
            .unwrap_or_else(|error| panic!("{dir_name} request decode: {error}"));
        assert_eq!(
            decoded.normalized, request["normalized_request"],
            "{dir_name} normalized request"
        );

        let response = read("response_tool_call.json");
        let client = encode_chat_response(
            wire_format,
            "test-chat",
            &response["provider_response"],
            &Extensions::new(),
        )
        .unwrap_or_else(|error| panic!("{dir_name} response encode: {error}"));
        assert_eq!(
            client, response["client_response"],
            "{dir_name} client response"
        );

        for case in ["stream_text_and_tool_delta.json", "stream_error.json"] {
            let stream = read(case);
            let events = stream["provider_events"].as_array().expect("events array");
            let mut encoder = ChatStreamEncoder::new(wire_format, "test-chat", Extensions::new());
            let mut bytes = Vec::new();
            for event in events {
                bytes.extend(encoder.push(event));
            }
            assert!(
                encoder.is_finished(),
                "{dir_name} {case}: stream must finish"
            );
            assert_eq!(
                String::from_utf8(bytes).unwrap(),
                stream["client_sse"].as_str().unwrap(),
                "{dir_name} {case}"
            );
        }
    }
}

#[tokio::test]
async fn p3_extensions() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "ext", "ext1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    fn chat_ext_body(stream: bool) -> Value {
        json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi", "x_nested": {"drop": true}}],
            "stream": stream,
            "x_trace": "keep-me"
        })
    }
    fn responses_ext_body(stream: bool) -> Value {
        json!({
            "model": "test-chat",
            "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}],
                       "x_nested": {"drop": true}}],
            "stream": stream,
            "x_trace": "keep-me"
        })
    }
    fn anthropic_ext_body(stream: bool) -> Value {
        json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}],
                          "x_nested": {"drop": true}}],
            "stream": stream,
            "x_trace": "keep-me"
        })
    }
    type BodyBuilder = fn(bool) -> Value;
    let routes: [(&str, BodyBuilder); 3] = [
        ("/v1/chat/completions", chat_ext_body),
        ("/v1/responses", responses_ext_body),
        ("/v1/messages", anthropic_ext_body),
    ];

    let mut payloads_seen = 0usize;
    for &(path, body) in &routes {
        // Non-stream: the extension is re-emitted on the response object.
        let response = client
            .post(h.data_url(path))
            .json(&body(false))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let request_id = header_str(&response, "x-request-id").unwrap();
        let response_body: Value = response.json().await.unwrap();
        assert_eq!(
            response_body["x_trace"], "keep-me",
            "{path}: {response_body}"
        );
        assert!(
            response_body.get("x_nested").is_none(),
            "{path}: nested unknowns dropped: {response_body}"
        );
        assert!(!response_body.to_string().contains("x_nested"));
        let _ = wait_for_request(&h, &request_id).await;

        // Stream: the extension is repeated on every emitted chunk object.
        let response = client
            .post(h.data_url(path))
            .json(&body(true))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let request_id = header_str(&response, "x-request-id").unwrap();
        let text = response.text().await.unwrap();
        let (events, _) = sse_events(&text);
        assert!(!events.is_empty(), "{path} produced no SSE events: {text}");
        for event in &events {
            assert_eq!(event["x_trace"], "keep-me", "{path} chunk: {event}");
            assert!(event.get("x_nested").is_none());
            assert!(!event.to_string().contains("x_nested"));
        }
        let _ = wait_for_request(&h, &request_id).await;
        payloads_seen += 2;
    }

    // The normalized provider requests carry the top-level extension only.
    let payloads = support::recorded_payloads("ext1", "chat");
    assert_eq!(payloads.len(), payloads_seen);
    for payload in &payloads {
        assert_eq!(payload["extensions"], json!({"x_trace": "keep-me"}));
        assert!(!payload.to_string().contains("x_nested"));
    }

    // Mid-stream error frames also carry the extensions on every route.
    for &(path, body) in &routes {
        support::script_surface(
            "ext1",
            "chat",
            chat_stream(&[
                json!({"schema": "atomic-router.chat.event/v1", "type": "text_delta",
                       "text": "partial"}),
                json!({"schema": "atomic-router.chat.event/v1", "type": "finish",
                       "reason": "error",
                       "error": {"code": "upstream_error", "message": "stream error"}}),
            ]),
        );
        let response = client
            .post(h.data_url(path))
            .json(&body(true))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let request_id = header_str(&response, "x-request-id").unwrap();
        let text = response.text().await.unwrap();
        let (events, _) = sse_events(&text);
        let last = events.last().expect("error event");
        assert_eq!(last["x_trace"], "keep-me", "{path} error frame: {last}");
        match path {
            "/v1/chat/completions" => {
                assert_eq!(last["error"]["code"], "upstream_error");
            }
            "/v1/responses" => {
                assert_eq!(last["type"], "error");
                assert_eq!(last["code"], "upstream_error");
            }
            _ => {
                assert_eq!(last["type"], "error");
                assert_eq!(last["error"]["message"], "stream error");
            }
        }
        let (request, attempts) = wait_for_request(&h, &request_id).await;
        assert_eq!(request["status"], "error");
        assert_eq!(attempts.len(), 1);
    }
}

#[tokio::test]
async fn p3_catalog_tools_merged() {
    // Explicit `all`: the default `[tools] merge` is `matching` since D147.
    let h = Harness::start_with("[tools]\nmerge = \"all\"\n");
    let (plugin_id, _) = install_plugin(&h, "merge", "merge1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();
    let echo = mcp_name("merge", "echo");
    let image = mcp_name("merge", "image");

    // Client `tools: []` → upstream sees the catalog entries in mcp_name order.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let payloads = support::recorded_payloads("merge1", "chat");
    assert_eq!(payloads.len(), 1);
    let tools = payloads[0]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec![echo.as_str(), image.as_str()]);
    assert_eq!(tools[0]["description"], "Echo the arguments back");
    assert_eq!(tools[0]["parameters"], json!({"type": "object"}));
    assert_eq!(tools[1]["description"], "Generate an image");

    // A client-declared same-name tool is never replaced; remaining catalog entries merge.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [{
                "type": "function",
                "function": {
                    "name": echo,
                    "description": "client echo",
                    "parameters": {"type": "object", "properties": {"x": {"type": "string"}}}
                }
            }],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let payloads = support::recorded_payloads("merge1", "chat");
    assert_eq!(payloads.len(), 2);
    let tools = payloads[1]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec![echo.as_str(), image.as_str()]);
    assert_eq!(tools[0]["description"], "client echo");
    assert_eq!(
        tools[0]["parameters"]["properties"]["x"],
        json!({"type": "string"})
    );

    // The merge is wire-format independent: Anthropic Messages sees the same tools.
    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let payloads = support::recorded_payloads("merge1", "chat");
    assert_eq!(payloads.len(), 3);
    let tools = payloads[2]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec![echo.as_str(), image.as_str()]);
}

#[tokio::test]
async fn p3_tool_loop_two_rounds() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "loop2", "tl2").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("loop2", "echo");
    support::script_surface(
        "tl2",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, r#"{"text":"hi"}"#)),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    assert!(
        events
            .iter()
            .all(|event| event["choices"][0]["delta"].get("tool_calls").is_none()),
        "resolved tool-call events are suppressed: {text}"
    );
    let last = events.last().expect("terminal chunk");
    assert_eq!(last["choices"][0]["finish_reason"], "stop");

    // Two model rounds: the second conversation carries the assistant call + tool result.
    let payloads = support::recorded_payloads("tl2", "chat");
    assert_eq!(payloads.len(), 2);
    let messages = payloads[1]["messages"].as_array().unwrap();
    let assistant = messages
        .iter()
        .find(|message| message["role"] == "assistant")
        .expect("assistant message appended");
    let call = assistant["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["type"] == "tool_call")
        .expect("tool_call block");
    assert_eq!(call["id"], "call_1");
    assert_eq!(call["name"], echo);
    assert_eq!(call["arguments"], "{\"text\":\"hi\"}");
    let result = recorded_tool_result(&payloads[1]).expect("tool result message");
    assert_eq!(result["type"], "tool_result");
    assert_eq!(result["tool_call_id"], "call_1");
    assert_eq!(result["is_error"], false);
    assert_eq!(result["content"], json!([{"type": "text", "text": "ok"}]));

    // Tool attempt: surface = tool, entry = manifest.name, full opaque envelope.
    let tool_payloads = support::recorded_payloads("tl2", "tool");
    assert_eq!(tool_payloads.len(), 1);
    assert_eq!(
        tool_payloads[0],
        json!({
            "schema": "atomic-router.opaque.request/v1",
            "arguments": {"text": "hi"}
        })
    );

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(request["attempts"], 3);
    assert_eq!(request["tokens_in"], 1);
    assert_eq!(request["tokens_out"], 1);
    approx(&request["cost_usd"], 0.013);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["status"], "ok");
    assert_eq!(attempts[0]["provider_model"], "test-chat");
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["plugin_id"], plugin_id.as_str());
    assert!(attempts[1]["provider_model"].is_null());
    assert_eq!(attempts[1]["entry"], "echo");
    assert_eq!(attempts[1]["status"], "ok");
    assert_eq!(attempts[1]["tokens_in"], 0);
    approx(&attempts[1]["cost_usd"], 0.01);
    let usage: Value = serde_json::from_str(attempts[1]["usage"].as_str().unwrap()).unwrap();
    assert_eq!(usage, json!({"measures": {"calls": 1.0}}));
    assert_eq!(attempts[2]["kind"], "model");
    assert_eq!(attempts[2]["status"], "ok");
    assert_eq!(attempts[2]["tokens_in"], 1);
    approx(&attempts[2]["cost_usd"], 0.003);
}

#[tokio::test]
async fn p3_tool_loop_client_shadow() {
    // Explicit `all`: the default `[tools] merge` is `matching` since D147.
    let h = Harness::start_with("[tools]\nmerge = \"all\"\n");
    let (plugin_id, _) = install_plugin(&h, "shadow", "shadow1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("shadow", "echo");
    support::script_surface(
        "shadow1",
        "chat",
        chat_stream(&tool_call_events("call_shadow", &echo, "{}")),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [{
                "type": "function",
                "function": {
                    "name": echo,
                    "description": "client echo",
                    "parameters": {"type": "object", "properties": {"x": {"type": "string"}}}
                }
            }],
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    let call = events
        .iter()
        .find_map(|event| {
            event["choices"][0]["delta"]["tool_calls"]
                .as_array()
                .and_then(|calls| calls.first().cloned())
        })
        .expect("tool call forwarded to the client");
    assert_eq!(call["function"]["name"], echo);
    assert_eq!(
        events.last().unwrap()["choices"][0]["finish_reason"],
        "tool_calls"
    );

    // Client-declared tool unchanged; catalog image merged; no tool run.
    let payloads = support::recorded_payloads("shadow1", "chat");
    assert_eq!(payloads.len(), 1);
    let tools = payloads[0]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], echo);
    assert_eq!(tools[0]["description"], "client echo");
    assert_eq!(tools[1]["name"], mcp_name("shadow", "image"));
    assert!(support::recorded_payloads("shadow1", "tool").is_empty());

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 0);
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["status"], "ok");
}

#[tokio::test]
async fn p3_tool_loop_limit_five() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "limit5", "tl5").await;
    let echo = mcp_name("limit5", "echo");
    configure_plugin(&h, &plugin_id, "tool_call").await;
    set_setting(&h, &plugin_id, "tool_name", json!(echo)).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    let call = events
        .iter()
        .find_map(|event| {
            event["choices"][0]["delta"]["tool_calls"]
                .as_array()
                .and_then(|calls| calls.first().cloned())
        })
        .expect("6th round tool call forwarded to the client");
    assert_eq!(call["function"]["name"], echo);
    assert_eq!(
        events.last().unwrap()["choices"][0]["finish_reason"],
        "tool_calls"
    );

    let tool_payloads = support::recorded_payloads("tl5", "tool");
    assert_eq!(tool_payloads.len(), 5);
    for payload in &tool_payloads {
        assert_eq!(payload["schema"], "atomic-router.opaque.request/v1");
        assert_eq!(payload["arguments"], json!({}));
    }

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 5);
    assert_eq!(request["attempts"], 11);
    assert_eq!(attempts.len(), 11);
    for (index, attempt) in attempts.iter().enumerate() {
        let expected = if index % 2 == 0 { "model" } else { "tool" };
        assert_eq!(attempt["kind"], expected, "attempt {index}");
        assert_eq!(attempt["status"], "ok", "attempt {index}");
    }
    approx(&request["cost_usd"], 0.05);
}

#[tokio::test]
async fn p3_tool_error_result() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "terr", "terr1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("terr", "echo");
    support::script_surface(
        "terr1",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, "{}")),
    );
    support::script_surface(
        "terr1",
        "tool",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": "tool failed"}],
            "is_error": true,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");

    let payloads = support::recorded_payloads("terr1", "chat");
    assert_eq!(payloads.len(), 2);
    let result = recorded_tool_result(&payloads[1]).expect("tool result message");
    assert_eq!(result["tool_call_id"], "call_1");
    assert_eq!(result["is_error"], true);
    assert_eq!(
        result["content"],
        json!([{"type": "text", "text": "tool failed"}])
    );

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["status"], "ok");
    assert_eq!(attempts[1]["entry"], "echo");
    approx(&request["cost_usd"], 0.013);
}

#[tokio::test]
async fn p3_media_entry_uses_media_ms() {
    // media_ms = 100ms, tool_run_ms = 5s: a slow /media upstream must time out by media_ms.
    let h = Harness::start_with("[timeouts]\nmedia_ms = 100\ntool_run_ms = 5000\n");
    let (plugin_id, _) = install_plugin(&h, "med", "med1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let image = mcp_name("med", "image");
    support::script_surface(
        "med1",
        "chat",
        chat_stream(&tool_call_events(
            "call_media",
            &image,
            r#"{"prompt":"cat"}"#,
        )),
    );
    support::set_surface_delay("med1", "media", Duration::from_millis(3000));

    let started = Instant::now();
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    assert!(started.elapsed() < harness::ready_timeout());
    let (events, done) = sse_events(&text);
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");

    // The media entry was addressed on surface = media with the full opaque envelope.
    let media_payloads = support::recorded_payloads("med1", "media");
    assert_eq!(media_payloads.len(), 1);
    assert_eq!(
        media_payloads[0],
        json!({
            "schema": "atomic-router.opaque.request/v1",
            "arguments": {"prompt": "cat"}
        })
    );
    assert!(support::recorded_payloads("med1", "tool").is_empty());

    let payloads = support::recorded_payloads("med1", "chat");
    assert_eq!(payloads.len(), 2);
    let result = recorded_tool_result(&payloads[1]).expect("tool result message");
    assert_eq!(result["is_error"], true);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"code\":\"timeout\""), "{text}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[1]["kind"], "media");
    assert_eq!(attempts[1]["plugin_id"], plugin_id.as_str());
    assert_eq!(attempts[1]["entry"], "image");
    assert_eq!(attempts[1]["status"], "timeout");
    assert_eq!(attempts[1]["error_code"], "timeout");
}

// ---------------------------------------------------------------------------------------
// Coverage extras
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p3_extra_formats_routes() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "fmt", "fmt1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    // OpenAI Responses non-stream.
    let response = client
        .post(h.data_url("/v1/responses"))
        .json(&json!({"model": "test-chat", "input": "hi", "stream": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["object"], "response");
    assert_eq!(body["status"], "completed");
    assert!(body.to_string().contains("hello"), "{body}");
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["wire_format"], "openai_responses");
    assert_eq!(request["status"], "ok");

    // Anthropic Messages non-stream.
    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["type"], "message");
    assert_eq!(body["content"][0]["type"], "text");
    assert_eq!(body["content"][0]["text"], "hello");
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["wire_format"], "anthropic_messages");
    assert_eq!(request["status"], "ok");

    // Anthropic route errors use the Anthropic envelope.
    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert!(header_str(&response, "x-request-id").is_some());
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "invalid_request_error");
    assert!(body["error"]["message"].is_string());

    // Anthropic stream: message_start first, message_stop last, text deltas intact.
    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done, "Anthropic stream has no [DONE]");
    assert_eq!(events.first().unwrap()["type"], "message_start");
    assert_eq!(events.last().unwrap()["type"], "message_stop");
    let deltas: String = events
        .iter()
        .filter_map(|event| event["delta"]["text"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    assert!(text.contains("event: message_start\n"));

    // Responses stream: response.created first, response.completed last.
    let response = client
        .post(h.data_url("/v1/responses"))
        .json(&json!({"model": "test-chat", "input": "hi", "stream": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done, "Responses stream has no [DONE]");
    assert_eq!(events.first().unwrap()["type"], "response.created");
    assert_eq!(events.last().unwrap()["type"], "response.completed");
    let deltas: String = events
        .iter()
        .filter_map(|event| event["delta"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    assert!(text.contains("event: response.completed\n"));

    // The four successful requests wrote four records; the 400 wrote none.
    let deadline = Instant::now() + harness::ready_timeout();
    while request_count(&h) < 4 {
        assert!(Instant::now() < deadline, "valid requests wrote no records");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(request_count(&h), 4);
}

#[tokio::test]
async fn p3_extra_anthropic_tool_loop_non_stream() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "anth", "anth1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("anth", "echo");
    support::script_surface(
        "anth1",
        "chat",
        json!({
            "schema": "atomic-router.chat.response/v1",
            "message": {"role": "assistant", "content": [
                {"type": "tool_call", "id": "call_a", "name": echo,
                 "arguments": "{\"q\":\"x\"}"}
            ]},
            "finish_reason": "tool_calls",
            "usage": {"input_tokens": 2, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}}
        })
        .to_string(),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["type"], "message");
    assert_eq!(body["content"][0]["type"], "text");
    assert_eq!(body["content"][0]["text"], "hello");
    assert_eq!(body["usage"]["input_tokens"], 3);
    assert_eq!(body["usage"]["output_tokens"], 2);

    let payloads = support::recorded_payloads("anth1", "chat");
    assert_eq!(payloads.len(), 2);
    let result = recorded_tool_result(&payloads[1]).expect("tool result message");
    assert_eq!(result["tool_call_id"], "call_a");
    assert_eq!(result["is_error"], false);
    let tool_payloads = support::recorded_payloads("anth1", "tool");
    assert_eq!(tool_payloads.len(), 1);
    assert_eq!(tool_payloads[0]["arguments"], json!({"q": "x"}));

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(request["tokens_in"], 3);
    assert_eq!(request["tokens_out"], 2);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[2]["kind"], "model");
}

#[tokio::test]
async fn p3_extra_tool_run_failure_result() {
    let h = Harness::start_with("[timeouts]\ntool_run_ms = 100\n");
    let (plugin_id, _) = install_plugin(&h, "failt", "failt1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("failt", "echo");
    support::script_surface(
        "failt1",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, "{}")),
    );
    support::set_surface_delay("failt1", "tool", Duration::from_millis(3000));

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");

    let payloads = support::recorded_payloads("failt1", "chat");
    assert_eq!(payloads.len(), 2);
    let result = recorded_tool_result(&payloads[1]).expect("tool result message");
    assert_eq!(result["is_error"], true);
    let error_text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(error_text).unwrap();
    assert_eq!(parsed["error"]["code"], "timeout");
    assert!(parsed["error"]["message"].is_string());

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["status"], "timeout");
    assert_eq!(attempts[1]["error_code"], "timeout");
}

#[tokio::test]
async fn p3_extra_failover_after_uncommitted_tool_round() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "faila", "fa3").await;
    configure_plugin(&h, &alpha, "ok").await;
    let (beta, _) = install_plugin(&h, "failb", "fb3").await;
    configure_plugin(&h, &beta, "ok").await;
    let echo = mcp_name("faila", "echo");
    // Round 1 of alpha: a resolved tool call with no text (uncommitted).
    support::script_surface(
        "fa3",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, "{}")),
    );
    // Round 2 of alpha: an invalid event line → pre-commit protocol failure → failover.
    support::script_surface("fa3", "chat", "not-json\n");

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    assert!(
        events.iter().all(|event| event.get("error").is_none()),
        "no error frame after successful failover: {text}"
    );

    assert_eq!(support::recorded_payloads("fa3", "chat").len(), 2);
    assert_eq!(support::recorded_payloads("fa3", "tool").len(), 1);
    assert_eq!(support::recorded_payloads("fb3", "chat").len(), 1);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(request["attempts"], 4);
    assert_eq!(attempts.len(), 4);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "ok");
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["entry"], "echo");
    assert_eq!(attempts[1]["status"], "ok");
    assert_eq!(attempts[2]["kind"], "model");
    assert_eq!(attempts[2]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[2]["status"], "error");
    assert_eq!(attempts[2]["error_code"], "chain_exhausted");
    assert_eq!(attempts[3]["kind"], "model");
    assert_eq!(attempts[3]["plugin_id"], beta.as_str());
    assert_eq!(attempts[3]["status"], "ok");
    approx(&request["cost_usd"], 0.013);
}

#[tokio::test]
async fn p3_extra_idle_ms_not_armed_during_tool_run() {
    let h = Harness::start_with("[timeouts]\nidle_ms = 100\n");
    let (plugin_id, _) = install_plugin(&h, "idle", "idle1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("idle", "echo");
    // Committed round: text delta (commits) plus a resolved tool call.
    let mut events = vec![json!({
        "schema": "atomic-router.chat.event/v1", "type": "text_delta", "text": "thinking"
    })];
    events.extend(tool_call_events("call_1", &echo, "{}"));
    support::script_surface("idle1", "chat", chat_stream(&events));
    support::set_surface_delay("idle1", "tool", Duration::from_millis(1000));

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    assert!(
        events.iter().all(|event| event.get("error").is_none()),
        "idle_ms must not fire during a tool run: {text}"
    );
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "thinkinghello");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts.iter().filter(|a| a["status"] == "ok").count(), 3);
}

#[tokio::test]
async fn p3_extra_precommit_disconnect_records_cancelled() {
    use tokio::io::AsyncWriteExt;

    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "disc", "disc1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("disc", "echo");
    // Tool-call-only round: the request is still uncommitted while the tool runs.
    support::script_surface(
        "disc1",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, "{}")),
    );
    support::set_surface_delay("disc1", "tool", Duration::from_millis(5000));

    let body = chat_body("test-chat", true).to_string();
    let request = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        h.data_addr,
        body.len(),
        body
    );
    let mut stream = tokio::net::TcpStream::connect(&h.data_addr)
        .await
        .expect("connect data listener");
    stream.write_all(request.as_bytes()).await.unwrap();
    // Drop the socket only once the in-flight tool call has reached the upstream, so
    // the disconnect lands during the delayed tool run on any runner speed.
    let deadline = Instant::now() + harness::ready_timeout();
    while support::recorded_payloads("disc1", "tool").is_empty() {
        assert!(
            Instant::now() < deadline,
            "tool call never reached the upstream"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    drop(stream);

    let deadline = Instant::now() + harness::ready_timeout();
    let cancelled = loop {
        let conn = db(&h);
        let requests = query_json(&conn, "SELECT * FROM requests ORDER BY started_at DESC");
        if let Some(found) = requests
            .into_iter()
            .find(|row| row["status"] == "cancelled")
        {
            break Value::Object(found);
        }
        if Instant::now() >= deadline {
            let all = query_json(&conn, "SELECT * FROM requests");
            panic!("no cancelled request record; rows: {all:?}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["http_status"], 499);
    assert_eq!(cancelled["error_code"], "cancelled");
    assert_eq!(cancelled["error_message"], "client disconnected");
    assert_eq!(cancelled["model"], "test-chat");
    assert_eq!(cancelled["wire_format"], "openai_chat");
    let conn = db(&h);
    let attempts = query_json(
        &conn,
        &format!(
            "SELECT * FROM request_attempts WHERE request_id = '{}' ORDER BY attempt_index ASC",
            cancelled["id"].as_str().unwrap()
        ),
    );
    assert_eq!(attempts.len(), 2, "completed + in-flight attempts");
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["status"], "ok");
    assert_eq!(attempts[1]["kind"], "tool");
    assert_eq!(attempts[1]["entry"], "echo");
    assert_eq!(attempts[1]["status"], "cancelled");
    assert_eq!(attempts[1]["error_code"], "cancelled");
}

#[tokio::test]
async fn p3_extra_usage_summed_across_rounds() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "usum", "usum1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("usum", "echo");
    support::script_surface(
        "usum1",
        "chat",
        chat_stream(&[
            json!({"schema": "atomic-router.chat.event/v1", "type": "text_delta",
                   "text": "checking "}),
            json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_start",
                   "index": 0, "id": "call_1", "name": echo}),
            json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_delta",
                   "index": 0, "arguments_delta": "{}"}),
            json!({"schema": "atomic-router.chat.event/v1", "type": "usage",
                   "input_tokens": 2, "output_tokens": 1, "cached_input_tokens": 0,
                   "measures": {}}),
            json!({"schema": "atomic-router.chat.event/v1", "type": "finish",
                   "reason": "tool_calls"}),
        ]),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "checking hello");

    // Exactly one usage-bearing chunk: the final finish chunk with the round sum.
    let usage_chunks: Vec<&Value> = events
        .iter()
        .filter(|event| !event["usage"].is_null())
        .collect();
    assert_eq!(usage_chunks.len(), 1, "{text}");
    let last = events.last().unwrap();
    assert_eq!(last["usage"]["prompt_tokens"], 3);
    assert_eq!(last["usage"]["completion_tokens"], 2);
    assert_eq!(last["usage"]["total_tokens"], 5);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(request["tokens_in"], 3);
    assert_eq!(request["tokens_out"], 2);
    approx(&request["cost_usd"], 0.017);
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0]["tokens_in"], 2);
    assert_eq!(attempts[0]["tokens_out"], 1);
    approx(&attempts[0]["cost_usd"], 0.004);
    approx(&attempts[1]["cost_usd"], 0.01);
    assert_eq!(attempts[2]["tokens_in"], 1);
    approx(&attempts[2]["cost_usd"], 0.003);
}

#[tokio::test]
async fn p3_extra_usage_kept_on_stream_failure() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "ufail", "ufail1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    support::script_surface(
        "ufail1",
        "chat",
        [
            json!({"schema": "atomic-router.chat.event/v1", "type": "text_delta",
                   "text": "partial"})
            .to_string(),
            json!({"schema": "atomic-router.chat.event/v1", "type": "usage",
                   "input_tokens": 2, "output_tokens": 1, "cached_input_tokens": 0,
                   "measures": {}})
            .to_string(),
            "not-json".to_string(),
        ]
        .join("\n")
            + "\n",
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done, "no [DONE] after a protocol error: {text}");
    let error_event = events.last().unwrap();
    assert_eq!(error_event["error"]["code"], "chain_exhausted");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["tokens_in"], 2);
    assert_eq!(request["tokens_out"], 1);
    approx(&request["cost_usd"], 0.004);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "chain_exhausted");
    assert_eq!(attempts[0]["tokens_in"], 2);
    assert_eq!(attempts[0]["tokens_out"], 1);
    approx(&attempts[0]["cost_usd"], 0.004);
}

#[tokio::test]
async fn p3_extra_forwarded_formats_tool_loop_stream() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "multi", "multi1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let echo = mcp_name("multi", "echo");
    let client = reqwest::Client::new();

    // Anthropic Messages streaming tool loop: one message_start, suppressed tool call,
    // final text and a single message_delta usage then message_stop.
    support::script_surface(
        "multi1",
        "chat",
        chat_stream(&tool_call_events("call_a", &echo, "{}")),
    );
    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done);
    assert_eq!(events.first().unwrap()["type"], "message_start");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "message_start")
            .count(),
        1
    );
    assert_eq!(events.last().unwrap()["type"], "message_stop");
    let mut saw_tool_use = false;
    let mut deltas = String::new();
    for event in &events {
        if event["type"] == "content_block_start" && event["content_block"]["type"] == "tool_use" {
            saw_tool_use = true;
        }
        if let Some(text) = event["delta"]["text"].as_str() {
            deltas.push_str(text);
        }
    }
    assert!(!saw_tool_use, "round-1 tool call is suppressed: {text}");
    assert_eq!(deltas, "hello");
    let deltas_events: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "message_delta")
        .collect();
    assert_eq!(deltas_events.len(), 1);
    assert_eq!(deltas_events[0]["usage"]["input_tokens"], 1);
    assert_eq!(deltas_events[0]["usage"]["output_tokens"], 1);
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["wire_format"], "anthropic_messages");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts.len(), 3);

    // OpenAI Responses streaming tool loop: one response.created, no function-call
    // events, final text and response.completed last.
    support::script_surface(
        "multi1",
        "chat",
        chat_stream(&tool_call_events("call_b", &echo, "{}")),
    );
    let response = client
        .post(h.data_url("/v1/responses"))
        .json(&json!({"model": "test-chat", "input": "hi", "stream": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done);
    assert_eq!(events.first().unwrap()["type"], "response.created");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "response.created")
            .count(),
        1
    );
    let last = events.last().unwrap();
    assert_eq!(last["type"], "response.completed");
    assert!(
        events
            .iter()
            .all(|event| event["type"] != "response.function_call_arguments.delta"),
        "round-1 tool call is suppressed: {text}"
    );
    let deltas: String = events
        .iter()
        .filter_map(|event| event["delta"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    assert_eq!(last["response"]["usage"]["input_tokens"], 1);
    assert_eq!(last["response"]["usage"]["output_tokens"], 1);
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["wire_format"], "openai_responses");
    assert_eq!(request["tool_rounds"], 1);
    assert_eq!(attempts.len(), 3);
}
