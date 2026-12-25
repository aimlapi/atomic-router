//! P5 named tests (spec/implementation-plan.md "Test plan — named cases") plus coverage
//! extras for decisions, audio, embeddings and realtime sessions.

mod harness;
mod support;

use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use harness::Harness;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const API_KEY: &str = "test-key";

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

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

async fn configure_ok(h: &Harness, plugin_id: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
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

fn attempt_usage(attempt: &Value) -> Value {
    serde_json::from_str(
        attempt["usage"]
            .as_str()
            .expect("usage column is JSON text"),
    )
    .expect("usage column JSON")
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

async fn connect_realtime(
    h: &Harness,
    model: &str,
) -> (
    Ws,
    tokio_tungstenite::tungstenite::http::Response<Option<Vec<u8>>>,
) {
    let url = format!("ws://{}/v1/realtime?model={}", h.data_addr, model);
    tokio_tungstenite::connect_async(url)
        .await
        .expect("connect realtime")
}

async fn next_ws(ws: &mut Ws) -> WsMessage {
    match tokio::time::timeout(harness::ready_timeout(), ws.next()).await {
        Ok(Some(Ok(message))) => message,
        other => panic!("expected a websocket message, got {other:?}"),
    }
}

async fn next_text(ws: &mut Ws) -> String {
    match next_ws(ws).await {
        WsMessage::Text(text) => text.to_string(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

async fn close_ws(ws: &mut Ws) {
    ws.send(WsMessage::Close(Some(CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    })))
    .await
    .expect("send close");
}

fn close_code(message: WsMessage) -> (u16, String) {
    match message {
        WsMessage::Close(Some(frame)) => (u16::from(frame.code), frame.reason.to_string()),
        other => panic!("expected a close frame, got {other:?}"),
    }
}

fn error_event(message: WsMessage) -> Value {
    match message {
        WsMessage::Text(text) => serde_json::from_str(&text).expect("error event is JSON"),
        other => panic!("expected a text error event, got {other:?}"),
    }
}

#[tokio::test]
async fn p5_decisions_route() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "decide", "d1").await;
    configure_ok(&h, &plugin_id).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({
            "model": "test-decide",
            "state": {"balance": 10},
            "questions": [{
                "id": "q1",
                "prompt": "approve?",
                "options": [{"value": "yes", "description": "Y"}, {"value": "no"}],
            }],
            "extra_top": {"kept": true},
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert!(body.get("schema").is_none());
    assert_eq!(body["answers"], json!([]));
    assert_eq!(body["usage"]["measures"]["requests"], 1);
    assert_eq!(body["extra_top"], json!({"kept": true}));

    // The module payload is the normalized envelope without `model` (D92).
    let payloads = support::recorded_payloads("d1", "decision");
    assert_eq!(payloads.len(), 1);
    let sent = &payloads[0];
    assert_eq!(sent["schema"], "atomic-router.decision.request/v1");
    assert!(sent.get("model").is_none());
    assert_eq!(sent["state"], json!({"balance": 10}));
    assert_eq!(sent["questions"][0]["id"], "q1");
    assert_eq!(sent["extensions"], json!({"extra_top": {"kept": true}}));

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["kind"], "decision");
    assert_eq!(request["wire_format"], "decisions");
    assert_eq!(request["model"], "test-decide");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["attempts"], 1);
    approx(&request["cost_usd"], 0.01);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["provider_model"], "test-decide");
    assert_eq!(attempts[0]["status"], "ok");
    approx(&attempt_usage(&attempts[0])["measures"]["requests"], 1.0);
    approx(&attempts[0]["cost_usd"], 0.01);

    // Missing model → 400 invalid_request in the Decisions envelope.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({"state": {}, "questions": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    assert!(header_str(&response, "x-request-id").is_some());
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert!(body["error"].get("type").is_none());

    // Wrong-surface model name → 404 unknown_model.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({"model": "test-chat", "state": {}, "questions": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");

    // Bad content type → 415 in the Decisions envelope.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .header("content-type", "text/plain")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 415);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unsupported_media_type");
}

#[tokio::test]
async fn p5_embeddings_route() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "embed", "e1").await;
    configure_ok(&h, &plugin_id).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({
            "model": "test-embed",
            "input": "hello",
            "dimensions": 2,
            "encoding_format": "float",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["object"], "list");
    assert_eq!(body["data"][0]["object"], "embedding");
    assert_eq!(body["data"][0]["embedding"], json!([0.1, 0.2]));
    assert_eq!(body["data"][0]["index"], 0);
    assert_eq!(body["model"], "test-embed");
    assert_eq!(body["usage"]["prompt_tokens"], 1);
    assert_eq!(body["usage"]["total_tokens"], 1);

    let payloads = support::recorded_payloads("e1", "embedding");
    assert_eq!(payloads.len(), 1);
    let sent = &payloads[0];
    assert_eq!(sent["schema"], "atomic-router.embedding.request/v1");
    assert!(sent.get("model").is_none());
    assert_eq!(sent["input"], json!(["hello"]));
    assert_eq!(sent["dimensions"], 2);
    assert!(sent.get("extensions").is_none());

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["kind"], "embedding");
    assert_eq!(request["wire_format"], "openai_embeddings");
    assert_eq!(request["model"], "test-embed");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    assert_eq!(request["tokens_in"], 1);
    approx(&request["cost_usd"], 0.001);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["kind"], "model");
    assert_eq!(attempts[0]["provider_model"], "test-embed");
    assert_eq!(attempts[0]["tokens_in"], 1);
    approx(&attempts[0]["cost_usd"], 0.001);

    // Array input, null dimensions and an extension re-emitted on the response.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-embed", "input": ["a", "b"], "custom": 7}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["custom"], 7);
    let sent = &support::recorded_payloads("e1", "embedding")[1];
    assert_eq!(sent["input"], json!(["a", "b"]));
    assert!(sent["dimensions"].is_null());
    assert_eq!(sent["extensions"], json!({"custom": 7}));

    // Missing model → 400 invalid_request in the OpenAI envelope.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"input": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["type"], "invalid_request");
}

