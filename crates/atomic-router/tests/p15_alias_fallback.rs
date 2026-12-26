//! P15: cross-provider failover and aliases (D18/D56/D62/D72/D105; D187–D189).
//!
//! Two distinct local copies of the test-plugin declare the same model names; their
//! operator prices control the fallback chain order (`sort_price`). Every scenario drives
//! the real router binary and the fake upstream over HTTP, then reads the request/attempt
//! rows from SQLite.

mod harness;
mod support;

use std::time::{Duration, Instant};

use atomic_router_shared::price::{Price, PriceRule, sort_price};
use atomic_router_shared::surface::{PriceSource, Surface};
use atomic_router_store::StoreError;
use atomic_router_store::rows::ModelRow;
use harness::Harness;
use serde_json::{Value, json};

const API_KEY: &str = "test-key";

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

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::GET, path, None).await
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::PUT, path, Some(body)).await
}

async fn admin_delete(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::DELETE, path, None).await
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
    let (status, body) = admin_put(
        h,
        &format!("/settings/{}/{}", pid(plugin_id), name),
        json!({ "value": value }),
    )
    .await;
    assert_eq!(status, 200, "set {name} failed: {body}");
}

async fn configure_plugin(h: &Harness, plugin_id: &str, behavior: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
    set_setting(h, plugin_id, "behavior", json!(behavior)).await;
}

/// Closed loopback address: test-plugin's `http_fetch` gets a connect error.
fn closed_base_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind temp listener");
    let addr = listener.local_addr().expect("temp listener addr");
    drop(listener);
    format!("http://{addr}")
}

fn chat_price(input_rate: f64, output_rate: f64) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: vec![
            PriceRule {
                measure: "input_tokens".to_string(),
                rate: input_rate,
                per: 1_000_000.0,
            },
            PriceRule {
                measure: "output_tokens".to_string(),
                rate: output_rate,
                per: 1_000_000.0,
            },
        ],
    }
}

fn embedding_price(input_rate: f64) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: vec![PriceRule {
            measure: "input_tokens".to_string(),
            rate: input_rate,
            per: 1_000_000.0,
        }],
    }
}

async fn set_price(h: &Harness, plugin_id: &str, surface: &str, declared_name: &str, price: Price) {
    let (status, body) = admin_put(
        h,
        &format!("/models/{}/{surface}/{declared_name}/price", pid(plugin_id)),
        json!({ "price": price }),
    )
    .await;
    assert_eq!(status, 200, "set price failed: {body}");
    let expected = sort_price(surface.parse().unwrap(), &price);
    assert!(
        (body["sort_price"].as_f64().unwrap() - expected).abs() < 1e-12,
        "sort_price mismatch: {body}"
    );
}

/// Adds an extra canonical chat model row to an installed test-plugin copy (the static
/// test-plugin descriptor declares only `test-chat`; this creates a second model name for
/// cross-family alias tests). The row is a normal catalog row for routing/price/records.
fn add_chat_model(
    h: &Harness,
    plugin_id: &str,
    declared_name: &str,
    input_rate: f64,
    output_rate: f64,
) {
    harness::retry_busy(|| -> atomic_router_store::Result<()> {
        let db = harness::try_open_db(h)?;
        let plugin = db
            .get_plugin(plugin_id)?
            .ok_or_else(|| StoreError::Data("plugin exists".to_string()))?;
        let mut models: Vec<ModelRow> = db
            .list_models()?
            .into_iter()
            .filter(|model| model.plugin_key == plugin.plugin_key)
            .collect();
        let price = chat_price(input_rate, output_rate);
        let scalar = sort_price(Surface::Chat, &price);
        models.push(ModelRow {
            plugin_key: plugin.plugin_key.clone(),
            surface: Surface::Chat,
            declared_name: declared_name.to_string(),
            name: declared_name.to_string(),
            capabilities: vec!["streaming".to_string(), "tools".to_string()],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: scalar,
            refreshed_at: plugin.described_at,
        });
        db.replace_models(&plugin.plugin_key, &models)?;
        Ok(())
    })
    .expect("add chat model")
}

fn chat_body(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": "hi"}],
        "stream": stream,
    })
}

fn responses_body(model: &str, stream: bool) -> Value {
    json!({ "model": model, "input": "hi", "stream": stream })
}

