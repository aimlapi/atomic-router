//! P22 keepalive and timeout tests (D248, r2 R4): per-format keepalive frames,
//! immediate headers, content vs wire commit, deadline model, per-entry `timeout_ms`,
//! per-request overrides, non-stream `nonstream_ms`, golden error frames.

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

async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> String {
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
    let id = body["id"].as_str().unwrap().to_string();
    set_setting(h, &id, "api_key", json!(API_KEY)).await;
    id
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
                    rusqlite::types::ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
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
        let conn = rusqlite::Connection::open(&h.database_path).expect("open db");
        conn.busy_timeout(Duration::from_millis(100)).unwrap();
        let requests = query_json(&conn, &format!("SELECT * FROM requests WHERE id = '{id}'"));
        if let Some(request) = requests.into_iter().next() {
            let attempts = query_json(
                &conn,
                &format!(
                    "SELECT * FROM request_attempts WHERE request_id = '{id}' ORDER BY attempt_index ASC"
                ),
            )
            .into_iter()
            .map(Value::Object)
            .collect();
            return (Value::Object(request), attempts);
        }
        assert!(Instant::now() < deadline, "request {id} never recorded");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn approx_value(actual: &Value, expected: f64) {
    let value = actual
        .as_f64()
        .unwrap_or_else(|| panic!("not a number: {actual}"));
    assert!(
        (value - expected).abs() <= 1e-12 + expected.abs() * 1e-9,
        "expected {expected}, got {value}"
    );
}

fn attempt_usage_value(attempt: &Value) -> Value {
    match attempt["usage"].as_str() {
        Some(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        None => attempt["usage"].clone(),
    }
}

fn header_str(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn body_for(path: &str, stream: bool) -> Value {
    match path {
        "/v1/responses" => json!({
            "model": "test-chat",
            "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}],
            "stream": stream,
        }),
        "/v1/messages" => json!({
            "model": "test-chat",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
            "stream": stream,
        }),
        _ => json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": stream,
        }),
    }
}

fn keepalive_bytes(path: &str) -> &'static str {
    match path {
        "/v1/responses" => "event: keepalive\ndata: {\"type\":\"keepalive\"}\n\n",
        "/v1/messages" => "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        _ => ": keepalive\n\n",
    }
}

fn first_error(text: &str) -> Value {
    for line in text.lines() {
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(payload.trim_start()) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) == Some("error") {
            if let Some(error) = value.get("error") {
                return error.clone();
            }
            return value;
        }
        if let Some(error) = value.get("error") {
            return error.clone();
        }
    }
    panic!("no in-protocol error frame in {text:?}");
}

async fn post_stream(
    h: &Harness,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, reqwest::Response) {
    let mut request = reqwest::Client::new()
        .post(h.data_url(path))
        .json(&body_for(path, true));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    (response.status().as_u16(), response)
}

#[tokio::test]
async fn p22_keepalive_frames_per_format_and_headers() {
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 30000\nidle_ms = 30000\n",
    );
    for (index, path) in ["/v1/chat/completions", "/v1/responses", "/v1/messages"]
        .into_iter()
        .enumerate()
    {
        let upstream_id = format!("ka{index}");
        let plugin = install_plugin(&h, &format!("ka{index}"), &upstream_id).await;
        configure_plugin(&h, &plugin, "ok").await;
        support::set_surface_delay(&upstream_id, "chat", Duration::from_millis(2300));
        let started = Instant::now();
        let (status, response) = post_stream(&h, path, &[]).await;
        let headers_elapsed = started.elapsed();
        assert_eq!(status, 200, "{path}");
        assert!(
            headers_elapsed < Duration::from_millis(1500),
            "{path}: headers must arrive before the first upstream frame ({headers_elapsed:?})"
        );
        assert_eq!(
            header_str(&response, "content-type").as_deref(),
            Some("text/event-stream")
        );
        assert_eq!(
            header_str(&response, "cache-control").as_deref(),
            Some("no-cache")
        );
        assert_eq!(
            header_str(&response, "x-accel-buffering").as_deref(),
            Some("no")
        );
        assert!(header_str(&response, "content-length").is_none());
        let text = response.text().await.unwrap();
        let keepalive = keepalive_bytes(path);
        assert!(
            text.contains(keepalive),
            "{path}: missing keepalive frame {keepalive:?} in {text:?}"
        );
        assert!(text.contains("hello"), "{path}: content missing: {text:?}");
        let terminal = match path {
            "/v1/chat/completions" => "data: [DONE]\n\n",
            "/v1/responses" => "event: response.completed",
            _ => "event: message_stop",
        };
        let terminal_at = text
            .find(terminal)
            .unwrap_or_else(|| panic!("{path}: no terminal: {text:?}"));
        let after = &text[terminal_at..];
        assert!(
            !after.contains(keepalive.trim_end()),
            "{path}: keepalive after terminal frame: {after:?}"
        );
    }
}

