//! P2 named tests (spec/implementation-plan.md "Test plan — named cases") plus small
//! coverage extras for the chat vertical.

mod harness;
mod support;

use std::time::{Duration, Instant};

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

async fn admin_get_plugin(h: &Harness, plugin_id: &str) -> Value {
    let (status, body) = admin_request(
        h,
        reqwest::Method::GET,
        &format!("/plugins/{}", pid(plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body["plugin"].clone()
}

fn chat_body(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": "hi"}],
        "stream": stream,
    })
}

/// Extracts the `error` object from an in-protocol SSE error frame (D248): streaming
/// requests send headers immediately, so pre-content failures are HTTP 200 SSE errors.
fn sse_error(text: &str) -> Value {
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data: ") {
            let Ok(value) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if let Some(error) = value.get("error") {
                return error.clone();
            }
        }
    }
    panic!("no in-protocol error frame in {text:?}");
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

/// Parses OpenAI Chat SSE frames: `(json events, saw [DONE])`.
fn sse_events(text: &str) -> (Vec<Value>, bool) {
    let mut events = Vec::new();
    let mut done = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("data: ") {
            if rest.trim() == "[DONE]" {
                done = true;
            } else {
                events.push(serde_json::from_str::<Value>(rest).expect("sse payload is JSON"));
            }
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

#[tokio::test]
async fn p2_chat_stream_openai() {
    // Explicit `all` keeps this test about the normalized request; the default is
    // `matching` since D147.
    let h = Harness::start_with("[tools]\nmerge = \"all\"\n");
    let (plugin_id, _base) = install_plugin(&h, "stream", "stream1").await;
    configure_plugin(&h, &plugin_id, "ok").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id header");
    assert!(!request_id.is_empty());
    let content_type = header_str(&response, "content-type");
    let text = response.text().await.unwrap();
    assert_eq!(status, 200, "body: {text}");
    assert_eq!(content_type.as_deref(), Some("text/event-stream"));
    assert!(text.ends_with("data: [DONE]\n\n"), "SSE tail: {text}");
    let (events, done) = sse_events(&text);
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    let last = events.last().expect("terminal chunk");
    assert_eq!(last["choices"][0]["finish_reason"], "stop");
    for event in &events {
        assert_eq!(event["object"], "chat.completion.chunk");
        assert_eq!(event["model"], "test-chat");
    }

    // The provider module received the normalized chat request (with catalog tools merged).
    let payloads = support::recorded_payloads("stream1", "chat");
    assert_eq!(payloads.len(), 1);
    let sent = &payloads[0];
    assert_eq!(sent["schema"], "atomic-router.chat.request/v1");
    assert_eq!(sent["model"], "test-chat");
    assert_eq!(sent["stream"], true);
    // System-prompt injection is prepended before the client message (D129).
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(
        sent["messages"][0]["content"][0]["text"],
        atomic_router_config::schema::default_system_prompt_text(&format!(
            "http://{}/mcp",
            h.mcp_addr
        ))
    );
    assert_eq!(sent["messages"][1]["role"], "user");
    assert_eq!(sent["messages"][1]["content"][0]["text"], "hi");
    let tool_names: Vec<&str> = sent["tools"]
        .as_array()
        .expect("merged tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(tool_names.len(), 2);
    assert!(tool_names.iter().any(|name| name.ends_with("__echo")));
    assert!(tool_names.iter().any(|name| name.ends_with("__image")));

    // One request row and one attempt row with cost.
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["id"], request_id);
    assert_eq!(request["kind"], "chat");
    assert_eq!(request["wire_format"], "openai_chat");
    assert_eq!(request["model"], "test-chat");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["attempts"], 1);
    assert_eq!(request["tokens_in"], 1);
    assert_eq!(request["tokens_out"], 1);
    assert_eq!(request["cached_tokens_in"], 0);
    assert!(request["error_code"].is_null());
    approx(&request["cost_usd"], 0.003);
    assert_eq!(attempts.len(), 1);
    let attempt = &attempts[0];
    assert_eq!(attempt["attempt_index"], 0);
    assert_eq!(attempt["kind"], "model");
    assert_eq!(attempt["plugin_id"], plugin_id.as_str());
    assert_eq!(attempt["provider_model"], "test-chat");
    assert_eq!(attempt["status"], "ok");
    assert!(attempt["http_status"].is_null());
    assert_eq!(attempt["tokens_in"], 1);
    assert_eq!(attempt["tokens_out"], 1);
    approx(&attempt["cost_usd"], 0.003);
    let usage: Value = serde_json::from_str(attempt["usage"].as_str().unwrap()).unwrap();
    assert_eq!(usage, json!({"measures": {}}));
}

#[tokio::test]
async fn p2_failover_before_commit() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa").await;
    configure_plugin(&h, &alpha, "error").await;
    let (beta, _) = install_plugin(&h, "beta", "fb").await;
    configure_plugin(&h, &beta, "ok").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let (events, done) = sse_events(&response.text().await.unwrap());
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");

    // The failing first target never reached the upstream; the second did.
    assert!(support::recorded_payloads("fa", "chat").is_empty());
    assert_eq!(support::recorded_payloads("fb", "chat").len(), 1);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(request["tokens_in"], 1);
    assert_eq!(request["tokens_out"], 1);
    approx(&request["cost_usd"], 0.003);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["attempt_index"], 0);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["http_status"], 500);
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    assert_eq!(attempts[0]["error_message"], "upstream error");
    approx(&attempts[0]["cost_usd"], 0.0);
    assert_eq!(attempts[1]["attempt_index"], 1);
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    assert!(attempts[1]["http_status"].is_null());
    assert_eq!(attempts[1]["tokens_in"], 1);
    approx(&attempts[1]["cost_usd"], 0.003);
}