fn messages_body(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "max_tokens": 64,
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

fn approx(actual: &Value, expected: f64) {
    let value = actual.as_f64().unwrap_or(f64::NAN);
    assert!(
        (value - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

fn header_str(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// Parses SSE frames (`data: …` lines): `(json events, saw [DONE])`.
fn sse_events(text: &str) -> (Vec<Value>, bool) {
    let mut events = Vec::new();
    let mut done = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("data: ") {
            if rest.trim() == "[DONE]" {
                done = true;
            } else if let Ok(value) = serde_json::from_str::<Value>(rest) {
                events.push(value);
            }
        }
    }
    (events, done)
}

fn assert_no_sse_error(events: &[Value], text: &str) {
    for event in events {
        assert_ne!(event["type"], "error", "unexpected error event: {text}");
        let has_error = event.get("error").is_some_and(|error| !error.is_null());
        assert!(!has_error, "unexpected error event: {text}");
    }
}

async fn canonical_ids(h: &Harness) -> Vec<String> {
    let body: Value = reqwest::Client::new()
        .get(h.data_url("/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("no data: {body}"))
        .iter()
        .map(|model| model["id"].as_str().unwrap().to_string())
        .collect()
}

async fn model_aliases(h: &Harness, id: &str) -> Vec<String> {
    let body: Value = reqwest::Client::new()
        .get(h.data_url("/v1/models?include=aliases,pricing"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let model = body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("no data: {body}"))
        .iter()
        .find(|model| model["id"] == id)
        .unwrap_or_else(|| panic!("model {id} missing from /v1/models: {body}"));
    model["aliases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|alias| alias.as_str().unwrap().to_string())
        .collect()
}

async fn model_pricing(h: &Harness, id: &str) -> Value {
    let body: Value = reqwest::Client::new()
        .get(h.data_url("/v1/models?include=aliases,pricing"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("no data: {body}"))
        .iter()
        .find(|model| model["id"] == id)
        .unwrap_or_else(|| panic!("model {id} missing from /v1/models: {body}"))["pricing"]
        .clone()
}

async fn admin_models(h: &Harness) -> Vec<Value> {
    let (status, body) = admin_get(h, "/models").await;
    assert_eq!(status, 200, "{body}");
    body["items"].as_array().unwrap().clone()
}

async fn model_row(h: &Harness, plugin_id: &str, surface: &str, declared_name: &str) -> Value {
    admin_models(h)
        .await
        .into_iter()
        .find(|row| {
            row["plugin_id"] == plugin_id
                && row["surface"] == surface
                && row["declared_name"] == declared_name
        })
        .unwrap_or_else(|| panic!("model row {plugin_id}/{surface}/{declared_name} missing"))
}

async fn records_counts(h: &Harness) -> Value {
    let (status, body) = admin_get(h, "/records?limit=100").await;
    assert_eq!(status, 200, "{body}");
    body["counts"].clone()
}

fn by_plugin(counts: &Value, plugin_id: &str) -> (i64, f64) {
    let row = counts["by_plugin"]
        .as_array()
        .unwrap_or_else(|| panic!("no by_plugin: {counts}"))
        .iter()
        .find(|row| row["plugin_id"] == plugin_id)
        .unwrap_or_else(|| panic!("no by_plugin entry for {plugin_id}: {counts}"));
    (
        row["requests"].as_i64().unwrap(),
        row["cost_usd"].as_f64().unwrap(),
    )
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

async fn mcp_rpc(h: &Harness, method: &str, mut params: Value) -> (u16, Value) {
    if let Some(map) = params.as_object_mut() {
        map.insert("_meta".to_string(), mcp_meta());
    }
    let name_header = match method {
        "tools/call" => params
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    };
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
    if let Some(name) = name_header {
        request = request.header("Mcp-Name", name);
    }
    let response = request.send().await.expect("mcp request");
    let status = response.status().as_u16();
    let text = response.text().await.expect("mcp body");
    (status, parse_jsonrpc(&text))
}

async fn mcp_call(h: &Harness, name: &str, arguments: Value) -> (u16, Value) {
    mcp_rpc(
        h,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

fn mcp_ok_json(response: &Value, label: &str) -> Value {
    let result = response
        .get("result")
        .unwrap_or_else(|| panic!("{label}: no MCP result: {response}"));
    assert_eq!(result["isError"], json!(false), "{label}: {response}");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{label}: no text: {response}"));
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{label}: bad JSON {error}: {text}"))
}

fn mcp_error(response: &Value) -> String {
    let result = &response["result"];
    assert_eq!(result["isError"], json!(true), "{response}");
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no error text: {response}"))
        .to_string()
}

/// Asserts a successful JSON chat-format body containing the fake upstream's text.
fn assert_ok_body(body: &Value) {
    let text = body.to_string();
    assert!(text.contains("hello"), "body: {body}");
    assert!(!text.contains("\"error\""), "body: {body}");
}

#[tokio::test]
async fn p15_failover_chat_non_stream_price_order_and_flip() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa").await;
    let (beta, _) = install_plugin(&h, "beta", "fb").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;

    // alpha is cheaper (sort_price 0.002, cost 1e-6 per 1-in/1-out) than beta
    // (sort_price 0.010, cost 1e-5).
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 6.0)).await;
    approx(
        &model_row(&h, &alpha, "chat", "test-chat").await["sort_price"],
        0.002,
    );
    approx(
        &model_row(&h, &beta, "chat", "test-chat").await["sort_price"],
        0.010,
    );
    let pricing = model_pricing(&h, "test-chat").await;
    assert_eq!(pricing["input_per_million"], 1.0, "{pricing}");
    assert_eq!(pricing["output_per_million"], 1.0, "{pricing}");
    assert_eq!(pricing["source"], "operator", "{pricing}");

    // Cheapest provider fails before the first response event → next target serves.
    configure_plugin(&h, &alpha, "error").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    assert_eq!(body["model"], "test-chat", "{body}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["id"], request_id);
    assert_eq!(request["model"], "test-chat");
    assert_eq!(request["wire_format"], "openai_chat");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["attempts"], 2);
    assert_eq!(request["tokens_in"], 1);
    assert_eq!(request["tokens_out"], 1);
    approx(&request["cost_usd"], 1e-5);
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
    assert_eq!(attempts[1]["provider_model"], "test-chat");
    assert_eq!(attempts[1]["status"], "ok");
    assert!(attempts[1]["http_status"].is_null());
    approx(&attempts[1]["cost_usd"], 1e-5);
    assert!(support::recorded_payloads("fa", "chat").is_empty());
    assert_eq!(support::recorded_payloads("fb", "chat").len(), 1);

    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    approx(&counts["cost_usd"], 1e-5);
    let (alpha_requests, alpha_cost) = by_plugin(&counts, &alpha);
    assert_eq!(alpha_requests, 1);
    approx(&json!(alpha_cost), 0.0);
    let (beta_requests, beta_cost) = by_plugin(&counts, &beta);
    assert_eq!(beta_requests, 1);
    approx(&json!(beta_cost), 1e-5);
    assert_eq!(
        counts["by_model"],
        json!([{"model": "test-chat", "requests": 1, "cost_usd": 1e-5}]),
        "{counts}"
    );

    // Operator price edit re-sorts immediately: beta becomes the cheap target.
    set_price(&h, &alpha, "chat", "test-chat", chat_price(7.0, 9.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(2.0, 2.0)).await;
    approx(
        &model_row(&h, &alpha, "chat", "test-chat").await["sort_price"],
        0.016,
    );
    approx(
        &model_row(&h, &beta, "chat", "test-chat").await["sort_price"],
        0.004,
    );
    let pricing = model_pricing(&h, "test-chat").await;
    assert_eq!(pricing["input_per_million"], 2.0, "{pricing}");
    assert_eq!(pricing["output_per_million"], 2.0, "{pricing}");

    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "error").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 1.6e-5);
    assert_eq!(attempts[0]["plugin_id"], beta.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[1]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 1.6e-5);

    // Cumulative by_plugin: both requests attempted each provider; costs follow winners.
    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 2, "{counts}");
    approx(&counts["cost_usd"], 2.6e-5);
    let (alpha_requests, alpha_cost) = by_plugin(&counts, &alpha);
    assert_eq!(alpha_requests, 2);
    approx(&json!(alpha_cost), 1.6e-5);
    let (beta_requests, beta_cost) = by_plugin(&counts, &beta);
    assert_eq!(beta_requests, 2);
    approx(&json!(beta_cost), 1e-5);
}

#[tokio::test]
async fn p15_failover_chat_streaming_connect_error() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa2").await;
    let (beta, _) = install_plugin(&h, "beta", "fb2").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 4.0)).await;

    // alpha's upstream refuses connections: connect error before any response event.
    set_setting(&h, &alpha, "upstream_url", json!(closed_base_url())).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        header_str(&response, "content-type").as_deref(),
        Some("text/event-stream")
    );
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let text = response.text().await.unwrap();
    let (events, done) = sse_events(&text);
    assert!(done, "SSE tail: {text}");
    assert_no_sse_error(&events, &text);
    let deltas: String = events
        .iter()
        .filter_map(|event| event["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(deltas, "hello");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["http_status"], 502);
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    approx(&attempts[0]["cost_usd"], 0.0);
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);

    assert!(support::recorded_payloads("fa2", "chat").is_empty());
    assert_eq!(support::recorded_payloads("fb2", "chat").len(), 1);
    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    approx(&counts["cost_usd"], 8e-6);
    assert_eq!(by_plugin(&counts, &alpha), (1, 0.0));
    let (requests, cost) = by_plugin(&counts, &beta);
    assert_eq!(requests, 1);
    approx(&json!(cost), 8e-6);
}

#[tokio::test]
async fn p15_failover_responses_non_stream_timeout() {
    let h = Harness::start_with("[timeouts]\nnonstream_ms = 100\n");
    let (alpha, _) = install_plugin(&h, "alpha", "fa3").await;
    let (beta, _) = install_plugin(&h, "beta", "fb3").await;
    configure_plugin(&h, &alpha, "timeout").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 4.0)).await;

    let started = Instant::now();
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/responses"))
        .json(&responses_body("test-chat", false))
        .send()
        .await
        .unwrap();
    assert!(
        started.elapsed() < harness::ready_timeout(),
        "nonstream_ms must preempt the spinning cheapest target"
    );
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_ok_body(&body);
    assert_eq!(body["object"], "response", "{body}");
    assert_eq!(body["status"], "completed", "{body}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["wire_format"], "openai_responses");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[0]["error_code"], "timeout");
    assert!(attempts[0]["http_status"].is_null());
    approx(&attempts[0]["cost_usd"], 0.0);
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);

    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    assert_eq!(by_plugin(&counts, &alpha), (1, 0.0));
    let (requests, cost) = by_plugin(&counts, &beta);
    assert_eq!(requests, 1);
    approx(&json!(cost), 8e-6);
}

/// A provider stream whose first item is `finish` `reason=error` (nothing written to the
/// client yet) is a pre-commit failure and must fail over.
fn assert_precommit_error_event_failover(
    request: &Value,
    attempts: &[Value],
    alpha: &str,
    beta: &str,
) {
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert!(request["error_code"].is_null());
    assert!(request["error_message"].is_null());
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["plugin_id"], alpha);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    assert_eq!(attempts[0]["error_message"], "pre-commit stream error");
    assert!(attempts[0]["http_status"].is_null());
    approx(&attempts[0]["cost_usd"], 0.0);
    assert_eq!(attempts[1]["plugin_id"], beta);
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);
}