#[tokio::test]
async fn p5_audio_routes() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "audio", "a1").await;
    configure_ok(&h, &plugin_id).await;

    // TTS: module audio bytes come back raw with the mime as Content-Type.
    support::script_surface(
        "a1",
        "audio_tts",
        json!({
            "schema": "atomic-router.audio_tts.response/v1",
            "audio_base64": "aGVsbG8=",
            "mime": "audio/wav",
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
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
    assert_eq!(
        header_str(&response, "content-type").as_deref(),
        Some("audio/wav")
    );
    let bytes = response.bytes().await.unwrap();
    assert_eq!(&bytes[..], b"hello");

    let payloads = support::recorded_payloads("a1", "audio_tts");
    assert_eq!(payloads.len(), 1);
    let sent = &payloads[0];
    assert_eq!(sent["schema"], "atomic-router.audio_tts.request/v1");
    assert!(sent.get("model").is_none());
    assert_eq!(sent["input"], "hi");
    assert_eq!(sent["voice"], "alloy");
    assert_eq!(sent["format"], "wav");
    assert_eq!(sent["speed"], 1.0);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["kind"], "audio_tts");
    assert_eq!(request["wire_format"], "openai_audio");
    assert_eq!(request["model"], "test-tts");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 200);
    approx(&request["cost_usd"], 0.01);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["kind"], "model");
    approx(&attempt_usage(&attempts[0])["measures"]["seconds"], 1.0);
    approx(&attempts[0]["cost_usd"], 0.01);

    // STT: multipart audio file → normalized audio_base64 + mime; response JSON text.
    support::script_surface(
        "a1",
        "audio_stt",
        json!({
            "schema": "atomic-router.audio_stt.response/v1",
            "text": "transcribed words",
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
        })
        .to_string(),
    );
    let boundary = "----atomicRouterBoundary7MA4YWxkTrZu0gW";
    let mut multipart = Vec::new();
    multipart.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ntest-stt\r\n"
        )
        .as_bytes(),
    );
    multipart.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n")
            .as_bytes(),
    );
    multipart.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    multipart.extend_from_slice(b"RIFFdata");
    multipart.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/transcriptions"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(multipart)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").expect("X-Request-Id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body, json!({"text": "transcribed words"}));

    let payloads = support::recorded_payloads("a1", "audio_stt");
    assert_eq!(payloads.len(), 1);
    let sent = &payloads[0];
    assert_eq!(sent["schema"], "atomic-router.audio_stt.request/v1");
    assert_eq!(sent["audio_base64"], "UklGRmRhdGE=");
    assert_eq!(sent["mime"], "audio/wav");
    assert_eq!(sent["language"], "en");
    assert!(sent["prompt"].is_null());

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["kind"], "audio_stt");
    assert_eq!(request["wire_format"], "openai_audio");
    assert_eq!(request["model"], "test-stt");
    assert_eq!(request["status"], "ok");
    approx(&request["cost_usd"], 0.01);
    approx(&attempt_usage(&attempts[0])["measures"]["seconds"], 1.0);

    // Wrong content types → 415 OpenAI envelope.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/speech"))
        .header("content-type", "text/plain")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 415);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unsupported_media_type");
    assert_eq!(body["error"]["type"], "unsupported_media_type");

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/transcriptions"))
        .json(&json!({"model": "test-stt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 415);
}

#[tokio::test]
async fn p5_realtime_session() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "rt", "rt1").await;
    configure_ok(&h, &plugin_id).await;
    let greeting = r#"{"type":"session.created","session":{"id":"sess_1"}}"#;
    let update = r#"{"type":"session.updated","session":{"modalities":["text"]}}"#;
    support::script_realtime("rt1", &[greeting, update]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id on the 101 response")
        .to_string();
    assert!(!request_id.is_empty());

    // Event relay: OpenAI Realtime server events cross verbatim.
    assert_eq!(next_text(&mut ws).await, greeting);
    assert_eq!(next_text(&mut ws).await, update);

    // Keep the committed session alive past one whole second for the seconds measure.
    tokio::time::sleep(Duration::from_millis(1150)).await;

    close_ws(&mut ws).await;
    let (code, _reason) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["id"], request_id);
    assert_eq!(request["kind"], "realtime");
    assert_eq!(request["wire_format"], "openai_realtime");
    assert_eq!(request["model"], "test-realtime");
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 101);
    assert_eq!(request["attempts"], 1);
    assert!(request["latency_ms"].as_i64().unwrap() >= 1000);
    assert_eq!(attempts.len(), 1);
    let attempt = &attempts[0];
    assert_eq!(attempt["attempt_index"], 0);
    assert_eq!(attempt["kind"], "model");
    assert_eq!(attempt["plugin_id"], plugin_id.as_str());
    assert_eq!(attempt["provider_model"], "test-realtime");
    assert_eq!(attempt["status"], "ok");
    assert!(attempt["http_status"].is_null());
    assert!(attempt["latency_ms"].as_i64().unwrap() >= 1000);
    let seconds = attempt_usage(attempt)["measures"]["seconds"]
        .as_f64()
        .unwrap();
    assert!(seconds >= 1.0, "seconds: {seconds}");
    approx(&attempt["cost_usd"], seconds * 0.01);
    approx(&request["cost_usd"], seconds * 0.01);
}

