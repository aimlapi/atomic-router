//! Prompt-overhead controls and cost visibility/controls (issues #12, #15; D140, D141):
//! `[tools] merge` modes, record prompt breakdown, spend budget, `/v1/models` pricing and
//! aliases, record filters/counts and CSV export.

mod harness;
mod support;

use std::time::{Duration, Instant};

use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
};
use atomic_router_store::Db;
use atomic_router_store::rows::{AttemptRow, RequestRow};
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

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::GET, path, None).await
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::PUT, path, Some(body)).await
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

async fn set_setting(h: &Harness, plugin_id: &str, name: &str, value: Value) {
    let (status, body) = admin_put(
        h,
        &format!("/settings/{}/{}", pid(plugin_id), name),
        json!({ "value": value }),
    )
    .await;
    assert_eq!(status, 200, "set {name} failed: {body}");
}

async fn configure_ok(h: &Harness, plugin_id: &str) {
    set_setting(h, plugin_id, "api_key", json!(API_KEY)).await;
}

fn chat_body(model: &str, message: &str) -> Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": message}],
        "stream": false,
    })
}

fn header_str(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

async fn wait_record(h: &Harness, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (status, body) = admin_get(h, &format!("/records/{id}")).await;
        if status == 200 {
            return body;
        }
        if Instant::now() >= deadline {
            panic!("record {id} was not written in time: {status} {body}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn send_chat(h: &Harness, upstream_id: &str, body: Value) -> (u16, Option<String>) {
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let request_id = header_str(&response, "x-request-id");
    let _ = response.text().await.unwrap();
    assert!(support::recorded_payloads(upstream_id, "chat").len() <= 100);
    (status, request_id)
}

fn tool_names(payload: &Value) -> Vec<String> {
    payload["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn p9_tools_merge_off_say_hi_has_no_tools_and_breakdown() {
    let h = Harness::start_with("[tools]\nmerge = \"off\"\n");
    let (plugin_id, _) = install_plugin(&h, "off", "off1").await;
    configure_ok(&h, &plugin_id).await;

    let (status, request_id) = send_chat(&h, "off1", chat_body("test-chat", "Say hi")).await;
    assert_eq!(status, 200);
    let request_id = request_id.unwrap();
    let payloads = support::recorded_payloads("off1", "chat");
    assert_eq!(payloads.len(), 1);
    let payload = &payloads[0];
    assert!(
        payload.get("tools").is_none(),
        "merge=off must add no tools: {payload}"
    );
    let messages = payload["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{payload}");
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["role"], "user");
    let instruction = atomic_router_config::schema::default_system_prompt_text(&format!(
        "http://{}/mcp",
        h.mcp_addr
    ));
    assert_eq!(messages[0]["content"][0]["text"], instruction);
    // Only the router instruction is overhead: the request stays tiny (~77 real prompt
    // tokens on a real upstream; the estimate here is serialized chars / 4).
    assert!(
        payload.to_string().len() < 1500,
        "merge=off payload must be small: {} bytes",
        payload.to_string().len()
    );

    let detail = wait_record(&h, &request_id).await;
    let breakdown = &detail["request"]["prompt_breakdown"];
    let router_prompt = breakdown["router_prompt"].as_i64().expect("router_prompt");
    let merged_tools = breakdown["merged_tools"].as_i64().expect("merged_tools");
    let client = breakdown["client"].as_i64().expect("client");
    assert!(router_prompt > 0, "{breakdown}");
    assert_eq!(merged_tools, 0, "{breakdown}");
    assert!(client > 0, "{breakdown}");
    let total = router_prompt + merged_tools + client;
    assert!(
        (40..=220).contains(&total),
        "estimated prompt too big: {breakdown}"
    );
}

#[tokio::test]
async fn p9_tools_merge_matching_filters_by_request_words() {
    let h = Harness::start_with("[tools]\nmerge = \"matching\"\n");
    let (plugin_id, _) = install_plugin(&h, "match", "match1").await;
    configure_ok(&h, &plugin_id).await;
    let echo = "local_match__echo".to_string();
    let image = "local_match__image".to_string();

    // "Say hi" matches no entry → no tools array at all.
    let (status, request_id) = send_chat(&h, "match1", chat_body("test-chat", "Say hi")).await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("match1", "chat");
    assert!(
        payloads[0].get("tools").is_none(),
        "matching mode adds nothing for Say hi: {}",
        payloads[0]
    );
    let detail = wait_record(&h, &request_id.unwrap()).await;
    assert_eq!(detail["request"]["prompt_breakdown"]["merged_tools"], 0);

    // "generate an image of a cat" matches the image tag/name only.
    let (status, request_id) = send_chat(
        &h,
        "match1",
        chat_body("test-chat", "generate an image of a cat"),
    )
    .await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("match1", "chat");
    assert_eq!(tool_names(&payloads[1]), vec![image.clone()]);
    let detail = wait_record(&h, &request_id.unwrap()).await;
    let merged = detail["request"]["prompt_breakdown"]["merged_tools"]
        .as_i64()
        .unwrap();
    assert!(merged > 0, "{detail}");
    assert!(
        detail["request"]["prompt_breakdown"]["router_prompt"]
            .as_i64()
            .unwrap()
            > 0
    );

    // "echo this back" matches the echo tag/local name only.
    let (status, _) = send_chat(&h, "match1", chat_body("test-chat", "echo this back")).await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("match1", "chat");
    assert_eq!(tool_names(&payloads[2]), vec![echo.clone()]);

    // Plural tag match ("images") still matches.
    let (status, _) = send_chat(&h, "match1", chat_body("test-chat", "make images")).await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("match1", "chat");
    assert_eq!(tool_names(&payloads[3]), vec![image.clone()]);

    // An Anthropic image content block carries `"type":"image"` (and image/png): structural
    // strings must not match an image-tagged entry when the text says nothing about images.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 16,
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
                    {"type": "text", "text": "describe this"}
                ]
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("match1", "chat");
    assert!(
        payloads[4].get("tools").is_none(),
        "image block type must not match the image tag: {}",
        payloads[4]
    );

    // A client-declared same-name tool shadows the matched catalog entry and is kept.
    let (status, _) = send_chat(
        &h,
        "match1",
        json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "generate an image"}],
            "tools": [{
                "type": "function",
                "function": {
                    "name": image,
                    "description": "client image",
                    "parameters": {"type": "object"}
                }
            }],
            "stream": false
        }),
    )
    .await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("match1", "chat");
    assert_eq!(tool_names(&payloads[5]), vec![image.clone()]);
    assert_eq!(payloads[5]["tools"][0]["description"], "client image");
}