fn script_precommit_error(id: &str) {
    support::script_surface(
        id,
        "chat",
        json!({
            "schema": "atomic-router.chat.event/v1",
            "type": "finish",
            "reason": "error",
            "error": {"code": "upstream_error", "message": "pre-commit stream error"}
        })
        .to_string(),
    );
}

#[tokio::test]
async fn p15_failover_responses_streaming_precommit_error_event() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa4").await;
    let (beta, _) = install_plugin(&h, "beta", "fb4").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 4.0)).await;
    script_precommit_error("fa4");

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/responses"))
        .json(&responses_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let text = response.text().await.unwrap();
    assert!(text.contains("hello"), "stream: {text}");
    let (events, _) = sse_events(&text);
    assert_no_sse_error(&events, &text);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["wire_format"], "openai_responses");
    assert_precommit_error_event_failover(&request, &attempts, &alpha, &beta);
    assert_eq!(support::recorded_payloads("fa4", "chat").len(), 1);
    assert_eq!(support::recorded_payloads("fb4", "chat").len(), 1);
    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    assert_eq!(by_plugin(&counts, &alpha), (1, 0.0));
    let (requests, cost) = by_plugin(&counts, &beta);
    assert_eq!(requests, 1);
    approx(&json!(cost), 8e-6);

    // Chain exhausted before commit on a single target: headers are already sent, so the
    // failure is HTTP 200 + an in-protocol Responses error frame (D248), no [DONE], and the
    // event's code/message with no attempt http_status.
    let h2 = Harness::start();
    let (only, _) = install_plugin(&h2, "only", "fa4e").await;
    configure_plugin(&h2, &only, "ok").await;
    script_precommit_error("fa4e");
    let response = reqwest::Client::new()
        .post(h2.data_url("/v1/responses"))
        .json(&responses_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let text = response.text().await.unwrap();
    assert!(text.starts_with("event: error\ndata: "), "{text:?}");
    let (events, done) = sse_events(&text);
    assert!(!done, "no [DONE] after an error frame: {text:?}");
    assert_eq!(events.len(), 1, "{text:?}");
    let body = &events[0];
    assert_eq!(body["type"], "error", "{body}");
    assert_eq!(body["code"], "upstream_error", "{body}");
    assert_eq!(body["message"], "pre-commit stream error", "{body}");
    assert!(body.get("param").is_some_and(Value::is_null), "{body}");
    let (request, attempts) = wait_for_request(&h2, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["error_code"], "upstream_error");
    assert_eq!(request["error_message"], "pre-commit stream error");
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert!(attempts[0]["http_status"].is_null());
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    assert_eq!(attempts[0]["error_message"], "pre-commit stream error");
}