#[tokio::test]
async fn p22_keepalive_mid_stream_between_content_frames() {
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 10000\nidle_ms = 10000\n",
    );
    let plugin = install_plugin(&h, "mid", "mid1").await;
    configure_plugin(&h, &plugin, "stream_gap_2300").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("first"), "{text:?}");
    assert!(text.contains(": keepalive\n\n"), "{text:?}");
    assert!(text.contains("stop") || text.contains("[DONE]"), "{text:?}");
}

#[tokio::test]
async fn p22_idle_ms_expiry_error_frames_per_format_no_done() {
    for (index, path) in ["/v1/chat/completions", "/v1/responses", "/v1/messages"]
        .into_iter()
        .enumerate()
    {
        let h = Harness::start_with(
            "[timeouts]\nkeepalive_ms = 1000\nidle_ms = 300\nfirst_event_ms = 5000\n",
        );
        let upstream_id = format!("idle{index}");
        let plugin = install_plugin(&h, &format!("idle{index}"), &upstream_id).await;
        configure_plugin(&h, &plugin, "stream_gap_1800").await;
        let (status, response) = post_stream(&h, path, &[]).await;
        assert_eq!(status, 200, "{path}");
        let request_id = header_str(&response, "x-request-id").unwrap();
        let text = response.text().await.unwrap();
        assert!(
            !text.contains("[DONE]"),
            "{path}: [DONE] after error: {text:?}"
        );
        let error = first_error(&text);
        match path {
            "/v1/chat/completions" => {
                assert_eq!(error["code"], "timeout");
                assert_eq!(error["type"], "timeout");
                assert!(error["message"].as_str().unwrap().contains("idle_ms"));
                let frame = text
                    .lines()
                    .filter_map(|line| line.strip_prefix("data: "))
                    .filter_map(|data| serde_json::from_str::<Value>(data).ok())
                    .find(|value| value.get("error").is_some())
                    .expect("chat error data frame");
                assert_eq!(frame["error"]["code"], "timeout");
                assert_eq!(frame["error"]["param"], Value::Null);
            }
            "/v1/responses" => {
                assert_eq!(error["code"], "timeout");
                assert_eq!(error["type"], "error");
                assert!(error["message"].as_str().unwrap().contains("idle_ms"));
                assert!(text.contains("event: error\ndata: "), "{text:?}");
                assert!(error.get("param").is_some());
            }
            _ => {
                assert_eq!(error["type"], "api_error");
                assert!(error["message"].as_str().unwrap().contains("idle_ms"));
                assert!(text.contains("event: error\ndata: "), "{text:?}");
            }
        }
        let (request, attempts) = wait_for_request(&h, &request_id).await;
        assert_eq!(request["status"], "error");
        assert_eq!(request["http_status"], 200);
        assert_eq!(request["error_code"], "timeout");
        assert_eq!(attempts[0]["status"], "timeout");
    }
}