#[tokio::test]
async fn p5_realtime_rejects() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "rt", "rtr").await;
    configure_ok(&h, &plugin_id).await;

    // Missing model → 400 invalid_request (OpenAI envelope + X-Request-Id).
    let response = reqwest::Client::new()
        .get(h.data_url("/v1/realtime"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    assert!(header_str(&response, "x-request-id").is_some());
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["type"], "invalid_request");

    let response = reqwest::Client::new()
        .get(h.data_url("/v1/realtime?model="))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);

    // Unknown model → 404 unknown_model.
    let response = reqwest::Client::new()
        .get(h.data_url("/v1/realtime?model=nope"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");

    // 16 sessions open; the 17th is rejected before upgrade with 503 overloaded.
    let mut sockets = Vec::new();
    for index in 0..16 {
        let (ws, response) = connect_realtime(&h, "test-realtime").await;
        assert_eq!(response.status().as_u16(), 101, "session {index}");
        sockets.push(ws);
    }
    let error = tokio_tungstenite::connect_async(format!(
        "ws://{}/v1/realtime?model=test-realtime",
        h.data_addr
    ))
    .await
    .expect_err("17th session must be rejected");
    match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status().as_u16(), 503);
            assert!(response.headers().get("x-request-id").is_some());
            let body = response.body().as_ref().expect("error body");
            let value: Value = serde_json::from_slice(body).expect("JSON error envelope");
            assert_eq!(value["error"]["code"], "overloaded");
            assert_eq!(value["error"]["type"], "overloaded");
            assert!(
                value["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("max_realtime_sessions")
            );
        }
        other => panic!("expected an HTTP rejection, got {other:?}"),
    }
    drop(sockets);
}