#[tokio::test]
async fn p15_failover_messages_non_stream_provider_error() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa5").await;
    let (beta, _) = install_plugin(&h, "beta", "fb5").await;
    configure_plugin(&h, &alpha, "error").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 4.0)).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/messages"))
        .json(&messages_body("test-chat", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_ok_body(&body);
    assert_eq!(body["type"], "message", "{body}");
    assert_eq!(body["content"][0]["text"], "hello", "{body}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["wire_format"], "anthropic_messages");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["http_status"], 500);
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);

    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    assert_eq!(by_plugin(&counts, &alpha), (1, 0.0));
    let (requests, cost) = by_plugin(&counts, &beta);
    assert_eq!(requests, 1);
    approx(&json!(cost), 8e-6);
}

#[tokio::test]
async fn p15_failover_messages_streaming_precommit_error_event() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "fa6").await;
    let (beta, _) = install_plugin(&h, "beta", "fb6").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "chat", "test-chat", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "test-chat", chat_price(4.0, 4.0)).await;
    script_precommit_error("fa6");

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/messages"))
        .json(&messages_body("test-chat", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let text = response.text().await.unwrap();
    assert!(text.contains("hello"), "stream: {text}");
    let (events, _) = sse_events(&text);
    assert_no_sse_error(&events, &text);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["wire_format"], "anthropic_messages");
    assert_precommit_error_event_failover(&request, &attempts, &alpha, &beta);
    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 1, "{counts}");
    assert_eq!(by_plugin(&counts, &alpha), (1, 0.0));
    let (requests, cost) = by_plugin(&counts, &beta);
    assert_eq!(requests, 1);
    approx(&json!(cost), 8e-6);
}