#[tokio::test]
async fn p22_keepalive_does_not_reset_idle_deadline() {
    // idle_ms 1500, keepalive 1000, gap 2000: a keepalive at 1 s must not push idle to
    // 2.5 s (which would let the stream complete).
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 1000\nidle_ms = 1800\nfirst_event_ms = 5000\n",
    );
    let plugin = install_plugin(&h, "idleka", "idleka1").await;
    configure_plugin(&h, &plugin, "stream_gap_2400").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(
        text.contains(": keepalive\n\n"),
        "expected a keepalive: {text:?}"
    );
    let error = first_error(&text);
    assert!(
        error["message"].as_str().unwrap().contains("idle_ms"),
        "{error}"
    );
    assert!(!text.contains("[DONE]"));
}

#[tokio::test]
async fn p22_first_event_not_satisfied_by_start_frame() {
    let h =
        Harness::start_with("[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 300\nidle_ms = 5000\n");
    let plugin = install_plugin(&h, "startgap", "startgap1").await;
    configure_plugin(&h, &plugin, "start_gap_1500").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    assert!(
        !text.contains("late"),
        "start frame must not satisfy first_event: {text:?}"
    );
    assert!(!text.contains("[DONE]"));
    let error = first_error(&text);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("first_event_ms"),
        "{error}"
    );
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
    assert_eq!(attempts[0]["status"], "timeout");
}

#[tokio::test]
async fn p22_keepalive_is_not_a_content_commit_failover_still_works() {
    // alpha sends keepalives then fails pre-content; beta succeeds.
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 10000\n");
    let alpha = install_plugin(&h, "alpha", "ka-fo1").await;
    configure_plugin(&h, &alpha, "error_gap_1300").await;
    let beta = install_plugin(&h, "beta", "ka-fo2").await;
    configure_plugin(&h, &beta, "ok").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    assert!(text.contains(": keepalive\n\n"), "{text:?}");
    assert!(text.contains("hello"), "{text:?}");
    assert!(text.contains("data: [DONE]"), "{text:?}");
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");

    // All attempts fail after keepalives went out: 200 + error frame, no [DONE].
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 10000\n");
    let solo = install_plugin(&h, "solo", "ka-fo3").await;
    configure_plugin(&h, &solo, "error_gap_1300").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let text = response.text().await.unwrap();
    assert!(text.contains(": keepalive\n\n"), "{text:?}");
    assert!(!text.contains("[DONE]"), "{text:?}");
    let error = first_error(&text);
    assert_eq!(error["code"], "upstream_error");
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 200);
}

#[tokio::test]
async fn p22_keepalive_zero_disables_and_total_zero_unlimited() {
    // A positive total_ms cap fires at 500 ms with a 1200 ms upstream.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\ntotal_ms = 500\nfirst_event_ms = 5000\n",
    );
    let plugin = install_plugin(&h, "katotal", "katotal1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("katotal1", "chat", Duration::from_millis(1200));
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"].as_str().unwrap().contains("total_ms"),
        "{error}"
    );
    assert!(!text.contains("data: [DONE]"), "{text:?}");

    // total_ms = 0: the same 1200 ms delay completes with no total cap.
    let h =
        Harness::start_with("[timeouts]\nkeepalive_ms = 0\ntotal_ms = 0\nfirst_event_ms = 5000\n");
    let plugin = install_plugin(&h, "kazero", "kazero1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("kazero1", "chat", Duration::from_millis(1200));
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(!text.contains(": keepalive"), "{text:?}");
    assert!(text.contains("hello"), "{text:?}");
    assert!(text.contains("data: [DONE]"), "{text:?}");
}