#[tokio::test]
async fn p5_realtime_precommit_failure() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "rta").await;
    configure_ok(&h, &alpha).await;
    let (beta, _) = install_plugin(&h, "beta", "rtb").await;
    configure_ok(&h, &beta).await;
    // Both plugins' upstream realtime WS is broken (404 from the fake upstream).
    let broken = format!("{}/broken", support::base_url());
    set_setting(&h, &alpha, "upstream_url", json!(broken)).await;
    set_setting(&h, &beta, "upstream_url", json!(broken)).await;

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();

    let event = error_event(next_ws(&mut ws).await);
    assert_eq!(event["type"], "error");
    assert_eq!(event["error"]["type"], "server_error");
    assert_eq!(event["error"]["code"], "upstream_error");
    assert!(!event["error"]["message"].as_str().unwrap().is_empty());
    let (code, _) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1011);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["kind"], "realtime");
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 101);
    assert_eq!(request["error_code"], "upstream_error");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    for (index, attempt) in attempts.iter().enumerate() {
        assert_eq!(attempt["attempt_index"], index as i64);
        assert_eq!(attempt["kind"], "model");
        assert_eq!(attempt["provider_model"], "test-realtime");
        assert_eq!(attempt["status"], "error");
        assert_eq!(attempt["http_status"], 502);
        assert_eq!(attempt["error_code"], "upstream_error");
        // The host surfaces the upgrade refusal's status text (404 Not Found).
        assert!(
            attempt["error_message"]
                .as_str()
                .unwrap()
                .contains("404 Not Found"),
            "{}",
            attempt["error_message"]
        );
        assert!(
            attempt_usage(attempt)["measures"]
                .as_object()
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn p5_realtime_upgrade_refusal_body_surfaces() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "rtref").await;
    configure_ok(&h, &alpha).await;
    support::set_realtime_refusal(
        "rtref",
        403,
        r#"{"error":{"message":"Realtime sessions are available to accounts with at least $10 of completed payments, the first one at least 24 hours old or verified.","type":"invalid_request_error","param":null,"code":"realtime_not_eligible"}}"#,
    );

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();

    let event = error_event(next_ws(&mut ws).await);
    assert_eq!(event["type"], "error");
    assert_eq!(event["error"]["code"], "upstream_error");
    let message = event["error"]["message"].as_str().expect("message");
    assert!(message.contains("403 Forbidden"), "{message}");
    // D227: provider error text is sanitized and capped at 200 chars, so only the leading
    // part of the upstream refusal body survives.
    assert!(
        message.contains("at least $10 of completed payments"),
        "{message}"
    );
    assert!(message.chars().count() <= 200, "{message}");
    let (code, _) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1011);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(attempts.len(), 1);
    let recorded = attempts[0]["error_message"].as_str().expect("message");
    assert!(recorded.contains("403 Forbidden"), "{recorded}");
    assert!(
        recorded.contains("at least $10 of completed payments"),
        "{recorded}"
    );
    assert!(recorded.chars().count() <= 200, "{recorded}");
    assert!(
        recorded.contains("at least $10 of completed payments"),
        "{recorded}"
    );
}

