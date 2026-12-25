//! P20 (F7): ingress failure paths — realtime plain GET without an Upgrade header and
//! slot release, realtime pre-commit upstream close, post-commit peer close, images
//! invalid module envelope and media timeout, and the D203 budget model-first precheck
//! for `GET /v1/realtime?model=` and multipart `/v1/audio/transcriptions`.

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

async fn configure_ok(h: &Harness, plugin_id: &str) {
    let (status, body) = admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/settings/{}/api_key", pid(plugin_id)),
        Some(json!({ "value": API_KEY })),
    )
    .await;
    assert_eq!(status, 200, "set api_key failed: {body}");
}

fn db(h: &Harness) -> rusqlite::Connection {
    rusqlite::Connection::open(&h.database_path).expect("open db")
}

async fn wait_for_record(h: &Harness, id: &str) -> (Value, Vec<Value>) {
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let conn = db(h);
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM requests WHERE id = '{id}'"))
            .unwrap();
        let columns: Vec<String> = stmt.column_names().map(str::to_string).collect();
        let rows: Vec<serde_json::Map<String, Value>> = stmt
            .query_map([], |row| {
                let mut map = serde_json::Map::new();
                for (index, name) in columns.iter().enumerate() {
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
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        if let Some(request) = rows.into_iter().next() {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT * FROM request_attempts WHERE request_id = '{id}' ORDER BY attempt_index ASC"
                ))
                .unwrap();
            let columns: Vec<String> = stmt.column_names().map(str::to_string).collect();
            let attempts: Vec<Value> = stmt
                .query_map([], |row| {
                    let mut map = serde_json::Map::new();
                    for (index, name) in columns.iter().enumerate() {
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
                    Ok(Value::Object(map))
                })
                .unwrap()
                .map(|row| row.unwrap())
                .collect();
            return (Value::Object(request), attempts);
        }
        assert!(Instant::now() < deadline, "request record {id} not written");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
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
async fn p20_realtime_plain_get_without_upgrade_and_slot_release() {
    let h = Harness::start_with("[limits]\nmax_realtime_sessions = 1\n");
    let (plugin_id, _) = install_plugin(&h, "rtup", "rtup").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    // Plain GET without WebSocket upgrade headers → 400 invalid_request and no slot leak.
    let response = client
        .get(h.data_url("/v1/realtime?model=test-realtime"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("websocket upgrade required"),
        "{body}"
    );

    // Missing model query → 400 naming the field (before any upgrade check).
    let response = client.get(h.data_url("/v1/realtime")).send().await.unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("missing or empty `model`"),
        "{body}"
    );

    // Unknown model → 404 unknown_model.
    let response = client
        .get(h.data_url("/v1/realtime?model=nope/nope"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");

    // The single session slot was released by every rejected request: a WS upgrade now
    // succeeds (would be 503 overloaded if the slot leaked).
    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    ws.send(WsMessage::Close(Some(CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    })))
    .await
    .unwrap();
    let _ = next_ws(&mut ws).await;
}

#[tokio::test]
async fn p20_realtime_pre_commit_upstream_close_records_error() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "rtpre", "rtpre").await;
    configure_ok(&h, &plugin_id).await;
    // The upstream upgrades and immediately closes with no event.
    support::set_realtime_close("rtpre");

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
    assert_eq!(event["error"]["code"], "chain_exhausted");
    assert!(
        event["error"]["message"]
            .as_str()
            .unwrap()
            .contains("ended before the first event"),
        "{event}"
    );
    let (code, _) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1011);

    let (request, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(request["kind"], "realtime");
    assert_eq!(request["status"], "error");
    assert_eq!(request["error_code"], "chain_exhausted");
    assert_eq!(request["http_status"], 101);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "chain_exhausted");
    assert!(
        attempts[0]["error_message"]
            .as_str()
            .unwrap()
            .contains("ended before the first event"),
        "{}",
        attempts[0]
    );
}

#[tokio::test]
async fn p20_realtime_post_commit_peer_close_relays_event_and_sends_1000() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "rtpost", "rtpost").await;
    configure_ok(&h, &plugin_id).await;
    let event = r#"{"type":"session.created","session":{"id":"sess_1"}}"#;
    support::script_realtime("rtpost", &[event]);
    support::set_realtime_close("rtpost");

    let (mut ws, response) = connect_realtime(&h, "test-realtime").await;
    assert_eq!(response.status().as_u16(), 101);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();

    // The committed event is relayed verbatim, then the peer close maps to 1000
    // "peer closed" and an ok record.
    match next_ws(&mut ws).await {
        WsMessage::Text(text) => assert_eq!(text.to_string(), event),
        other => panic!("expected the relayed event, got {other:?}"),
    }
    let (code, reason) = close_code(next_ws(&mut ws).await);
    assert_eq!(code, 1000);
    assert_eq!(reason, "peer closed");

    let (request, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(request["status"], "ok");
    assert_eq!(request["http_status"], 101);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "ok");
}