#[tokio::test]
async fn p22_zero_first_event_and_idle_are_disabled() {
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 0\nidle_ms = 0\nnonstream_ms = 0\n",
    );
    let plugin = install_plugin(&h, "zeros", "zeros1").await;
    configure_plugin(&h, &plugin, "start_gap_800").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("late"), "{text:?}");

    configure_plugin(&h, &plugin, "stream_gap_1200").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(
        text.contains("first") && text.contains("[DONE]"),
        "{text:?}"
    );
    // nonstream_ms = 0: a slow non-stream request completes.
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("zeros1", "chat", Duration::from_millis(500));
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&body_for("/v1/chat/completions", false))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn p22_per_entry_timeout_ms_model_and_media() {
    // Model override 0 = no deadline even with first_event_ms = 100.
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 100\n");
    let plugin = install_plugin(&h, "entrym", "entrym1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("entrym1", "chat", Duration::from_millis(400));
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE models SET timeout_ms = 0 WHERE plugin_key = 'local:entrym'",
        [],
    )
    .unwrap();
    drop(conn);
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    assert!(response.text().await.unwrap().contains("hello"));

    // Model override 200 ms replaces the 30 s first_event_ms (reported as first_event_ms).
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 30000\n");
    let plugin = install_plugin(&h, "entrym2", "entrym2-1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("entrym2-1", "chat", Duration::from_millis(2500));
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE models SET timeout_ms = 200 WHERE plugin_key = 'local:entrym2'",
        [],
    )
    .unwrap();
    drop(conn);
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("first_event_ms"),
        "{error}"
    );

    // Tool/media entry override: 7 days honored when media_ms = 100; 0 = none; 50 ms fires
    // reported under media_ms.
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 0\nmedia_ms = 100\n");
    let plugin = install_plugin(&h, "entryt", "entryt1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("entryt1", "media", Duration::from_millis(400));
    support::script_surface(
        "entryt1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{"url": "https://example.test/x.jpg", "width": 1, "height": 1, "content_type": "image/jpeg"}]
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE entries SET timeout_ms = 604800000 WHERE plugin_key = 'local:entryt'",
        [],
    )
    .unwrap();
    drop(conn);
    let _ = plugin;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "local_entryt__image", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    assert!(
        !text.contains("timed out") && text.contains("data"),
        "7-day entry override must beat media_ms=100: {text}"
    );
}

#[tokio::test]
async fn p22_per_request_header_overrides() {
    // Ignored by default (allow_request_override = false): no keepalive with delay 1500.
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 15000\n");
    let plugin = install_plugin(&h, "hdr1", "hdr1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("hdr1", "chat", Duration::from_millis(1600));
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-keepalive-ms", "1000")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(
        !text.contains(": keepalive"),
        "override must be ignored: {text:?}"
    );

    // Enabled: keepalive-ms 1000 applies; 0 disables.
    let h =
        Harness::start_with("[timeouts]\nkeepalive_ms = 15000\nallow_request_override = true\n");
    let plugin = install_plugin(&h, "hdr2", "hdr2").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("hdr2", "chat", Duration::from_millis(1600));
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-keepalive-ms", "1000")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(text.contains(": keepalive\n\n"), "{text:?}");

    let plugin = install_plugin(&h, "hdr3", "hdr3").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("hdr3", "chat", Duration::from_millis(1600));
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-keepalive-ms", "0")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(!text.contains(": keepalive"), "{text:?}");

    // Malformed header is ignored (falls back to the 15 s config keepalive).
    let plugin = install_plugin(&h, "hdr4", "hdr4").await;
    configure_plugin(&h, &plugin, "ok").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-keepalive-ms", "not-a-number")],
    )
    .await;
    assert_eq!(status, 200);
    assert!(response.text().await.unwrap().contains("hello"));

    // timeout-ms caps total; first-event-ms overrides the attempt deadline.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 30000\nallow_request_override = true\n",
    );
    let plugin = install_plugin(&h, "hdr5", "hdr5").await;
    configure_plugin(&h, &plugin, "start_gap_1200").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-first-event-ms", "150")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("first_event_ms")
    );

    let plugin = install_plugin(&h, "hdr6", "hdr6").await;
    configure_plugin(&h, &plugin, "start_gap_1200").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-timeout-ms", "150")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(error["message"].as_str().unwrap().contains("total_ms"));

    // timeout-ms caps first-event-ms when both are sent (L1: clamped to min).
    let plugin = install_plugin(&h, "hdr7", "hdr7").await;
    configure_plugin(&h, &plugin, "start_gap_1200").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[
            ("x-atomic-router-timeout-ms", "150"),
            ("x-atomic-router-first-event-ms", "30000"),
        ],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"].as_str().unwrap().contains("total_ms"),
        "{error}"
    );

    // idle-ms applies after content; 0 disables it for that request.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 30000\nidle_ms = 30000\nallow_request_override = true\n",
    );
    let plugin = install_plugin(&h, "hdr8", "hdr8").await;
    configure_plugin(&h, &plugin, "stream_gap_1200").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-idle-ms", "150")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"].as_str().unwrap().contains("idle_ms"),
        "{error}"
    );
    let plugin = install_plugin(&h, "hdr9", "hdr9").await;
    configure_plugin(&h, &plugin, "stream_gap_1200").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-idle-ms", "0")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("[DONE]"), "{text:?}");

    // Header cannot raise past the config maximum: config first_event_ms = 400,
    // header 999999999999 clamps to 400 and the 800 ms start gap times out.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\nfirst_event_ms = 400\nallow_request_override = true\n",
    );
    let plugin = install_plugin(&h, "hdr10", "hdr10").await;
    configure_plugin(&h, &plugin, "start_gap_800").await;
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-first-event-ms", "999999999999")],
    )
    .await;
    assert_eq!(status, 200);
    let text = response.text().await.unwrap();
    let error = first_error(&text);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("first_event_ms"),
        "{error}"
    );

    // keepalive-ms is clamped to 1000..=300000: a tiny header still yields a 1 s keepalive.
    let h =
        Harness::start_with("[timeouts]\nkeepalive_ms = 15000\nallow_request_override = true\n");
    let plugin = install_plugin(&h, "hdr11", "hdr11").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("hdr11", "chat", Duration::from_millis(1600));
    let (status, response) = post_stream(
        &h,
        "/v1/chat/completions",
        &[("x-atomic-router-keepalive-ms", "10")],
    )
    .await;
    assert_eq!(status, 200);
    assert!(response.text().await.unwrap().contains(": keepalive\n\n"));
}