#[tokio::test]
async fn p5_realtime_usage() {
    let h = Harness::start();
    let (plugin_id, _base) = install_plugin(&h, "rt", "rtu").await;
    configure_ok(&h, &plugin_id).await;
    let created = r#"{"type":"session.created","session":{"id":"sess_1"}}"#;
    let done1 = r#"{"type":"response.done","response":{"usage":{"input_tokens":10,"output_tokens":4,"input_token_details":{"cached_tokens":3}}}}"#;
    let done2 = r#"{"type":"response.done","response":{"usage":{"input_tokens":5,"output_tokens":2,"input_token_details":{"cached_tokens":1}}}}"#;
    support::script_realtime("rtu", &[created, done1, done2]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();

    assert_eq!(next_text(&mut ws).await, created);
    assert_eq!(next_text(&mut ws).await, done1);
    assert_eq!(next_text(&mut ws).await, done2);

    close_ws(&mut ws).await;
    let _ = next_ws(&mut ws).await;

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tokens_in"], 11); // (10 - 3) + (5 - 1)
    assert_eq!(request["cached_tokens_in"], 4);
    assert_eq!(request["tokens_out"], 6);
    assert_eq!(attempts.len(), 1);
    let attempt = &attempts[0];
    assert_eq!(attempt["tokens_in"], 11);
    assert_eq!(attempt["cached_tokens_in"], 4);
    assert_eq!(attempt["tokens_out"], 6);
    let seconds = attempt_usage(attempt)["measures"]["seconds"]
        .as_f64()
        .unwrap();
    assert!(seconds >= 0.0);
    approx(&attempt["cost_usd"], seconds * 0.01);
}

// ---------------------------------------------------------------------------------------
// Extra coverage
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn p5_surfaces_attempt_timeout_failover() {
    let h = Harness::start_with("[timeouts]\ndecision_ms = 100\n");
    let (alpha, _) = install_plugin(&h, "alpha", "dec_a").await;
    configure_ok(&h, &alpha).await;
    let (beta, _) = install_plugin(&h, "beta", "dec_b").await;
    configure_ok(&h, &beta).await;
    support::set_surface_delay("dec_a", "decision", Duration::from_millis(3000));

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({"model": "test-decide", "state": {}, "questions": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "timeout");
    assert!(attempts[0]["http_status"].is_null());
    assert_eq!(attempts[0]["error_code"], "timeout");
    assert!(
        attempts[0]["error_message"]
            .as_str()
            .unwrap()
            .contains("decision_ms")
    );
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
    approx(&attempts[1]["cost_usd"], 0.01);
}

#[tokio::test]
async fn p5_surfaces_total_deadline() {
    let h = Harness::start_with("[timeouts]\ntotal_ms = 60\n");
    let (plugin_id, _) = install_plugin(&h, "slow", "dec_slow").await;
    configure_ok(&h, &plugin_id).await;
    support::set_surface_delay("dec_slow", "decision", Duration::from_millis(3000));

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({"model": "test-decide", "state": {}, "questions": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 504);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "timeout");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 504);
    assert_eq!(request["error_code"], "timeout");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "timeout");
    assert_eq!(attempts[0]["error_code"], "timeout");
    assert!(
        attempts[0]["error_message"]
            .as_str()
            .unwrap()
            .contains("total_ms")
    );
}

#[tokio::test]
async fn p5_realtime_open_timeout() {
    let h = Harness::start_with("[timeouts]\nfirst_event_ms = 1000\n");
    let (plugin_id, _) = install_plugin(&h, "rt", "rto").await;
    configure_ok(&h, &plugin_id).await;

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();

    let event = error_event(next_ws(&mut ws).await);
    assert_eq!(event["type"], "error");
    assert_eq!(event["error"]["code"], "timeout");
    assert!(
        event["error"]["message"]
            .as_str()
            .unwrap()
            .contains("first_event_ms")
    );
    let (code, _) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1011);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "error");
    assert_eq!(request["http_status"], 101);
    assert_eq!(request["error_code"], "timeout");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "timeout");
    assert!(attempts[0]["http_status"].is_null());
    assert_eq!(attempts[0]["error_code"], "timeout");
}

#[tokio::test]
async fn p5_realtime_idle_close() {
    let h = Harness::start_with("[timeouts]\nrealtime_idle_s = 3\n");
    let (plugin_id, _) = install_plugin(&h, "rt", "rti").await;
    configure_ok(&h, &plugin_id).await;
    let created = r#"{"type":"session.created","session":{"id":"sess_idle"}}"#;
    support::script_realtime("rti", &[created]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(next_text(&mut ws).await, created);
    let (code, reason) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);
    assert!(reason.contains("idle"), "reason: {reason}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(attempts[0]["status"], "ok");
}

#[tokio::test]
async fn p5_realtime_max_close() {
    let h = Harness::start_with("[timeouts]\nrealtime_max_s = 3\n");
    let (plugin_id, _) = install_plugin(&h, "rt", "rtm").await;
    configure_ok(&h, &plugin_id).await;
    let created = r#"{"type":"session.created","session":{"id":"sess_max"}}"#;
    support::script_realtime("rtm", &[created]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    assert_eq!(next_text(&mut ws).await, created);
    let (code, reason) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);
    assert!(reason.contains("max"), "reason: {reason}");

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(attempts[0]["status"], "ok");
}

#[tokio::test]
async fn p5_realtime_client_close_before_commit() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "rt", "rtc").await;
    configure_ok(&h, &plugin_id).await;
    // The upstream greeting arrives late: the client closes before the first server event.
    support::set_surface_delay("rtc", "realtime", Duration::from_millis(3000));
    support::script_realtime(
        "rtc",
        &[r#"{"type":"session.created","session":{"id":"s_late"}}"#],
    );

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    close_ws(&mut ws).await;
    let (code, _) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "cancelled");
    assert_eq!(request["http_status"], 101);
    assert_eq!(request["error_code"], "cancelled");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "cancelled");
    assert_eq!(attempts[0]["error_code"], "cancelled");
}