#[tokio::test]
async fn p2_post_commit_error() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "pca").await;
    configure_plugin(&h, &alpha, "stream_error").await;
    let (beta, _) = install_plugin(&h, "beta", "pcb").await;
    configure_plugin(&h, &beta, "ok").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    // Committed on the first delta: still 200, error is in-protocol.
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(!done, "no [DONE] after an in-protocol error: {text}");
    let first = &events[0];
    assert_eq!(first["choices"][0]["delta"]["content"], "partial");
    let error_event = events.last().unwrap();
    assert_eq!(error_event["error"]["code"], "upstream_error");
    assert_eq!(error_event["error"]["message"], "stream error");
    assert_eq!(error_event["error"]["type"], "upstream_error");

    // No failover after commit.
    assert!(support::recorded_payloads("pcb", "chat").is_empty());

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["attempts"], 1);
    assert_eq!(request["error_code"], "upstream_error");
    assert_eq!(request["error_message"], "stream error");
    approx(&request["cost_usd"], 0.0);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    assert_eq!(attempts[0]["error_message"], "stream error");
}

#[tokio::test]
async fn p2_attempt_timeout() {
    // Single target: attempt deadline (first_event_ms) → 504 timeout, last-failure-wins.
    let h = Harness::start_with("[timeouts]\nfirst_event_ms = 100\n");
    let (plugin, _) = install_plugin(&h, "slow", "to1").await;
    configure_plugin(&h, &plugin, "timeout").await;

    let started = Instant::now();
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < harness::ready_timeout(),
        "first_event_ms must preempt a spinning guest, took {elapsed:?}"
    );
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let body = sse_error(&text);
    assert_eq!(body["code"], "timeout");
    assert_eq!(body["type"], "timeout");
    assert!(
        body["message"].as_str().unwrap().contains("first_event_ms"),
        "{body}"
    );
    assert!(!text.contains("[DONE]"), "{text:?}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "timeout");
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[0]["error_code"], "timeout");
    assert!(attempts[0]["http_status"].is_null());

    // With a second target the timeout fails over before commit.
    let h = Harness::start_with("[timeouts]\nfirst_event_ms = 100\n");
    let (alpha, _) = install_plugin(&h, "alpha", "to2").await;
    configure_plugin(&h, &alpha, "timeout").await;
    let (beta, _) = install_plugin(&h, "beta", "to3").await;
    configure_plugin(&h, &beta, "ok").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let (events, done) = sse_events(&response.text().await.unwrap());
    assert!(done);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
}