#[tokio::test]
async fn p22_keepalive_during_tool_round_silence() {
    // D248: keepalives are emitted between the tool-call frame and the tool result while
    // the tool entry is running.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 10000\nidle_ms = 10000\n[tools]\nmerge = \"all\"\n",
    );
    let plugin = install_plugin(&h, "toolka", "toolka1").await;
    configure_plugin(&h, &plugin, "ok").await;
    let echo = "local_toolka__echo".to_string();
    let script = [
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_start","index":0,"id":"call_1","name":echo}),
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_delta","index":0,"arguments_delta":"{}"}),
        json!({"schema":"atomic-router.chat.event/v1","type":"finish","reason":"tool_calls"}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    support::script_surface("toolka1", "chat", script);
    support::set_surface_delay("toolka1", "tool", Duration::from_millis(2500));
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [],
            "stream": true,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let text = response.text().await.unwrap();
    assert!(text.contains(": keepalive\n\n"), "{text:?}");
    assert!(text.contains("[DONE]"), "{text:?}");
    let keepalive_at = text.find(": keepalive\n\n").unwrap();
    let done_at = text.rfind("[DONE]").unwrap();
    assert!(keepalive_at < done_at, "{text:?}");
}

#[tokio::test]
async fn p22_per_entry_timeout_ms_tool_entry_zero_and_override() {
    // Tool entry `timeout_ms = 0` = no deadline even with tool_run_ms = 100.
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\ntool_run_ms = 100\n[tools]\nmerge = \"all\"\n",
    );
    let plugin = install_plugin(&h, "entrytool", "entrytool1").await;
    configure_plugin(&h, &plugin, "ok").await;
    let echo = "local_entrytool__echo";
    let script = [
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_start","index":0,"id":"call_1","name":echo}),
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_delta","index":0,"arguments_delta":"{}"}),
        json!({"schema":"atomic-router.chat.event/v1","type":"finish","reason":"tool_calls"}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    support::script_surface("entrytool1", "chat", script);
    support::set_surface_delay("entrytool1", "tool", Duration::from_millis(400));
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE entries SET timeout_ms = 0 WHERE plugin_key = 'local:entrytool'",
        [],
    )
    .unwrap();
    drop(conn);
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [],
            "stream": true,
        }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    assert_eq!(
        status, 200,
        "zero entry timeout survives 400 ms tool: {text}"
    );
    assert!(text.contains("hello") && text.contains("[DONE]"), "{text}");

    // Positive tool entry timeout overrides tool_run_ms (50 ms beats 30 s).
    let h = Harness::start_with(
        "[timeouts]\nkeepalive_ms = 0\ntool_run_ms = 30000\n[tools]\nmerge = \"all\"\n",
    );
    let plugin = install_plugin(&h, "entrytool2", "entrytool2-1").await;
    configure_plugin(&h, &plugin, "ok").await;
    let echo = "local_entrytool2__echo";
    let script = [
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_start","index":0,"id":"call_1","name":echo}),
        json!({"schema":"atomic-router.chat.event/v1","type":"tool_call_delta","index":0,"arguments_delta":"{}"}),
        json!({"schema":"atomic-router.chat.event/v1","type":"finish","reason":"tool_calls"}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    support::script_surface("entrytool2-1", "chat", script);
    support::set_surface_delay("entrytool2-1", "tool", Duration::from_millis(400));
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.execute(
        "UPDATE entries SET timeout_ms = 50 WHERE plugin_key = 'local:entrytool2'",
        [],
    )
    .unwrap();
    drop(conn);
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [],
            "stream": true,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body = response.text().await.unwrap();
    assert!(body.contains("hello"), "{body}");
    let (_request, attempts) = wait_for_request(&h, &request_id).await;
    assert!(
        attempts
            .iter()
            .any(|a| a["kind"] == "tool" && a["status"] == "timeout"),
        "50 ms tool entry override must time out the tool attempt: {attempts:?}"
    );
}

#[tokio::test]
async fn p22_client_disconnect_records_499() {
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 1000\nfirst_event_ms = 30000\n");
    let plugin = install_plugin(&h, "disc", "disc1").await;
    configure_plugin(&h, &plugin, "stream_gap_3000").await;
    let (status, response) = post_stream(&h, "/v1/chat/completions", &[]).await;
    assert_eq!(status, 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    // Read the first chunk (first content frame) then drop the body.
    let mut response = response;
    let first = tokio::time::timeout(Duration::from_secs(5), response.chunk())
        .await
        .unwrap()
        .expect("chunk")
        .unwrap();
    assert!(!first.is_empty());
    drop(response);
    let (request, _) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "cancelled", "{request:?}");
    assert_eq!(request["http_status"], 499);
    assert_eq!(request["error_code"], "cancelled");
}

#[tokio::test]
async fn p22_nonstream_ms_deadline_three_envelopes() {
    for (index, path) in ["/v1/chat/completions", "/v1/responses", "/v1/messages"]
        .into_iter()
        .enumerate()
    {
        let h = Harness::start_with("[timeouts]\nnonstream_ms = 200\n");
        let upstream_id = format!("ns{index}");
        let plugin = install_plugin(&h, &format!("ns{index}"), &upstream_id).await;
        configure_plugin(&h, &plugin, "ok").await;
        support::set_surface_delay(&upstream_id, "chat", Duration::from_millis(700));
        let response = reqwest::Client::new()
            .post(h.data_url(path))
            .json(&body_for(path, false))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 504, "{path}");
        let request_id = header_str(&response, "x-request-id").unwrap();
        let body: Value = response.json().await.unwrap();
        match path {
            "/v1/messages" => {
                assert_eq!(body["type"], "error");
                assert_eq!(body["error"]["type"], "timeout_error", "{body}");
            }
            _ => {
                assert_eq!(body["error"]["code"], "timeout", "{body}");
                assert_eq!(body["error"]["type"], "timeout", "{body}");
            }
        }
        let (request, attempts) = wait_for_request(&h, &request_id).await;
        assert_eq!(request["status"], "error");
        assert_eq!(request["http_status"], 504);
        assert_eq!(request["error_code"], "timeout");
        assert_eq!(attempts[0]["status"], "timeout");
        assert!(
            attempts[0]["error_message"]
                .as_str()
                .unwrap()
                .contains("nonstream_ms")
        );
    }

    // Non-stream completing within nonstream_ms succeeds for all three formats.
    let h = Harness::start_with("[timeouts]\nnonstream_ms = 5000\n");
    let plugin = install_plugin(&h, "nsok", "nsok").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("nsok", "chat", Duration::from_millis(100));
    for path in ["/v1/chat/completions", "/v1/responses", "/v1/messages"] {
        let response = reqwest::Client::new()
            .post(h.data_url(path))
            .json(&body_for(path, false))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
    }
}

#[tokio::test]
async fn p22_audio_tts_audio_ms_timeout_and_usd_authoritative_cost() {
    // `/v1/audio/speech` (TTS, including aimlapi's `/v1/tts` path) is bound by `audio_ms`,
    // not `media_ms`; a slow audio_tts upstream times out with `deadline: audio_ms`.
    let h = Harness::start_with("[timeouts]\nkeepalive_ms = 0\naudio_ms = 150\nmedia_ms = 30000\n");
    let plugin = install_plugin(&h, "ttst", "ttst1").await;
    configure_plugin(&h, &plugin, "ok").await;
    support::set_surface_delay("ttst1", "audio_tts", Duration::from_millis(700));
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/speech"))
        .json(&json!({
            "model": "test-tts",
            "input": "hi",
            "voice": "alloy",
            "response_format": "wav",
        }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert_eq!(status, 504, "{body}");
    assert_eq!(body["error"]["code"], "timeout", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("audio_ms"),
        "{body}"
    );
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(attempts[0]["status"], "timeout");

    // `usd` is authoritative (D294): a model row priced `seconds + usd` that reports
    // `{seconds, usd}` bills the actual `usd` only, no seconds+usd double count.
    support::set_surface_delay("ttst1", "audio_tts", Duration::ZERO);
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        &format!("/models/{}/audio_tts/test-tts/price", pid(&plugin)),
        Some(json!({
            "price": {
                "currency": "USD",
                "rules": [
                    {"measure": "seconds", "rate": 0.00009, "per": 1.0},
                    {"measure": "usd", "rate": 1.0, "per": 1.0}
                ]
            }
        })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    support::script_surface(
        "ttst1",
        "audio_tts",
        json!({
            "schema": "atomic-router.audio_tts.response/v1",
            "audio_base64": "aGVsbG8=",
            "mime": "audio/wav",
            "usage": {
                "input_tokens": 0,
                "output_tokens": 0,
                "cached_input_tokens": 0,
                "measures": {"seconds": 1.5, "usd": 0.00003}
            }
        })
        .to_string(),
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/speech"))
        .json(&json!({
            "model": "test-tts",
            "input": "hi",
            "voice": "alloy",
            "response_format": "wav",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let _ = response.bytes().await.unwrap();
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    approx_value(&request["cost_usd"], 0.00003);
    approx_value(&attempts[0]["cost_usd"], 0.00003);
    approx_value(
        &attempt_usage_value(&attempts[0])["measures"]["usd"],
        0.00003,
    );
    approx_value(
        &attempt_usage_value(&attempts[0])["measures"]["seconds"],
        1.5,
    );

    // A media entry priced `[calls, usd]` that reports `{calls: 1, usd: 0.003}` bills the
    // actual `usd` only (`calls` is not charged on top).
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        &format!("/tools/{}/media/image/price", pid(&plugin)),
        Some(json!({
            "price": {
                "currency": "USD",
                "rules": [
                    {"measure": "calls", "rate": 0.01, "per": 1.0},
                    {"measure": "usd", "rate": 1.0, "per": 1.0}
                ]
            }
        })),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    support::script_surface(
        "ttst1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{"url": "https://example.test/x.jpg", "width": 1, "height": 1, "content_type": "image/jpeg"}]
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1, "usd": 0.003}}
        })
        .to_string(),
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "local_ttst__image", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let _ = response.bytes().await.unwrap();
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    approx_value(&request["cost_usd"], 0.003);
    approx_value(&attempts[0]["cost_usd"], 0.003);
}