#[tokio::test]
async fn p20_images_invalid_envelope_and_timeout_fail_cleanly() {
    // Invalid opaque module envelope (the module forwards a non-envelope upstream body).
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "imgenv", "imgenv").await;
    configure_ok(&h, &plugin_id).await;
    support::script_surface("imgenv", "media", "not json");
    let client = reqwest::Client::new();
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 502);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "chain_exhausted", "{body}");
    let (record, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(record["kind"], "image");
    assert_eq!(record["status"], "error");
    assert_eq!(record["error_code"], "chain_exhausted");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["status"], "error");
    assert!(record["media_output"].is_null());

    // Media timeout: the upstream delays past `timeouts.media_ms`.
    let h = Harness::start_with("[timeouts]\nmedia_ms = 100\n");
    let (plugin_id, _) = install_plugin(&h, "imgslo", "imgslo").await;
    configure_ok(&h, &plugin_id).await;
    support::set_surface_delay("imgslo", "media", Duration::from_millis(3000));
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 504);
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "timeout", "{body}");
    let (record, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(record["status"], "error");
    assert_eq!(record["error_code"], "timeout");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["error_code"], "timeout");
}

#[tokio::test]
async fn p20_budget_precheck_realtime_and_stt_multipart() {
    let h = Harness::start_with("[limits]\nbudget_usd = 0.001\nbudget_period = \"total\"\n");
    let (plugin_id, _) = install_plugin(&h, "budget2", "budget2").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    // Spend over the cap with a valid chat request.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    // Realtime: unknown model → 404 unknown_model; valid model → 429 budget_exceeded.
    let response = client
        .get(h.data_url("/v1/realtime?model=nope/nope"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model", "{body}");
    let response = client
        .get(h.data_url("/v1/realtime?model=test-realtime"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 429);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "budget_exceeded", "{body}");

    // STT multipart: `model` field in the multipart body is validated before the cap.
    let boundary = "p20boundary";
    let multipart = |model: &str| {
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFdata\r\n--{boundary}--\r\n"
        )
    };
    let send_stt = |model: &str| {
        let client = client.clone();
        let body = multipart(model);
        let h = &h;
        let boundary = boundary.to_string();
        async move {
            let response = client
                .post(h.data_url("/v1/audio/transcriptions"))
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body)
                .send()
                .await
                .unwrap();
            let status = response.status().as_u16();
            let body: Value = response.json().await.unwrap_or(Value::Null);
            (status, body)
        }
    };
    let (status, body) = send_stt("nope/nope").await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "unknown_model", "{body}");
    let (status, body) = send_stt("test-stt").await;
    assert_eq!(status, 429);
    assert_eq!(body["error"]["code"], "budget_exceeded", "{body}");

    // Multipart without a `model` field still falls through to budget_exceeded.
    let (status, body) = send_stt_odd_multipart(&h, boundary).await;
    assert_eq!(status, 429);
    assert_eq!(body["error"]["code"], "budget_exceeded", "{body}");
}

/// A multipart body whose `model` field has no separator (malformed edge) → no model.
async fn send_stt_odd_multipart(h: &Harness, boundary: &str) -> (u16, Value) {
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n--{boundary}--\r\n"
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/audio/transcriptions"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    (status, body)
}