#[tokio::test]
async fn p2_missing_setting() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "missing", "ms1").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let body = sse_error(&text);
    assert_eq!(body["code"], "configuration_error");
    assert_eq!(body["type"], "configuration_error");
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("api_key"), "{body}");
    assert!(message.contains(&plugin), "{body}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "configuration_error");
    let request_message = request["error_message"].as_str().unwrap();
    assert!(request_message.contains("api_key"));
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["http_status"], 400);
    assert_eq!(attempts[0]["error_code"], "configuration_error");
}

#[tokio::test]
async fn p2_unknown_model() {
    let h = Harness::start_with("[limits]\nrefresh_min_interval_ms = 0\n");
    let (plugin, _) = install_plugin(&h, "unknown", "um1").await;
    let described_at = admin_get_plugin(&h, &plugin).await["described_at"]
        .as_i64()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("no-such-model", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id on 404");
    assert!(uuid::Uuid::parse_str(&request_id).is_ok(), "{request_id}");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");
    assert_eq!(body["error"]["type"], "unknown_model");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no-such-model")
    );

    // One lazy refresh ran on the lookup miss and the lookup was retried once.
    let refreshed = admin_get_plugin(&h, &plugin).await["described_at"]
        .as_i64()
        .unwrap();
    assert!(
        refreshed > described_at,
        "lazy refresh must re-describe the stale plugin ({described_at} -> {refreshed})"
    );
    assert_eq!(request_count(&h), 0, "unknown model reaches no provider");

    // A lookup hit does not refresh.
    configure_plugin(&h, &plugin, "ok").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let after_hit = admin_get_plugin(&h, &plugin).await["described_at"]
        .as_i64()
        .unwrap();
    assert_eq!(after_hit, refreshed);
}

#[tokio::test]
async fn p2_total_deadline() {
    let h = Harness::start_with("[timeouts]\ntotal_ms = 150\n");
    let (plugin, _) = install_plugin(&h, "deadline", "td1").await;
    configure_plugin(&h, &plugin, "timeout").await;

    let started = Instant::now();
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < harness::ready_timeout(),
        "total_ms must preempt a spinning guest, took {elapsed:?}"
    );
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let body = sse_error(&text);
    assert_eq!(body["code"], "timeout");
    assert_eq!(body["type"], "timeout");
    assert!(
        body["message"].as_str().unwrap().contains("total_ms"),
        "{body}"
    );
    assert!(!text.contains("[DONE]"), "{text:?}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "timeout");
    assert_eq!(request["attempts"], 1);
    assert!(
        request["error_message"]
            .as_str()
            .unwrap()
            .contains("total_ms")
    );
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[0]["error_code"], "timeout");
}