#[tokio::test]
async fn p9_default_matching_merge_breakdown_fields_present() {
    // D147: the default `[tools] merge` is `matching`; "echo image" matches both test
    // entries by name/tag word.
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "all", "all1").await;
    configure_ok(&h, &plugin_id).await;

    let (status, request_id) = send_chat(&h, "all1", chat_body("test-chat", "echo image")).await;
    assert_eq!(status, 200);
    let payloads = support::recorded_payloads("all1", "chat");
    let names = tool_names(&payloads[0]);
    assert_eq!(
        names.len(),
        2,
        "default merge=matching selects entries by name/tag words: {names:?}"
    );
    assert!(names[0].ends_with("__echo"));
    assert!(names[1].ends_with("__image"));

    let detail = wait_record(&h, &request_id.unwrap()).await;
    let breakdown = &detail["request"]["prompt_breakdown"];
    assert!(
        breakdown["router_prompt"].as_i64().unwrap() > 0,
        "{breakdown}"
    );
    assert!(
        breakdown["merged_tools"].as_i64().unwrap() > 0,
        "{breakdown}"
    );
    assert!(breakdown["client"].as_i64().unwrap() > 0, "{breakdown}");
    // Router-added prompt material outweighs the tiny client message.
    assert!(
        breakdown["router_prompt"].as_i64().unwrap() + breakdown["merged_tools"].as_i64().unwrap()
            > breakdown["client"].as_i64().unwrap(),
        "{breakdown}"
    );
}