#[tokio::test]
async fn p15_alias_merges_chains_across_providers_and_removes() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "ali").await;
    let (beta, _) = install_plugin(&h, "beta", "bli").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;

    // Two "different family" chat models in two different provider plugins: family-x in
    // alpha is expensive (sort 0.008, cost 8e-6), family-y in beta is cheap (sort 0.002).
    add_chat_model(&h, &alpha, "family-x", 4.0, 4.0);
    add_chat_model(&h, &beta, "family-y", 1.0, 1.0);

    let names = canonical_ids(&h).await;
    assert!(names.contains(&"family-x".to_string()), "{names:?}");
    assert!(names.contains(&"family-y".to_string()), "{names:?}");
    assert!(model_aliases(&h, "family-x").await.is_empty());
    assert!(model_aliases(&h, "family-y").await.is_empty());

    // alias family-x → family-y merges alpha's row into family-y's chain immediately.
    let (status, alias) = admin_put(&h, "/aliases/family-x", json!({ "target": "family-y" })).await;
    assert_eq!(status, 200, "{alias}");
    assert_eq!(alias["alias"], "family-x");
    assert_eq!(alias["target"], "family-y");
    assert!(alias["updated_at"].as_i64().unwrap() > 0);

    // No refresh: the row name recomputed in the same transaction.
    assert_eq!(
        model_row(&h, &alpha, "chat", "family-x").await["name"],
        "family-y"
    );
    assert_eq!(
        model_row(&h, &beta, "chat", "family-y").await["name"],
        "family-y"
    );
    let names = canonical_ids(&h).await;
    assert!(!names.contains(&"family-x".to_string()), "{names:?}");
    assert!(names.contains(&"family-y".to_string()), "{names:?}");
    assert_eq!(model_aliases(&h, "family-y").await, vec!["family-x"]);

    // Chain composition: family-y (beta) is cheaper, so it is tried first. When provider Y
    // fails pre-commit, the row declared family-x in provider alpha serves the request.
    configure_plugin(&h, &beta, "error").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("family-y", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "family-y");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["plugin_id"], beta.as_str());
    assert_eq!(attempts[0]["provider_model"], "family-y");
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["http_status"], 500);
    assert_eq!(attempts[0]["error_code"], "upstream_error");
    approx(&attempts[0]["cost_usd"], 0.0);
    assert_eq!(attempts[1]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["provider_model"], "family-x");
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);

    // A request for the alias name itself resolves to the same cross-family chain.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("family-x", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "family-x");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts[0]["plugin_id"], beta.as_str());
    assert_eq!(attempts[0]["provider_model"], "family-y");
    assert_eq!(attempts[1]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["provider_model"], "family-x");
    assert_eq!(attempts[1]["status"], "ok");

    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 2, "{counts}");
    approx(&counts["cost_usd"], 1.6e-5);
    let (alpha_requests, alpha_cost) = by_plugin(&counts, &alpha);
    assert_eq!(alpha_requests, 2);
    approx(&json!(alpha_cost), 1.6e-5);
    let (beta_requests, beta_cost) = by_plugin(&counts, &beta);
    assert_eq!(beta_requests, 2);
    approx(&json!(beta_cost), 0.0);
    assert_eq!(
        counts["by_model"],
        json!([
            {"model": "family-x", "requests": 1, "cost_usd": 8e-6},
            {"model": "family-y", "requests": 1, "cost_usd": 8e-6}
        ]),
        "{counts}"
    );
    assert_eq!(
        counts["by_alias"],
        json!([{"alias": "family-x", "requests": 1, "cost_usd": 8e-6}]),
        "{counts}"
    );

    // Flip prices across the merged chain: alpha's family-x row becomes the cheap target.
    set_price(&h, &alpha, "chat", "family-x", chat_price(1.0, 1.0)).await;
    set_price(&h, &beta, "chat", "family-y", chat_price(4.0, 4.0)).await;
    configure_plugin(&h, &alpha, "error").await;
    configure_plugin(&h, &beta, "ok").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("family-y", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    approx(&request["cost_usd"], 8e-6);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["provider_model"], "family-x");
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["provider_model"], "family-y");
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 8e-6);

    // Removing the alias restores both rows' names immediately and splits the chains.
    let (status, removed) = admin_delete(&h, "/aliases/family-x").await;
    assert_eq!(status, 200);
    assert_eq!(removed, json!({"removed": true}));
    assert_eq!(
        model_row(&h, &alpha, "chat", "family-x").await["name"],
        "family-x"
    );
    assert_eq!(
        model_row(&h, &beta, "chat", "family-y").await["name"],
        "family-y"
    );
    let names = canonical_ids(&h).await;
    assert!(names.contains(&"family-x".to_string()), "{names:?}");
    assert!(names.contains(&"family-y".to_string()), "{names:?}");
    assert!(model_aliases(&h, "family-y").await.is_empty());

    // After removal family-y only tries beta (ok); family-x only tries alpha (error).
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("family-y", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["plugin_id"], beta.as_str());

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("family-x", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_error", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["attempts"], 1);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
}