#[tokio::test]
async fn p2_http_errors() {
    let h = Harness::start_with("[limits]\nbody_limit_bytes = 200\n");
    let client = reqwest::Client::new();

    struct ErrorResponse {
        status: u16,
        request_id: Option<String>,
        body: Value,
    }

    async fn read_error(response: reqwest::Response) -> ErrorResponse {
        let status = response.status().as_u16();
        let request_id = header_str(&response, "x-request-id");
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        ErrorResponse {
            status,
            request_id,
            body,
        }
    }

    fn assert_envelope(response: &ErrorResponse, status: u16, code: &str) {
        assert_eq!(response.status, status, "{}", response.body);
        assert!(response.request_id.is_some());
        assert_eq!(response.body["error"]["code"], code, "{}", response.body);
        assert_eq!(response.body["error"]["type"], code, "{}", response.body);
        assert!(response.body["error"]["param"].is_null());
        assert!(response.body["error"]["message"].is_string());
    }

    // 413 payload_too_large.
    let big = format!(
        "{{\"model\":\"test-chat\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        "x".repeat(300)
    );
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .header("content-type", "application/json")
        .body(big)
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 413, "payload_too_large");

    // 415 unsupported_media_type.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .header("content-type", "text/plain")
        .body(r#"{"model":"test-chat","messages":[]}"#)
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 415, "unsupported_media_type");

    // 405 method_not_allowed.
    let response = client
        .get(h.data_url("/v1/chat/completions"))
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 405, "method_not_allowed");
    let response = client
        .delete(h.data_url("/v1/models"))
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 405, "method_not_allowed");

    // 404 not_found.
    for path in ["/nope", "/v1/nope"] {
        let response = client.get(h.data_url(path)).send().await.unwrap();
        let response = read_error(response).await;
        assert_envelope(&response, 404, "not_found");
    }

    // 400 invalid_request: not JSON, missing model.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .header("content-type", "application/json")
        .body("not json")
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 400, "invalid_request");
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({"messages": []}))
        .send()
        .await
        .unwrap();
    let response = read_error(response).await;
    assert_envelope(&response, 400, "invalid_request");

    // Deterministic check that no rejected request wrote a record: a subsequent valid
    // request does write one, and the total is exactly that single record.
    let (plugin_id, _) = install_plugin(&h, "errors-ok", "err1").await;
    configure_plugin(&h, &plugin_id, "ok").await;
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let deadline = Instant::now() + harness::ready_timeout();
    while request_count(&h) == 0 {
        assert!(Instant::now() < deadline, "valid request wrote no record");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(request_count(&h), 1);
}

#[tokio::test]
async fn p2_models_listing() {
    let h = Harness::start();
    let client = reqwest::Client::new();

    // Empty list: OpenAI shape, then Anthropic shape (both first/last null).
    let response = client.get(h.data_url("/v1/models")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert!(header_str(&response, "x-request-id").is_some());
    let body: Value = response.json().await.unwrap();
    assert_eq!(body, json!({"object": "list", "data": []}));
    let response = client
        .get(h.data_url("/v1/models"))
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
        .unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body,
        json!({"data": [], "has_more": false, "first_id": null, "last_id": null})
    );

    // Two plugins declaring the same models: deduplicated, sorted by id.
    let (models1, _) = install_plugin(&h, "models1", "ml1").await;
    configure_plugin(&h, &models1, "ok").await;
    install_plugin(&h, "models2", "ml2").await;
    let expected = [
        "test-chat",
        "test-decide",
        "test-embed",
        "test-realtime",
        "test-stt",
        "test-tts",
    ];

    let response = client.get(h.data_url("/v1/models")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["object"], "list");
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, expected);
    for model in body["data"].as_array().unwrap() {
        assert_eq!(model["object"], "model");
        assert_eq!(model["created"], 0);
        assert_eq!(model["owned_by"], "atomic-router");
    }

    // Anthropic shape when x-api-key is present.
    let response = client
        .get(h.data_url("/v1/models"))
        .header("x-api-key", "any")
        .send()
        .await
        .unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["has_more"], false);
    assert_eq!(body["first_id"], "test-chat");
    assert_eq!(body["last_id"], "test-tts");
    let data = body["data"].as_array().unwrap();
    let anthropic_ids: Vec<&str> = data
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(anthropic_ids, expected);
    for model in data {
        assert_eq!(model["display_name"], model["id"]);
        assert_eq!(model["created_at"], "1970-01-01T00:00:00Z");
        assert_eq!(model["type"], "model");
    }

    // A valid chat request against the installed plugins writes exactly one record; the
    // `/v1/models` listings above must not have written any.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let deadline = Instant::now() + harness::ready_timeout();
    while request_count(&h) == 0 {
        assert!(Instant::now() < deadline, "valid request wrote no record");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(request_count(&h), 1);
}