#[tokio::test]
async fn p9_spend_budget_caps_requests_and_surfaces_remaining() {
    let h = Harness::start_with("[limits]\nbudget_usd = 0.001\nbudget_period = \"total\"\n");
    let (plugin_id, _) = install_plugin(&h, "budget", "budget1").await;
    configure_ok(&h, &plugin_id).await;

    // First request spends 0.003 (1 input token × $1/1k + 1 output token × $2/1k).
    let (status, _) = send_chat(&h, "budget1", chat_body("test-chat", "hi")).await;
    assert_eq!(status, 200);
    assert_eq!(support::recorded_payloads("budget1", "chat").len(), 1);

    // Second request is rejected before any upstream call: 429 budget_exceeded.
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&chat_body("test-chat", "hi again"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 429);
    let request_id = header_str(&response, "x-request-id").expect("x-request-id");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "budget_exceeded", "{body}");
    assert_eq!(body["error"]["type"], "budget_exceeded", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("budget"),
        "{body}"
    );
    assert_eq!(support::recorded_payloads("budget1", "chat").len(), 1);

    // The rejection is recorded as a 429 error record with the error code.
    let detail = wait_record(&h, &request_id).await;
    assert_eq!(detail["request"]["status"], "error");
    assert_eq!(detail["request"]["http_status"], 429);
    assert_eq!(detail["request"]["error_code"], "budget_exceeded");
    assert_eq!(detail["request"]["attempts"], 0);

    // Anthropic route gets the mapped Anthropic envelope (429 → rate_limit_error).
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/messages"))
        .json(&json!({
            "model": "test-chat",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 429);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["type"], "rate_limit_error", "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("budget")
    );

    // `/v1/models` is never blocked by the budget.
    let response = reqwest::Client::new()
        .get(h.data_url("/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    // Admin records surface carries remaining budget and counts; /metrics exposes gauges.
    let (status, records) = admin_get(&h, "/records").await;
    assert_eq!(status, 200);
    assert_eq!(records["budget"]["period"], "total");
    assert!((records["budget"]["budget_usd"].as_f64().unwrap() - 0.001).abs() < 1e-12);
    assert!(records["budget"]["spent_usd"].as_f64().unwrap() >= 0.003);
    assert_eq!(records["budget"]["remaining_usd"], 0.0);
    let (_, _, metrics) = {
        let response = reqwest::Client::new()
            .get(h.admin_url("/metrics"))
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let text = response.text().await.unwrap();
        (status, headers, text)
    };
    assert!(
        metrics.contains("atomic_router_budget_usd{budget_period=\"total\"} 0.001000"),
        "{metrics}"
    );
    assert!(
        metrics.contains("atomic_router_budget_remaining_usd{budget_period=\"total\"} 0.000000"),
        "{metrics}"
    );

    // Budget 0 = unlimited: a fresh router accepts both requests.
    let unlimited = Harness::start();
    let (unlimited_plugin, _) = install_plugin(&unlimited, "unl", "unl1").await;
    configure_ok(&unlimited, &unlimited_plugin).await;
    for _ in 0..2 {
        let (status, _) = send_chat(&unlimited, "unl1", chat_body("test-chat", "hi")).await;
        assert_eq!(status, 200);
    }
    let (_, records) = admin_get(&unlimited, "/records").await;
    assert!(records["budget"]["remaining_usd"].is_null(), "{records}");
}

#[tokio::test]
async fn p9_models_pricing_and_aliases_opt_in() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "models", "models1").await;
    configure_ok(&h, &plugin_id).await;
    let (status, body) = admin_put(&h, "/aliases/cheap", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{body}");

    let client = reqwest::Client::new();
    // Default shape stays exactly as before (no pricing/aliases keys).
    let body: Value = client
        .get(h.data_url("/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entry = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "test-chat")
        .unwrap();
    assert!(entry.get("pricing").is_none());
    assert!(entry.get("aliases").is_none());

    // ?include=pricing: input/output USD per million tokens of the cheapest target.
    let body: Value = client
        .get(h.data_url("/v1/models?include=pricing"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let models = body["data"].as_array().unwrap();
    let chat = models
        .iter()
        .find(|model| model["id"] == "test-chat")
        .unwrap();
    assert_eq!(chat["pricing"]["currency"], "USD");
    assert_eq!(chat["pricing"]["input_per_million"], 1000.0);
    assert_eq!(chat["pricing"]["output_per_million"], 2000.0);
    assert_eq!(chat["pricing"]["source"], "plugin");
    assert_eq!(chat["pricing"]["surface"], "chat");
    let embed = models
        .iter()
        .find(|model| model["id"] == "test-embed")
        .unwrap();
    assert_eq!(embed["pricing"]["input_per_million"], 1000.0);
    assert!(embed["pricing"]["output_per_million"].is_null());
    let decide = models
        .iter()
        .find(|model| model["id"] == "test-decide")
        .unwrap();
    assert!(decide["pricing"]["input_per_million"].is_null());
    assert_eq!(decide["pricing"]["rules"][0]["measure"], "requests");
    for model in models {
        assert!(model.get("aliases").is_none());
    }

    // ?include=aliases: one model carries the alias, the rest empty arrays.
    let body: Value = client
        .get(h.data_url("/v1/models?include=aliases"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chat = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "test-chat")
        .unwrap();
    assert_eq!(chat["aliases"], json!(["cheap"]));
    let embed = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "test-embed")
        .unwrap();
    assert_eq!(embed["aliases"], json!([]));

    // Combined include + Anthropic shape keeps its fields and adds both.
    let body: Value = client
        .get(h.data_url("/v1/models?include=pricing,aliases"))
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chat = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "test-chat")
        .unwrap();
    assert_eq!(chat["display_name"], "test-chat");
    assert_eq!(chat["type"], "model");
    assert_eq!(chat["aliases"], json!(["cheap"]));
    assert_eq!(chat["pricing"]["input_per_million"], 1000.0);

    // Unknown include values are 400 invalid_request.
    let response = client
        .get(h.data_url("/v1/models?include=bogus"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
}

#[tokio::test]
async fn p9_models_pricing_tie_breaks_by_plugin_id() {
    let h = Harness::start();
    let (pa, _) = install_plugin(&h, "pa", "pa1").await;
    let (pz, _) = install_plugin(&h, "pz", "pz1").await;
    assert_eq!(pa, "local:pa");
    assert_eq!(pz, "local:pz");
    for (plugin_id, input_rate, output_rate) in [(&pa, 1.0, 2.0), (&pz, 0.5, 2.5)] {
        let (status, body) = admin_put(
            &h,
            &format!("/models/{}/chat/test-chat/price", pid(plugin_id)),
            json!({
                "price": {
                    "currency": "USD",
                    "rules": [
                        {"measure": "input_tokens", "rate": input_rate, "per": 1_000_000.0},
                        {"measure": "output_tokens", "rate": output_rate, "per": 1_000_000.0}
                    ]
                }
            }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        // Both canonical calls cost the same (0.003), so routing breaks the tie by plugin_id:
        // local:pa is the first target and its per-million rates must be advertised.
        assert!(
            (body["sort_price"].as_f64().unwrap() - 0.003).abs() < 1e-12,
            "{body}"
        );
    }
    let body: Value = reqwest::Client::new()
        .get(h.data_url("/v1/models?include=pricing"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chat = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "test-chat")
        .unwrap();
    assert_eq!(chat["pricing"]["input_per_million"], 1.0, "{chat}");
    assert_eq!(chat["pricing"]["output_per_million"], 2.0, "{chat}");
    assert_eq!(chat["pricing"]["source"], "operator", "{chat}");
}

#[allow(clippy::too_many_arguments)]
fn sample_request(
    id: &str,
    started_at: i64,
    kind: RequestKind,
    wire_format: WireFormat,
    model: Option<&str>,
    status: RequestStatus,
    http_status: Option<i64>,
    error_message: Option<&str>,
) -> RequestRow {
    RequestRow {
        id: id.to_string(),
        started_at,
        finished_at: started_at + 25,
        kind,
        wire_format,
        model: model.map(str::to_string),
        status,
        http_status,
        latency_ms: 25,
        tokens_in: 7,
        tokens_out: 3,
        cached_tokens_in: 1,
        cost_usd: 0.5,
        error_code: error_message.map(|_| "boom".to_string()),
        error_message: error_message.map(str::to_string),
        attempts: 0,
        tool_rounds: 1,
        prompt_tokens_router: Some(10),
        prompt_tokens_merged_tools: Some(20),
        prompt_tokens_client: Some(30),
        media_output: None,
    }
}

fn sample_attempt(request_id: &str, index: i64, plugin_id: &str, cost_usd: f64) -> AttemptRow {
    AttemptRow {
        id: format!("{request_id}-attempt-{index}"),
        request_id: request_id.to_string(),
        attempt_index: index,
        kind: AttemptKind::Model,
        plugin_id: Some(plugin_id.to_string()),
        provider_model: Some("m".to_string()),
        entry: None,
        status: AttemptStatus::Ok,
        http_status: None,
        latency_ms: 12,
        tokens_in: 4,
        tokens_out: 2,
        cached_tokens_in: 1,
        cost_usd,
        usage: Some(json!({"measures": {}})),
        error_code: None,
        error_message: None,
        started_at: 1000,
    }
}

#[tokio::test]
async fn p9_records_filters_counts_and_csv_export() {
    let h = Harness::start();
    let (plugin_id, _) = install_plugin(&h, "recs", "recs1").await;
    configure_ok(&h, &plugin_id).await;
    let (status, body) = admin_put(&h, "/aliases/cheap", json!({"target": "test-chat"})).await;
    assert_eq!(status, 200, "{body}");

    let db = Db::open(&h.database_path).unwrap();
    let mut a = sample_request(
        "req-a",
        1000,
        RequestKind::Chat,
        WireFormat::OpenaiChat,
        Some("cheap"),
        RequestStatus::Ok,
        Some(200),
        None,
    );
    a.cost_usd = 0.5;
    a.attempts = 1;
    db.insert_request(&a, &[sample_attempt("req-a", 0, "local:x", 0.5)])
        .unwrap();
    let mut b = sample_request(
        "req-b",
        2000,
        RequestKind::Chat,
        WireFormat::OpenaiChat,
        Some("m2"),
        RequestStatus::Error,
        Some(500),
        Some("=oops, \"quoted\""),
    );
    b.cost_usd = 0.25;
    b.attempts = 1;
    b.prompt_tokens_router = None;
    b.prompt_tokens_merged_tools = None;
    b.prompt_tokens_client = None;
    db.insert_request(&b, &[sample_attempt("req-b", 0, "local:y", 0.25)])
        .unwrap();
    let mut c = sample_request(
        "req-c",
        3000,
        RequestKind::Embedding,
        WireFormat::OpenaiEmbeddings,
        Some("test-embed"),
        RequestStatus::Ok,
        Some(200),
        None,
    );
    c.cost_usd = 0.125;
    db.insert_request(&c, &[]).unwrap();
    drop(db);

    let ids = |body: &Value| -> Vec<String> {
        body["items"]
            .as_array()
            .unwrap_or_else(|| panic!("no items: {body}"))
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    };

    // Full list: counts cover all matching records and group by model/alias/plugin.
    let (status, body) = admin_get(&h, "/records").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(ids(&body), vec!["req-c", "req-b", "req-a"]);
    let counts = &body["counts"];
    assert_eq!(counts["requests"], 3, "{counts}");
    assert_eq!(counts["tokens_in"], 21, "{counts}");
    assert_eq!(counts["tokens_out"], 9, "{counts}");
    assert!((counts["cost_usd"].as_f64().unwrap() - 0.875).abs() < 1e-12);
    assert_eq!(counts["by_model"].as_array().unwrap().len(), 3);
    assert_eq!(
        counts["by_alias"],
        json!([{"alias": "cheap", "requests": 1, "cost_usd": 0.5}]),
        "{counts}"
    );
    let plugins: Vec<&str> = counts["by_plugin"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["plugin_id"].as_str().unwrap())
        .collect();
    assert_eq!(plugins, vec!["local:x", "local:y"]);

    // Filters: alias and plugin (and combinations) match the same rows; counts follow.
    let (_, body) = admin_get(&h, "/records?alias=cheap").await;
    assert_eq!(ids(&body), vec!["req-a"]);
    assert_eq!(body["counts"]["requests"], 1);
    assert_eq!(body["counts"]["by_alias"][0]["alias"], "cheap");
    let (_, body) = admin_get(&h, "/records?plugin=local%3Ay").await;
    assert_eq!(ids(&body), vec!["req-b"]);
    assert_eq!(body["counts"]["requests"], 1);
    let (_, body) = admin_get(&h, "/records?alias=cheap&plugin=local%3Ax").await;
    assert_eq!(ids(&body), vec!["req-a"]);
    let (_, body) = admin_get(&h, "/records?alias=cheap&plugin=local%3Ay").await;
    assert!(ids(&body).is_empty());

    // Record detail carries the breakdown (null when the row has none).
    let (_, detail) = admin_get(&h, "/records/req-a").await;
    assert_eq!(
        detail["request"]["prompt_breakdown"],
        json!({"router_prompt": 10, "merged_tools": 20, "client": 30})
    );
    let (_, detail) = admin_get(&h, "/records/req-b").await;
    assert!(detail["request"]["prompt_breakdown"].is_null());

    // CSV export: format=csv and Accept: text/csv carry the same rows/filters.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?format=csv&alias=cheap"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/csv"),
        "{:?}",
        response.headers()
    );
    let csv = response.text().await.unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 2, "{csv}");
    assert_eq!(
        lines[0],
        "id,started_at,finished_at,kind,wire_format,model,status,http_status,latency_ms,tokens_in,tokens_out,cached_tokens_in,cost_usd,error_code,error_message,attempts,tool_rounds,prompt_tokens_router,prompt_tokens_merged_tools,prompt_tokens_client"
    );
    assert!(
        lines[1].starts_with("req-a,1000,1025,chat,openai_chat,cheap,ok,200,"),
        "{csv}"
    );
    assert!(lines[1].ends_with(",10,20,30"), "{csv}");

    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?plugin=local%3Ay"))
        .bearer_auth(&h.admin_token)
        .header("Accept", "text/csv")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let csv = response.text().await.unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 2, "{csv}");
    assert!(lines[1].contains("req-b"), "{csv}");
    // Quoted error message is CSV-escaped (commas/quotes) and breakdown columns are empty.
    assert!(lines[1].contains("\"'=oops, \"\"quoted\"\"\""), "{csv}");
    assert!(lines[1].ends_with(",,,"), "{csv}");

    // CSV ignores pagination (`limit`/`before`) and exports every matching row (cap 10_000).
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?format=csv&limit=1"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let csv = response.text().await.unwrap();
    assert_eq!(csv.lines().count(), 4, "{csv}");
    assert!(csv.contains("\r\n"), "RFC 4180 CRLF row separators");

    // format=json overrides Accept: text/csv; bad format is 400 invalid_request.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?format=json"))
        .bearer_auth(&h.admin_token)
        .header("Accept", "text/csv")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?format=xml"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "format");

    // CSV requires the admin bearer like every admin route.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/records?format=csv"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
}