#[tokio::test]
async fn p15_alias_shadow_embedding_chain_and_restore() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "aem").await;
    let (beta, _) = install_plugin(&h, "beta", "bem").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;
    set_price(&h, &alpha, "embedding", "test-embed", embedding_price(1.0)).await;
    set_price(&h, &beta, "embedding", "test-embed", embedding_price(4.0)).await;

    // Shadow the real model name test-embed with an alias to test-chat (D72).
    let (status, alias) =
        admin_put(&h, "/aliases/test-embed", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{alias}");
    assert_eq!(
        model_row(&h, &alpha, "embedding", "test-embed").await["name"],
        "test-chat"
    );
    assert_eq!(
        model_row(&h, &beta, "embedding", "test-embed").await["name"],
        "test-chat"
    );
    let names = canonical_ids(&h).await;
    assert!(!names.contains(&"test-embed".to_string()), "{names:?}");
    assert!(names.contains(&"test-chat".to_string()), "{names:?}");
    assert_eq!(model_aliases(&h, "test-chat").await, vec!["test-embed"]);

    // A describe/refresh also applies the alias map, so the renamed rows stay merged and
    // the operator prices keep their sort order.
    for plugin in [&alpha, &beta] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::POST,
            &format!("/plugins/{}/refresh", pid(plugin)),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 200, "refresh {plugin}: {body}");
        assert_eq!(
            model_row(&h, plugin, "embedding", "test-embed").await["name"],
            "test-chat"
        );
    }
    assert_eq!(model_aliases(&h, "test-chat").await, vec!["test-embed"]);

    // The merged embedding rows of both providers now form test-chat's embedding chain;
    // alpha's connect error fails over to beta's row (declared test-embed).
    set_setting(&h, &alpha, "upstream_url", json!(closed_base_url())).await;
    for model in ["test-chat", "test-embed"] {
        let response = reqwest::Client::new()
            .post(h.data_url("/v1/embeddings"))
            .json(&json!({"model": model, "input": "hello"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "model {model}");
        let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["data"][0]["embedding"], json!([0.1, 0.2]), "{body}");
        let (request, attempts) = wait_for_request(&h, &request_id).await;
        assert_eq!(request["model"], model);
        assert_eq!(request["status"], "ok");
        assert_eq!(request["attempts"], 2);
        approx(&request["cost_usd"], 4e-6);
        assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
        assert_eq!(attempts[0]["provider_model"], "test-embed");
        assert_eq!(attempts[0]["status"], "error");
        assert_eq!(attempts[0]["http_status"], 502);
        assert_eq!(attempts[0]["error_code"], "upstream_error");
        assert_eq!(attempts[1]["plugin_id"], beta.as_str());
        assert_eq!(attempts[1]["provider_model"], "test-embed");
        assert_eq!(attempts[1]["status"], "ok");
        approx(&attempts[1]["cost_usd"], 4e-6);
    }
    let counts = records_counts(&h).await;
    assert_eq!(counts["requests"], 2, "{counts}");
    let (alpha_requests, alpha_cost) = by_plugin(&counts, &alpha);
    assert_eq!(alpha_requests, 2);
    approx(&json!(alpha_cost), 0.0);
    let (beta_requests, beta_cost) = by_plugin(&counts, &beta);
    assert_eq!(beta_requests, 2);
    approx(&json!(beta_cost), 8e-6);

    // A chat request for test-embed resolves the alias to test-chat's chat chain.
    set_setting(&h, &alpha, "upstream_url", json!(support::base("aem"))).await;
    configure_plugin(&h, &alpha, "error").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-embed", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "test-embed");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["provider_model"], "test-chat");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["provider_model"], "test-chat");

    // Removing the shadow restores the embedding rows and splits the chains immediately.
    let (status, removed) = admin_delete(&h, "/aliases/test-embed").await;
    assert_eq!(status, 200);
    assert_eq!(removed, json!({"removed": true}));
    assert_eq!(
        model_row(&h, &alpha, "embedding", "test-embed").await["name"],
        "test-embed"
    );
    let names = canonical_ids(&h).await;
    assert!(names.contains(&"test-embed".to_string()), "{names:?}");
    assert!(names.contains(&"test-chat".to_string()), "{names:?}");
    assert!(model_aliases(&h, "test-chat").await.is_empty());

    // test-chat no longer has an embedding surface row → unknown_model on /v1/embeddings.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-chat", "input": "hello"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model", "{body}");

    // test-embed routes only its own embedding row.
    configure_plugin(&h, &beta, "ok").await;
    set_setting(&h, &alpha, "upstream_url", json!(closed_base_url())).await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-embed", "input": "hello"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(
        request["attempts"], 2,
        "alpha's own test-embed row still fails over to beta's own row"
    );
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
}

