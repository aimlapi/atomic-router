//! D143 wire-format validation (`/v1/responses`, `/v1/messages`), `search_tool` prices and
//! `POST /v1/images/generations` (OpenAI Images → catalog media entry → record media_output).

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
    let mut out = String::new();
    for byte in plugin_id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    let (status, body) = admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/settings/{out}/api_key"),
        Some(json!({ "value": API_KEY })),
    )
    .await;
    assert_eq!(status, 200, "set api_key failed: {body}");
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

async fn wait_for_record(h: &Harness, id: &str) -> (Value, Vec<Value>) {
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

#[tokio::test]
async fn chat_shaped_body_to_responses_is_local_invalid_request() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "wire", "wire1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    // A Chat-Completions-shaped body sent to /v1/responses fails locally, naming `input`
    // and pointing at /v1/chat/completions; nothing is sent upstream and no record is made.
    let response = client
        .post(h.data_url("/v1/responses"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 16
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["type"], "invalid_request");
    assert_eq!(body["error"]["code"], "invalid_request");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("`input` is required for /v1/responses"),
        "{body}"
    );
    assert!(message.contains("/v1/chat/completions"), "{body}");
    assert_eq!(request_count(&h), 0);
    assert!(support::recorded_payloads("wire1", "chat").is_empty());

    // A valid Responses body with `input` works (string and array both accepted).
    for input in [json!("hi"), json!([{"role": "user", "content": "hi"}])] {
        let response = client
            .post(h.data_url("/v1/responses"))
            .json(&json!({"model": "test-chat", "input": input}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }

    // Missing messages on Chat and missing max_tokens on Anthropic are local 400s.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({"model": "test-chat"}))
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
            .contains("`messages`")
    );

    let response = client
        .post(h.data_url("/v1/messages"))
        .json(&json!({"model": "test-chat", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "invalid_request_error");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("max_tokens")
    );
}

#[tokio::test]
async fn images_generations_maps_media_entry_and_records_output() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "imgs", "imgs1").await;
    configure_ok(&h, &plugin_id).await;
    support::script_surface(
        "imgs1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{
                    "url": "https://v3b.fal.media/red-bicycle.jpg",
                    "width": 1024, "height": 1024, "content_type": "image/jpeg"
                }],
                "prompt": "a red bicycle"
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1, "usd": 0.003}}
        })
        .to_string(),
    );
    let client = reqwest::Client::new();
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({
            "model": "image",
            "prompt": "a red bicycle on a white background",
            "n": 2,
            "size": "512x512"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = response
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let body: Value = response.json().await.unwrap();
    assert!(body["created"].is_i64(), "{body}");
    assert_eq!(
        body["data"],
        json!([{"url": "https://v3b.fal.media/red-bicycle.jpg"}])
    );

    // The opaque media request carries the mapped fields.
    let payloads = support::recorded_payloads("imgs1", "media");
    assert_eq!(
        payloads,
        vec![json!({
            "schema": "atomic-router.opaque.request/v1",
            "arguments": {
                "prompt": "a red bicycle on a white background",
                "n": 2,
                "image_size": {"width": 512, "height": 512}
            }
        })]
    );

    let (record, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(record["kind"], "image");
    assert_eq!(record["wire_format"], "openai_images");
    assert_eq!(record["model"], "image");
    assert_eq!(record["status"], "ok");
    assert_eq!(record["http_status"], 200);
    assert_eq!(record["attempts"], 1);
    let media_output: Value =
        serde_json::from_str(record["media_output"].as_str().unwrap()).unwrap();
    assert_eq!(
        media_output,
        json!([{
            "url": "https://v3b.fal.media/red-bicycle.jpg",
            "kind": "image",
            "content_type": "image/jpeg",
            "width": 1024,
            "height": 1024
        }])
    );
    assert!((record["cost_usd"].as_f64().unwrap() - 0.01).abs() < 1e-12);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["kind"], "media");
    assert_eq!(attempts[0]["plugin_id"], plugin_id.as_str());
    assert_eq!(attempts[0]["entry"], "image");
    assert_eq!(attempts[0]["status"], "ok");
    assert!((attempts[0]["cost_usd"].as_f64().unwrap() - 0.01).abs() < 1e-12);

    // Admin record detail exposes media_output.
    let (status, detail) = admin_request(
        &h,
        reqwest::Method::GET,
        &format!("/records/{request_id}"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        detail["request"]["media_output"][0]["url"],
        "https://v3b.fal.media/red-bicycle.jpg"
    );
}

#[tokio::test]
async fn chat_tool_loop_media_entry_records_media_output() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "chatimg", "chatimg1").await;
    configure_ok(&h, &plugin_id).await;
    let image = "local_chatimg__image";
    support::script_surface(
        "chatimg1",
        "chat",
        json!({
            "schema": "atomic-router.chat.response/v1",
            "message": {"role": "assistant", "content": [
                {"type": "tool_call", "id": "call_i", "name": image,
                 "arguments": "{\"prompt\":\"cat\"}"}
            ]},
            "finish_reason": "tool_calls",
            "usage": {"input_tokens": 2, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}}
        })
        .to_string(),
    );
    support::script_surface(
        "chatimg1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{"url": "https://v3b.fal.media/chat-loop.jpg"}]
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "draw a cat"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let request_id = response
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let (record, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(record["status"], "ok");
    assert_eq!(record["tool_rounds"], 1);
    let media_output: Value =
        serde_json::from_str(record["media_output"].as_str().unwrap()).unwrap();
    assert_eq!(
        media_output[0]["url"],
        "https://v3b.fal.media/chat-loop.jpg"
    );
    assert_eq!(media_output[0]["kind"], "image");
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[1]["kind"], "media");
    assert_eq!(attempts[1]["entry"], "image");
}

#[tokio::test]
async fn images_generations_validation_and_failures() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "imge", "imge1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    // Missing prompt → 400 invalid_request, no record.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(request_count(&h), 0);

    // A tool entry is not a media entry.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "echo", "prompt": "x"}))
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
            .contains("media entry")
    );

    // Unknown model → 404 unknown_model.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "nope", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");

    // Only response_format=url is supported.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image", "prompt": "x", "response_format": "b64_json"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");

    // Media entry is_error → 502 provider_error with the entry's error, recorded.
    support::script_surface(
        "imge1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": "{\"error\":{\"code\":\"invalid_request\",\"message\":\"bad prompt\"}}"}],
            "is_error": true,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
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
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["message"], "bad prompt");
    let (record, attempts) = wait_for_record(&h, &request_id).await;
    assert_eq!(record["kind"], "image");
    assert_eq!(record["status"], "error");
    assert_eq!(record["error_code"], "invalid_request");
    assert!(record["media_output"].is_null());
    assert_eq!(attempts[0]["status"], "error");
    assert_eq!(attempts[0]["error_code"], "invalid_request");

    // An opaque response with no image URL is a protocol failure.
    support::script_surface(
        "imge1",
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": "{\"text\":\"no image\"}"}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        })
        .to_string(),
    );
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image", "prompt": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 502);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "chain_exhausted");
}