#[tokio::test]
async fn p5_audio_stt_missing_file_and_bad_json() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "audio", "a2").await;
    configure_ok(&h, &plugin_id).await;

    // Invalid JSON body → 400 invalid_request in the OpenAI envelope.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-embed", "input": {"bad": true}}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");

    // Multipart without a file → 400 invalid_request.
    let boundary = "----noFileBoundary";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ntest-stt\r\n--{boundary}--\r\n"
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/transcriptions"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(multipart)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
}

#[tokio::test]
async fn p5_realtime_usage_clamp_first_event() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "rt", "rtc2").await;
    configure_ok(&h, &plugin_id).await;
    // A response.done as the very first (commit) event, with cached_tokens > input_tokens.
    let done = r#"{"type":"response.done","response":{"usage":{"input_tokens":2,"output_tokens":1,"input_token_details":{"cached_tokens":5}}}}"#;
    support::script_realtime("rtc2", &[done]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    assert_eq!(next_text(&mut ws).await, done);
    close_ws(&mut ws).await;
    let _ = next_ws(&mut ws).await;

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["tokens_in"], 0); // 2 - 5 clamped to 0
    assert_eq!(request["cached_tokens_in"], 5);
    assert_eq!(request["tokens_out"], 1);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["tokens_in"], 0);
    assert_eq!(attempts[0]["cached_tokens_in"], 5);
    assert_eq!(attempts[0]["tokens_out"], 1);
}

#[tokio::test]
async fn p5_surfaces_protocol_failure_failover() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "dec_pa").await;
    configure_ok(&h, &alpha).await;
    let (beta, _) = install_plugin(&h, "beta", "dec_pb").await;
    configure_ok(&h, &beta).await;
    // Alpha returns an envelope with the wrong schema → protocol failure → failover.
    support::script_surface(
        "dec_pa",
        "decision",
        json!({"schema": "not-a-decision-response"}).to_string(),
    );

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/decisions"))
        .json(&json!({"model": "test-decide", "state": {}, "questions": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let request_id = header_str(&response, "x-request-id").unwrap();
    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["attempts"], 2);
    assert_eq!(attempts[0]["plugin_id"], alpha.as_str());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "chain_exhausted");
    assert_eq!(attempts[1]["plugin_id"], beta.as_str());
    assert_eq!(attempts[1]["status"], "ok");
}

#[tokio::test]
async fn p5_audio_stt_missing_model() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "audio", "a3").await;
    configure_ok(&h, &plugin_id).await;

    let boundary = "----noModelBoundary";
    let mut multipart = Vec::new();
    multipart.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    multipart.extend_from_slice(b"RIFFdata");
    multipart.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/transcriptions"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(multipart)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
}

#[tokio::test]
async fn p5_realtime_client_event_relay() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "rt", "rte").await;
    configure_ok(&h, &plugin_id).await;
    let created = r#"{"type":"session.created","session":{"id":"sess_echo"}}"#;
    support::script_realtime("rte", &[created]);

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    assert_eq!(next_text(&mut ws).await, created);

    // Client -> module -> upstream -> module -> client: the fake upstream echoes.
    let client_event = r#"{"type":"conversation.item.create","item":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#;
    ws.send(WsMessage::Text(client_event.into()))
        .await
        .expect("send client event");
    assert_eq!(next_text(&mut ws).await, client_event);

    close_ws(&mut ws).await;
    let (code, _reason) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);

    let (request, attempts) = wait_for_request(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(attempts[0]["status"], "ok");
}