#[tokio::test]
async fn p15_alias_rest_mcp_immediate_and_dangling() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "amc").await;
    let (beta, _) = install_plugin(&h, "beta", "bmc").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;

    // MCP alias set: new name → existing model, immediate routing and /v1/models include.
    let (status, response) = mcp_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "fast", "target": "test-chat"}),
    )
    .await;
    assert_eq!(status, 200);
    let alias = mcp_ok_json(&response, "admin_aliases_set fast");
    assert_eq!(alias["alias"], "fast");
    assert_eq!(alias["target"], "test-chat");
    assert!(alias["updated_at"].as_i64().unwrap() > 0);

    let (_, list) = mcp_call(&h, "admin_aliases_list", json!({})).await;
    let items = mcp_ok_json(&list, "admin_aliases_list")["items"]
        .as_array()
        .unwrap()
        .clone();
    assert!(items.iter().any(|row| row["alias"] == "fast"));
    assert_eq!(model_aliases(&h, "test-chat").await, vec!["fast"]);

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("fast", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    assert_eq!(body["model"], "test-chat", "{body}");
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "fast");
    assert_eq!(request["status"], "ok");

    // MCP alias set shadowing a real model name: test-decide → test-chat renames the row
    // in the same transaction (no refresh).
    let (_, response) = mcp_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "test-decide", "target": "test-chat"}),
    )
    .await;
    assert_eq!(mcp_ok_json(&response, "shadow")["target"], "test-chat");
    assert_eq!(
        model_row(&h, &alpha, "decision", "test-decide").await["name"],
        "test-chat"
    );
    assert_eq!(
        model_aliases(&h, "test-chat").await,
        vec!["fast", "test-decide"]
    );
    let names = canonical_ids(&h).await;
    assert!(!names.contains(&"test-decide".to_string()), "{names:?}");

    // MCP alias remove restores the name immediately.
    let (_, response) = mcp_call(&h, "admin_aliases_remove", json!({"alias": "test-decide"})).await;
    assert_eq!(
        mcp_ok_json(&response, "remove shadow"),
        json!({"removed": true})
    );
    assert_eq!(
        model_row(&h, &alpha, "decision", "test-decide").await["name"],
        "test-decide"
    );
    assert_eq!(model_aliases(&h, "test-chat").await, vec!["fast"]);

    // MCP alias remove: routing stops immediately.
    let (_, response) = mcp_call(&h, "admin_aliases_remove", json!({"alias": "fast"})).await;
    assert_eq!(
        mcp_ok_json(&response, "remove fast"),
        json!({"removed": true})
    );
    assert!(model_aliases(&h, "test-chat").await.is_empty());
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("fast", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model", "{body}");

    // MCP validation errors.
    let (_, response) = mcp_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "bad", "target": "nope"}),
    )
    .await;
    let error = mcp_error(&response);
    assert!(error.contains("invalid_request"), "{error}");
    assert!(error.contains("target"), "{error}");
    let (_, response) = mcp_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "test-chat", "target": "test-chat"}),
    )
    .await;
    assert!(mcp_error(&response).contains("different names"));
    let (_, response) = mcp_call(&h, "admin_aliases_remove", json!({"alias": "nope"})).await;
    assert!(mcp_error(&response).contains("not_found"));

    // REST set/remove equally immediate.
    let (status, alias) =
        admin_put(&h, "/aliases/rest-alias", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{alias}");
    assert_eq!(model_aliases(&h, "test-chat").await, vec!["rest-alias"]);
    let (status, list) = admin_get(&h, "/aliases").await;
    assert_eq!(status, 200);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["alias"], "rest-alias");
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("rest-alias", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "rest-alias");
    assert_eq!(request["status"], "ok");
    let (status, removed) = admin_delete(&h, "/aliases/rest-alias").await;
    assert_eq!(status, 200);
    assert_eq!(removed, json!({"removed": true}));
    assert!(model_aliases(&h, "test-chat").await.is_empty());

    // Dangling alias: the target model disappears when the plugins are removed; the alias
    // stays stored and resolves to unknown_model 404 until removed or re-pointed.
    let (status, alias) = admin_put(&h, "/aliases/ghost", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{alias}");
    for plugin in [&alpha, &beta] {
        let (status, body) = admin_delete(&h, &format!("/plugins/{}", pid(plugin))).await;
        assert_eq!(status, 200, "remove {plugin}: {body}");
    }
    assert!(canonical_ids(&h).await.is_empty());
    let (_, list) = admin_get(&h, "/aliases").await;
    assert_eq!(
        list["items"],
        json!([{
            "alias": "ghost",
            "target": "test-chat",
            "updated_at": list["items"][0]["updated_at"]
        }])
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("ghost", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model", "{body}");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("ghost"), "{body}");

    // Re-pointing to a missing canonical model is rejected; removing the dangling alias works.
    let (status, body) = admin_put(&h, "/aliases/new", json!({"target": "test-chat"})).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "target");
    let (status, removed) = admin_delete(&h, "/aliases/ghost").await;
    assert_eq!(status, 200);
    assert_eq!(removed, json!({"removed": true}));
    let (_, list) = admin_get(&h, "/aliases").await;
    assert!(list["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn p15_alias_with_slash_shadows_canonical_model_and_merges_chain() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "slash-a").await;
    let (beta, _) = install_plugin(&h, "beta", "slash-b").await;
    configure_plugin(&h, &alpha, "ok").await;
    configure_plugin(&h, &beta, "ok").await;

    // Canonical model names that contain `/` (every real chat catalogue name does).
    add_chat_model(&h, &alpha, "openai/gpt-4o-mini", 4.0, 4.0);
    add_chat_model(&h, &beta, "mistralai/mistral-nemo", 1.0, 1.0);
    let names = canonical_ids(&h).await;
    assert!(
        names.contains(&"openai/gpt-4o-mini".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"mistralai/mistral-nemo".to_string()),
        "{names:?}"
    );

    // REST PUT with URL-encoded `%2F` accepts the slash alias (D200).
    let (status, alias) = admin_put(
        &h,
        "/aliases/openai%2Fgpt-4o-mini",
        json!({"target": "mistralai/mistral-nemo"}),
    )
    .await;
    assert_eq!(status, 200, "{alias}");
    assert_eq!(alias["alias"], "openai/gpt-4o-mini");
    assert_eq!(alias["target"], "mistralai/mistral-nemo");

    // The shadow renames alpha's row in the same transaction and folds it into beta's chain.
    assert_eq!(
        model_row(&h, &alpha, "chat", "openai/gpt-4o-mini").await["name"],
        "mistralai/mistral-nemo"
    );
    let names = canonical_ids(&h).await;
    assert!(
        !names.contains(&"openai/gpt-4o-mini".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"mistralai/mistral-nemo".to_string()),
        "{names:?}"
    );
    assert_eq!(
        model_aliases(&h, "mistralai/mistral-nemo").await,
        vec!["openai/gpt-4o-mini"]
    );

    // Chain merge: beta is cheaper; when beta fails pre-commit alpha's shadowed row serves.
    configure_plugin(&h, &beta, "error").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("openai/gpt-4o-mini", false))
        .send()
        .await
        .unwrap();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    assert_eq!(body["model"], "mistralai/mistral-nemo", "{body}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["model"], "openai/gpt-4o-mini");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts[0]["plugin_id"], beta.as_str());
    assert_eq!(attempts[0]["provider_model"], "mistralai/mistral-nemo");
    assert_eq!(attempts[1]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["provider_model"], "openai/gpt-4o-mini");

    // A target that is itself an alias key reports exactly that (D200).
    let (status, body) = admin_put(
        &h,
        "/aliases/other-name",
        json!({"target": "openai/gpt-4o-mini"}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "target");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("itself an alias key"),
        "{body}"
    );

    // MCP accepts a slash alias too, and both MCP and REST remove it by its slash name.
    let (status, response) = mcp_call(
        &h,
        "admin_aliases_set",
        json!({"alias": "openai/gpt-4o", "target": "mistralai/mistral-nemo"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        mcp_ok_json(&response, "slash alias set")["alias"],
        "openai/gpt-4o"
    );
    let (_, response) = mcp_call(
        &h,
        "admin_aliases_remove",
        json!({"alias": "openai/gpt-4o"}),
    )
    .await;
    assert_eq!(
        mcp_ok_json(&response, "slash alias remove"),
        json!({"removed": true})
    );
    let (status, removed) = admin_delete(&h, "/aliases/openai%2Fgpt-4o-mini").await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed, json!({"removed": true}));
    let names = canonical_ids(&h).await;
    assert!(
        names.contains(&"openai/gpt-4o-mini".to_string()),
        "{names:?}"
    );
    assert_eq!(
        model_row(&h, &alpha, "chat", "openai/gpt-4o-mini").await["name"],
        "openai/gpt-4o-mini"
    );
    assert!(model_aliases(&h, "mistralai/mistral-nemo").await.is_empty());

    // Unknown model errors point at /v1/models and search_tool (D200).
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("no/such-model", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("/v1/models"), "{body}");
    assert!(message.contains("search_tool"), "{body}");
}
