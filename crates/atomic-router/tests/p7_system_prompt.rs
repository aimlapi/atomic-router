//! P7: system-prompt injection (D129) — the router instruction is the first system message
//! on every chat request in all client formats and tool-loop rounds; config overrides and
//! idempotency; other surfaces carry no system prompt.

mod harness;
mod support;

use harness::{Harness, base_config, run_config};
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

async fn configure_ok(h: &Harness, plugin_id: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
}

fn message_text(message: &Value) -> String {
    message["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

/// Asserts the injection is `messages[0]` and appears exactly once in the request.
fn assert_first_system(payload: &Value, instruction: &str) {
    let messages = payload["messages"].as_array().expect("messages array");
    assert_eq!(messages[0]["role"], "system", "{payload}");
    assert_eq!(message_text(&messages[0]), instruction, "{payload}");
    let copies = messages
        .iter()
        .filter(|message| message_text(message).starts_with(instruction))
        .count();
    assert_eq!(copies, 1, "instruction must appear once: {payload}");
}

fn default_instruction(h: &Harness) -> String {
    atomic_router_config::schema::default_system_prompt_text(&format!("http://{}/mcp", h.mcp_addr))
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

fn chat_request(stream: bool) -> Value {
    json!({
        "model": "test-chat",
        "stream": stream,
        "messages": [
            {"role": "system", "content": "be brief"},
            {"role": "user", "content": "hi"}
        ],
    })
}

fn responses_request(stream: bool) -> Value {
    json!({
        "model": "test-chat",
        "stream": stream,
        "instructions": "be brief",
        "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}],
    })
}

fn anthropic_request(stream: bool) -> Value {
    json!({
        "model": "test-chat",
        "stream": stream,
        "max_tokens": 64,
        "system": "be brief",
        "messages": [{"role": "user", "content": "hi"}],
    })
}

#[tokio::test]
async fn p7_system_prompt_every_client_format_stream_and_non_stream() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "spfmt", "spfmt1").await;
    configure_ok(&h, &plugin_id).await;
    let instruction = default_instruction(&h);
    assert!(instruction.len() <= 400, "default instruction too long");
    assert!(instruction.contains(&format!("http://{}/mcp", h.mcp_addr)));

    let client = reqwest::Client::new();
    type BodyBuilder = fn(bool) -> Value;
    let routes: [(&str, BodyBuilder); 3] = [
        ("/v1/chat/completions", chat_request),
        ("/v1/responses", responses_request),
        ("/v1/messages", anthropic_request),
    ];
    let mut expected_payloads = 0usize;
    for stream in [false, true] {
        for &(path, body) in &routes {
            let response = client
                .post(h.data_url(path))
                .json(&body(stream))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{path} stream={stream}");
            if stream {
                let text = response.text().await.unwrap();
                assert!(text.contains("hello"), "{path}: {text}");
            } else {
                let body: Value = response.json().await.unwrap();
                assert!(body.is_object(), "{path}: {body}");
            }
            expected_payloads += 1;
            let payloads = support::recorded_payloads("spfmt1", "chat");
            assert_eq!(payloads.len(), expected_payloads, "{path} stream={stream}");
            let sent = payloads.last().unwrap();
            assert_eq!(sent["stream"], stream, "{path} stream={stream}");
            assert_first_system(sent, &instruction);
            // The client-provided system/developer message comes right after the injection,
            // before the user turn.
            let messages = sent["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3, "{path} stream={stream}: {sent}");
            assert_eq!(messages[1]["role"], "system", "{path}");
            assert_eq!(message_text(&messages[1]), "be brief", "{path}");
            assert_eq!(messages[2]["role"], "user", "{path}");
            assert_eq!(message_text(&messages[2]), "hi", "{path}");
        }
    }
}

#[tokio::test]
async fn p7_system_prompt_disabled() {
    let h = Harness::start_with("[system_prompt]\nenabled = false\n");
    let (plugin_id, _) = install_plugin(&h, "spoff", "spoff1").await;
    configure_ok(&h, &plugin_id).await;

    let client = reqwest::Client::new();
    let bodies: [(&str, Value); 3] = [
        (
            "/v1/chat/completions",
            json!({"model": "test-chat", "messages": [{"role": "user", "content": "hi"}]}),
        ),
        (
            "/v1/responses",
            json!({"model": "test-chat",
                   "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}]}),
        ),
        (
            "/v1/messages",
            json!({"model": "test-chat", "max_tokens": 64,
                   "messages": [{"role": "user", "content": "hi"}]}),
        ),
    ];
    for (path, body) in bodies {
        let response = client
            .post(h.data_url(path))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.text().await.unwrap();
    }
    let payloads = support::recorded_payloads("spoff1", "chat");
    assert_eq!(payloads.len(), 3);
    for payload in &payloads {
        let messages = payload["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1, "{payload}");
        assert_eq!(messages[0]["role"], "user", "{payload}");
        assert_eq!(message_text(&messages[0]), "hi", "{payload}");
        assert!(
            !payload.to_string().contains("routed through atomic-router"),
            "{payload}"
        );
    }
}

#[tokio::test]
async fn p7_system_prompt_custom_text() {
    let custom = "Follow the router's MCP server instructions.";
    let h = Harness::start_with(&format!("[system_prompt]\ntext = \"{custom}\"\n"));
    let (plugin_id, _) = install_plugin(&h, "spcust", "spcust1").await;
    configure_ok(&h, &plugin_id).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spcust1", "chat");
    assert_eq!(payloads.len(), 1);
    assert_first_system(&payloads[0], custom);
    assert!(
        !payloads[0]
            .to_string()
            .contains("routed through atomic-router"),
        "{payloads:?}"
    );
}

#[tokio::test]
async fn p7_system_prompt_mcp_url_override() {
    let url = "http://127.0.0.1:9999/mcp";
    let h = Harness::start_with(&format!("[system_prompt]\nmcp_url = \"{url}\"\n"));
    let (plugin_id, _) = install_plugin(&h, "spurl", "spurl1").await;
    configure_ok(&h, &plugin_id).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spurl1", "chat");
    assert_eq!(payloads.len(), 1);
    let expected = atomic_router_config::schema::default_system_prompt_text(url);
    assert_first_system(&payloads[0], &expected);
    assert!(
        !payloads[0].to_string().contains(&h.mcp_addr),
        "the override replaces the derived endpoint: {}",
        payloads[0]
    );
}

#[tokio::test]
async fn p7_system_prompt_wildcard_mcp_listener_maps_to_loopback() {
    let home = tempfile::tempdir().unwrap();
    let managed_dir = home.path().join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let config_path = home.path().join("config.toml");
    let config = format!(
        "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"0.0.0.0:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n",
        database_path.display(),
        managed_dir.display()
    );
    std::fs::write(&config_path, config).unwrap();
    let h = Harness::spawn(home, managed_dir, database_path, config_path);
    let (plugin_id, _) = install_plugin(&h, "spwild", "spwild1").await;
    configure_ok(&h, &plugin_id).await;

    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spwild1", "chat");
    assert_eq!(payloads.len(), 1);
    let port = h
        .mcp_addr
        .rsplit_once(':')
        .map(|(_, port)| port)
        .expect("mcp addr has a port");
    let expected_url = format!("http://127.0.0.1:{port}/mcp");
    let expected = atomic_router_config::schema::default_system_prompt_text(&expected_url);
    assert_first_system(&payloads[0], &expected);
    assert!(
        !payloads[0].to_string().contains("0.0.0.0"),
        "wildcard host must map to loopback: {}",
        payloads[0]
    );
}

#[tokio::test]
async fn p7_system_prompt_idempotent() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "spidem", "spidem1").await;
    configure_ok(&h, &plugin_id).await;
    let instruction = default_instruction(&h);
    let client = reqwest::Client::new();

    // Client already starts with exactly the injected instruction → no second copy.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [
                {"role": "system", "content": instruction},
                {"role": "user", "content": "hi"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spidem1", "chat");
    assert_eq!(payloads.len(), 1);
    let messages = payloads[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{}", payloads[0]);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(message_text(&messages[0]), instruction);
    assert_eq!(
        messages
            .iter()
            .filter(|message| message_text(message) == instruction)
            .count(),
        1
    );

    // Client starts with the instruction as a prefix followed by its own rules → still one.
    let prefixed = format!("{instruction}\nExtra rules.");
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [
                {"role": "system", "content": prefixed},
                {"role": "user", "content": "hi"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spidem1", "chat");
    assert_eq!(payloads.len(), 2);
    let messages = payloads[1]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{}", payloads[1]);
    assert_eq!(message_text(&messages[0]), prefixed);

    // A plain request still gets the instruction once (idempotency is per request).
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("spidem1", "chat");
    assert_eq!(payloads.len(), 3);
    assert_first_system(&payloads[2], &instruction);
    assert_eq!(payloads[2]["messages"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn p7_system_prompt_tool_loop_keeps_single_copy() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "sploop", "sploop1").await;
    configure_ok(&h, &plugin_id).await;
    let instruction = default_instruction(&h);
    let echo = "local_sploop__echo".to_string();
    let client = reqwest::Client::new();

    // Streaming tool round: the follow-up model request keeps one injected system message.
    support::script_surface(
        "sploop1",
        "chat",
        chat_stream(&tool_call_events("call_1", &echo, "{}")),
    );
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("hello"), "{text}");
    let payloads = support::recorded_payloads("sploop1", "chat");
    assert_eq!(payloads.len(), 2, "two model rounds");
    for payload in &payloads {
        assert_first_system(payload, &instruction);
    }
    let round_two = payloads[1]["messages"].as_array().unwrap();
    assert_eq!(round_two.len(), 4, "system + user + assistant + tool");
    assert_eq!(round_two[2]["role"], "assistant");
    assert_eq!(round_two[3]["role"], "tool");

    // Non-streaming tool round: same property on the complete path.
    support::script_surface(
        "sploop1",
        "chat",
        json!({
            "schema": "atomic-router.chat.response/v1",
            "message": {"role": "assistant", "content": [
                {"type": "tool_call", "id": "call_2", "name": echo, "arguments": "{}"}
            ]},
            "finish_reason": "tool_calls",
            "usage": {"input_tokens": 1, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}}
        })
        .to_string(),
    );
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello", "{body}");
    let payloads = support::recorded_payloads("sploop1", "chat");
    assert_eq!(payloads.len(), 4, "two more model rounds");
    for payload in &payloads[2..] {
        assert_first_system(payload, &instruction);
    }
    let round_two = payloads[3]["messages"].as_array().unwrap();
    assert_eq!(round_two.len(), 4, "system + user + assistant + tool");
    assert_eq!(round_two[3]["role"], "tool");
}

#[tokio::test]
async fn p7_system_prompt_not_injected_other_surfaces() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "spother", "spother1").await;
    configure_ok(&h, &plugin_id).await;
    let client = reqwest::Client::new();

    let response = client
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-embed", "input": "hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();

    let response = client
        .post(h.data_url("/v1/decisions"))
        .json(&json!({
            "model": "test-decide",
            "state": {"balance": 10},
            "questions": [{
                "id": "q1",
                "prompt": "approve?",
                "options": [{"value": "yes", "description": "Y"}, {"value": "no"}],
            }],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();

    let response = client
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
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await.unwrap();

    for (surface, payloads) in [
        (
            "embedding",
            support::recorded_payloads("spother1", "embedding"),
        ),
        (
            "decision",
            support::recorded_payloads("spother1", "decision"),
        ),
        (
            "audio_tts",
            support::recorded_payloads("spother1", "audio_tts"),
        ),
    ] {
        assert_eq!(payloads.len(), 1, "{surface}");
        let payload = &payloads[0];
        assert!(payload.get("messages").is_none(), "{surface}: {payload}");
        assert!(
            !payload.to_string().contains("routed through atomic-router"),
            "{surface}: {payload}"
        );
    }
}

#[test]
fn p7_system_prompt_invalid_config_rejected() {
    let home = tempfile::tempdir().unwrap();
    let managed_dir = home.path().join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let config_path = home.path().join("config.toml");
    let mut text = base_config(&managed_dir, &database_path);
    text.push_str("\n[system_prompt]\nmcp_url = \"ftp://bad/mcp\"\n");
    std::fs::write(&config_path, text).unwrap();
    let output = run_config(home.path(), &config_path);
    assert!(
        !output.status.success(),
        "invalid system_prompt must fail boot"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("system_prompt.mcp_url"),
        "stderr must name `system_prompt.mcp_url`: {stderr}"
    );
}