#[tokio::test]
async fn p2_chat_non_stream() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "plain", "ns1").await;
    configure_plugin(&h, &plugin_id, "ok").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["model"], "test-chat");
    assert_eq!(body["choices"][0]["message"]["role"], "assistant");
    assert_eq!(body["choices"][0]["message"]["content"], "hello");
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
    assert_eq!(body["usage"]["prompt_tokens"], 1);
    assert_eq!(body["usage"]["completion_tokens"], 1);
    assert_eq!(body["usage"]["total_tokens"], 2);

    let payloads = support::recorded_payloads("ns1", "chat");
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0]["stream"], false);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "ok");
    assert_eq!(attempts[0]["tokens_in"], 1);
    approx(&attempts[0]["cost_usd"], 0.003);
}

#[tokio::test]
async fn p2_bad_payload_chain_exhausted() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "bad", "bp1").await;
    configure_plugin(&h, &plugin, "bad_payload").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let body = sse_error(&text);
    assert_eq!(body["code"], "chain_exhausted");
    assert_eq!(body["type"], "chain_exhausted");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "chain_exhausted");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "chain_exhausted");
    assert!(attempts[0]["http_status"].is_null());
}

#[tokio::test]
async fn p2_lazy_refresh_interval_respected() {
    // A generous interval: a fresh plugin is not re-described on a miss even when the
    // runner is slow enough that a request takes longer than the 10 s default.
    let h = Harness::start_with("[limits]\nrefresh_min_interval_ms = 600000\n");
    let (plugin, _) = install_plugin(&h, "interval", "lr1").await;
    let described_at = admin_get_plugin(&h, &plugin).await["described_at"]
        .as_i64()
        .unwrap();
    // Let the clock advance past `described_at`'s millisecond so a re-describe would be
    // observable.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("no-such-model", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let after = admin_get_plugin(&h, &plugin).await["described_at"]
        .as_i64()
        .unwrap();
    assert_eq!(after, described_at);
}

#[tokio::test]
async fn p2_trap_is_wasm_trap() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "trap", "tp1").await;
    configure_plugin(&h, &plugin, "trap").await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    let body = sse_error(&text);
    assert_eq!(body["code"], "wasm_trap");
    assert_eq!(body["type"], "wasm_trap");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "wasm_trap");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "wasm_trap");
    assert!(attempts[0]["http_status"].is_null());
}

#[tokio::test]
async fn p2_lazy_refresh_failure_keeps_catalog() {
    let h = Harness::start_with("[limits]\nrefresh_min_interval_ms = 0\n");
    let (plugin, _) = install_plugin(&h, "lazyfail", "lf1").await;
    // Age the plugin and remove its module so the lazy describe fails.
    db(&h)
        .execute(
            "UPDATE plugins SET described_at = 1 WHERE plugin_key = ?1",
            [plugin.as_str()],
        )
        .unwrap();
    let module = h
        .managed_dir
        .join("plugins")
        .join("local_lazyfail")
        .join("module.wasm");
    std::fs::remove_file(&module).unwrap();

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("no-such-model", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");

    // The failed lazy refresh sets status = error but keeps the last catalog and
    // described_at (D99, D109).
    let after = admin_get_plugin(&h, &plugin).await;
    assert_eq!(after["status"], "error");
    assert_eq!(after["described_at"], 1);
    assert!(
        after["status_error"]
            .as_str()
            .unwrap()
            .contains("module.wasm"),
        "{after}"
    );
    let models: i64 = db(&h)
        .query_row(
            "SELECT count(*) FROM models WHERE plugin_key = ?1",
            [plugin.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(models, 6);
}
