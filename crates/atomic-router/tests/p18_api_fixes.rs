//! P18: v0.2.0 tryout API fixes (D200–D205) — slash aliases over REST/MCP, media model
//! resolution (`fal:image_generate` treating `plugin:entry` as plugin short name), the
//! `/v1/models?surface=` filter, rate-limit/upstream-attribution/missing-setting/budget
//! error order, admin plugin short references and empty-body Content-Type, MCP `GET /mcp`
//! 405 + `tools/list` order + protocol negotiation, `search_tool` natural-query ranking and
//! the tool-merge header/size.

mod harness;
mod support;

use std::time::Duration;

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

async fn mcp_call(h: &Harness, name: &str, arguments: Value) -> (u16, Value) {
    mcp_rpc(
        h,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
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
    set_setting(h, plugin_id, "behavior", json!("ok")).await;
}

fn add_chat_model(h: &Harness, plugin_id: &str, declared_name: &str, input: f64, output: f64) {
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
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![
                PriceRule {
                    measure: "input_tokens".to_string(),
                    rate: input,
                    per: 1_000_000.0,
                },
                PriceRule {
                    measure: "output_tokens".to_string(),
                    rate: output,
                    per: 1_000_000.0,
                },
            ],
        };
        let scalar = sort_price(Surface::Chat, &price);
        models.push(ModelRow {
            plugin_key: plugin.plugin_key.clone(),
            surface: Surface::Chat,
            declared_name: declared_name.to_string(),
            name: declared_name.to_string(),
            capabilities: vec!["streaming".to_string()],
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
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap().to_string())
        .collect()
}

fn media_script(name: &str) {
    support::script_surface(
        name,
        "media",
        json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": json!({
                "images": [{
                    "url": "https://example.test/cat.jpg",
                    "width": 512, "height": 512, "content_type": "image/jpeg"
                }]
            }).to_string()}],
            "is_error": false,
            "usage": {"measures": {"calls": 1, "usd": 0.003}}
        })
        .to_string(),
    );
}

#[tokio::test]
async fn p18_media_qualified_names_and_ambiguous_errors() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "media-alpha").await;
    let (beta, _) = install_plugin(&h, "beta", "media-beta").await;
    configure_ok(&h, &alpha).await;
    configure_ok(&h, &beta).await;
    media_script("media-alpha");
    media_script("media-beta");
    let client = reqwest::Client::new();

    // Ambiguous bare declared name: candidates priced-first with a resolvable example.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "image", "prompt": "a cat"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("`alpha:image`"), "{body}");
    assert!(message.contains("local_alpha__image"), "{body}");
    assert!(message.contains("local_beta__image"), "{body}");
    assert!(!message.contains("pass the registered mcp_name"), "{body}");

    // The provider-qualified `<short>:<entry>` form resolves unambiguously (D201).
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "alpha:image", "prompt": "a cat"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"][0]["url"], "https://example.test/cat.jpg");
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "beta:image", "prompt": "a cat"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    // Missing model names a resolvable example, not the ambiguous bare name.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"prompt": "a cat"}))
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
            .contains("`alpha:image`"),
        "{body}"
    );

    // Unknown model and non-media errors also point at the resolvable example.
    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "nope", "prompt": "a cat"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_model");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("`alpha:image`"), "{body}");
    assert!(message.contains("search_tool"), "{body}");

    let response = client
        .post(h.data_url("/v1/images/generations"))
        .json(&json!({"model": "alpha:echo", "prompt": "a cat"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("media entry"), "{body}");
    assert!(message.contains("`alpha:image`"), "{body}");

    // MCP tools/call accepts the qualified form and reports the example in ambiguity.
    let (status, response) = mcp_call(&h, "image", json!({"prompt": "a cat"})).await;
    assert_eq!(status, 200);
    let error = response["error"]["message"].as_str().unwrap_or("");
    assert!(error.contains("alpha:image"), "{response}");
    assert_eq!(
        response["error"]["data"]["example"],
        json!("alpha:image"),
        "{response}"
    );
    let (_, ok) = mcp_call(&h, "alpha:image", json!({"prompt": "a cat"})).await;
    assert_eq!(ok["result"]["isError"], json!(false), "{ok}");
}

#[tokio::test]
async fn p18_models_surface_filter() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "surfaces", "surface1").await;
    configure_ok(&h, &plugin).await;
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        "/aliases/cheap",
        Some(json!({"target": "test-chat"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let client = reqwest::Client::new();

    async fn ids(h: &Harness, query: &str) -> Vec<String> {
        let response = reqwest::Client::new()
            .get(h.data_url(&format!("/v1/models{query}")))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["id"].as_str().unwrap().to_string())
            .collect()
    }

    assert_eq!(ids(&h, "?surface=chat").await, vec!["test-chat"]);
    assert_eq!(ids(&h, "?surface=embedding").await, vec!["test-embed"]);
    assert_eq!(ids(&h, "?surface=decision").await, vec!["test-decide"]);
    assert_eq!(ids(&h, "?surface=audio_tts").await, vec!["test-tts"]);
    assert_eq!(ids(&h, "?surface=audio_stt").await, vec!["test-stt"]);
    assert_eq!(ids(&h, "?surface=realtime").await, vec!["test-realtime"]);
    assert_eq!(
        ids(&h, "?surface=chat,embedding").await,
        vec!["test-chat", "test-embed"]
    );
    assert_eq!(
        ids(&h, "?surface=chat&surface=embedding").await,
        vec!["test-chat", "test-embed"]
    );

    // Pricing/aliases includes still apply with the filter, and Anthropic shape honors it.
    let response = client
        .get(h.data_url("/v1/models?surface=chat&include=pricing,aliases"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let models = body["data"].as_array().unwrap();
    assert_eq!(models.len(), 1, "{body}");
    assert_eq!(models[0]["id"], "test-chat");
    assert_eq!(models[0]["aliases"], json!(["cheap"]));
    assert_eq!(models[0]["pricing"]["surface"], "chat");

    let response = client
        .get(h.data_url("/v1/models?surface=embedding"))
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["test-embed"]);

    let response = client
        .get(h.data_url("/v1/models?surface=bogus"))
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
            .contains("chat, realtime, decision, audio_tts, audio_stt, embedding"),
        "{body}"
    );
}

#[tokio::test]
async fn p18_upstream_attribution_and_missing_setting_hint() {
    let h = Harness::start();
    // Missing api_key: configuration_error carries remediation guidance (D203).
    let (missing, _) = install_plugin(&h, "missing", "missing1").await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "configuration_error");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("missing required setting `api_key`"),
        "{body}"
    );
    assert!(message.contains("PUT /api/v1/admin/settings/"), "{body}");
    assert!(message.contains("Plugins"), "{body}");
    let (_, response) = mcp_call(&h, "echo", json!({})).await;
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("admin_settings_set"), "{response}");

    // Upstream pass-through errors name the provider in X-Atomic-Router-Provider.
    let (plugin, _) = install_plugin(&h, "prov", "prov1").await;
    set_setting(&h, &plugin, "api_key", json!(API_KEY)).await;
    set_setting(&h, &plugin, "behavior", json!("error")).await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-provider")
            .and_then(|value| value.to_str().ok()),
        Some(plugin.as_str())
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_error", "{body}");

    // A connect failure on another surface also attributes the provider (here embeddings).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind temp");
    let closed = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    set_setting(&h, &plugin, "behavior", json!("ok")).await;
    set_setting(&h, &plugin, "upstream_url", json!(closed)).await;
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/embeddings"))
        .json(&json!({"model": "test-embed", "input": "hi"}))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_server_error(), "{}", response.status());
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-provider")
            .and_then(|value| value.to_str().ok()),
        Some(plugin.as_str())
    );
    assert!(missing.starts_with("local:"));
}

#[tokio::test]
async fn p18_budget_validates_model_before_budget() {
    let h = Harness::start_with("[limits]\nbudget_usd = 0.001\nbudget_period = \"total\"\n");
    let (plugin, _) = install_plugin(&h, "budget", "budget-pre").await;
    configure_ok(&h, &plugin).await;
    let client = reqwest::Client::new();

    // Spend over the cap with a valid model.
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

    // Valid model over budget → 429 budget_exceeded.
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
    assert_eq!(response.status(), 429);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "budget_exceeded", "{body}");

    // Unknown models over budget → 404 unknown_model (not 429), for every model route.
    for (path, payload) in [
        (
            "/v1/chat/completions",
            json!({"model": "nope/nope", "messages": [{"role": "user", "content": "hi"}], "stream": false}),
        ),
        (
            "/v1/responses",
            json!({"model": "nope/nope", "input": "hi", "stream": false}),
        ),
        (
            "/v1/messages",
            json!({"model": "nope/nope", "max_tokens": 8, "messages": [{"role": "user", "content": "hi"}]}),
        ),
        (
            "/v1/embeddings",
            json!({"model": "nope/nope", "input": "hi"}),
        ),
        ("/v1/decisions", json!({"model": "nope/nope", "input": {}})),
        (
            "/v1/audio/speech",
            json!({"model": "nope/nope", "input": "hi", "voice": "alloy"}),
        ),
        (
            "/v1/images/generations",
            json!({"model": "nope/nope", "prompt": "a cat"}),
        ),
    ] {
        let response = client
            .post(h.data_url(path))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
        let body: Value = response.json().await.unwrap();
        if path == "/v1/messages" {
            // Anthropic envelope maps 404 to `not_found_error` and carries no `code`.
            assert_eq!(body["error"]["type"], "not_found_error", "{path}: {body}");
        } else {
            assert_eq!(body["error"]["code"], "unknown_model", "{path}: {body}");
        }
    }
}

#[tokio::test]
async fn p18_admin_plugin_short_refs_and_empty_body_content_type() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "alpha", "admin-alpha").await;

    // Short references: short name, slug and the full id/key all resolve (D203).
    for reference in ["alpha".to_string(), "local_alpha".to_string(), pid(&plugin)] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::GET,
            &format!("/plugins/{reference}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{reference}: {body}");
        assert_eq!(body["plugin"]["id"], plugin.as_str(), "{reference}: {body}");
    }
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins/nope", None).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(
        body["error"]["details"],
        json!({
            "resource": "plugin",
            "id": "nope",
            "candidates": ["alpha"],
            "hint": "installed plugins: alpha",
        }),
        "{body}"
    );

    // Refresh accepts the short reference too; an unknown ref is 404 with candidates.
    for reference in ["alpha", "local_alpha"] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::POST,
            &format!("/plugins/{reference}/refresh"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{reference}: {body}");
        assert_eq!(body["id"], plugin.as_str(), "{reference}: {body}");
    }
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        "/plugins/nope/refresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(
        body["error"]["details"],
        json!({
            "resource": "plugin",
            "id": "nope",
            "candidates": ["alpha"],
            "hint": "installed plugins: alpha",
        }),
        "{body}"
    );

    // Settings routes accept the short reference; unknown references list candidates.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        "/settings/alpha/behavior",
        Some(json!({"value": "ok"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["plugin_id"], plugin.as_str());
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/settings?plugin_id=alpha", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 4, "{body}");
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/settings?plugin_id=nope", None).await;
    assert_eq!(status, 404, "{body}");
    assert!(body["error"]["details"]["candidates"].is_array(), "{body}");

    // Empty-body POST needs no Content-Type; a body without JSON Content-Type is still 415.
    let client = reqwest::Client::new();
    let response = client
        .post(h.admin_url(&format!("/api/v1/admin/plugins/{}/refresh", pid(&plugin))))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let response = client
        .post(h.admin_url(&format!("/api/v1/admin/plugins/{}/refresh", pid(&plugin))))
        .bearer_auth(&h.admin_token)
        .header("Content-Type", "text/plain")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let response = client
        .post(h.admin_url(&format!("/api/v1/admin/plugins/{}/refresh", pid(&plugin))))
        .bearer_auth(&h.admin_token)
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 415);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unsupported_media_type", "{body}");

    // D245: remove resolves short references too; unknown refs are 404 with candidates and
    // ambiguous refs are 409 (p19), while exact ids keep their existing path.
    let (status, body) = admin_request(&h, reqwest::Method::DELETE, "/plugins/nope", None).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(
        body["error"]["details"],
        json!({
            "resource": "plugin",
            "id": "nope",
            "candidates": ["alpha"],
            "hint": "installed plugins: alpha",
        }),
        "{body}"
    );
    let (status, body) = admin_request(&h, reqwest::Method::DELETE, "/plugins/alpha", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"removed": true}));
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins/alpha", None).await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn p18_mcp_get_405_order_and_protocol_negotiation() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "alpha", "mcp-alpha").await;
    let _ = plugin;
    let client = reqwest::Client::new();

    // GET /mcp and GET /mcp/ → 405 with Allow: POST and a human message (D204).
    for path in ["/mcp", "/mcp/"] {
        let response = client
            .get(h.mcp_url(path))
            .header("Accept", "text/event-stream")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 405, "{path}");
        assert_eq!(
            response
                .headers()
                .get("allow")
                .and_then(|value| value.to_str().ok()),
            Some("POST"),
            "{path}"
        );
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], -32601, "{path}: {body}");
        let message = body["error"]["message"].as_str().unwrap();
        assert!(message.contains("POST"), "{path}: {body}");
        assert!(message.contains("/mcp"), "{path}: {body}");
    }

    // POST /mcp/ is the same endpoint as /mcp.
    let response = client
        .post(h.mcp_url("/mcp/"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {"_meta": mcp_meta()},
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body = parse_jsonrpc(&response.text().await.unwrap());
    assert!(body["result"]["tools"].is_array(), "{body}");

    // tools/list order: search_tool first, 35 admin tools (25 + 6 registries + 4 oauth), then catalog
    let (status, list) = mcp_rpc(&h, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{list}");
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 38, "{names:?}");
    assert_eq!(names[0], "search_tool");
    assert_eq!(names[1], "admin_aliases_list");
    assert_eq!(names[20], "admin_registries_remove");
    assert_eq!(names[25], "admin_tools_reset_price");
    assert_eq!(names[28], "admin_update_apply");
    assert_eq!(names[29], "admin_plugin_oauth_start");
    assert_eq!(names[32], "admin_plugin_oauth_disconnect");
    assert_eq!(names[33], "admin_update_info");
    assert_eq!(names[34], "local_alpha__echo");
    assert_eq!(names[35], "local_alpha__image");
    assert_eq!(names[36], "local_alpha__search");
    assert_eq!(names[37], "local_alpha__tool");

    // initialize negotiation (rmcp 3.17, SEP-2567): 2025-11-25 is echoed; offering
    // 2026-07-28 (which has no initialize handshake) answers 2025-11-25.
    for offered in ["2025-11-25", "2026-07-28"] {
        let response = client
            .post(h.mcp_url("/mcp"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": offered,
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "1.0"},
                },
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200, "{offered}");
        let init = parse_jsonrpc(&response.text().await.unwrap());
        assert_eq!(
            init["result"]["protocolVersion"], "2025-11-25",
            "offered {offered}: {init}"
        );
    }
}

#[tokio::test]
async fn p18_search_tool_natural_query_ranking_and_hint() {
    let h = Harness::start();
    let (alpha, _) = install_plugin(&h, "alpha", "search-alpha").await;
    let (beta, _) = install_plugin(&h, "beta", "search-beta").await;
    let _ = (alpha, beta);

    async fn search(h: &Harness, query: &str) -> Value {
        let (status, response) = mcp_call(h, "search_tool", json!({"query": query})).await;
        assert_eq!(status, 200, "{response}");
        assert_eq!(response["result"]["isError"], json!(false), "{response}");
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    // Natural-language query matches by OR/prefix instead of returning [] (D204).
    let body = search(&h, "generate an image of a cat").await;
    let names: Vec<&str> = body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{body}");
    assert!(names.contains(&"local_alpha__image"));
    assert!(names.contains(&"local_beta__image"));

    // Zero results carry a short hint.
    let body = search(&h, "zzzznotfound").await;
    assert_eq!(body["results"], json!([]));
    assert!(
        body["hint"]
            .as_str()
            .is_some_and(|hint| hint.contains("tools/list")),
        "{body}"
    );

    // Known-price entries rank before unknown-price entries (D204).
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        "/tools/local:alpha/media/image/price",
        Some(json!({"price": {"currency": "USD", "rules": []}})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["sort_price"], 1e30, "{body}");
    let body = search(&h, "image").await;
    let results = body["results"].as_array().unwrap();
    let names: Vec<&str> = results
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["local_beta__image", "local_alpha__image"],
        "{body}"
    );
    assert_eq!(results[0]["sort_price"], 0.01);
    assert_eq!(results[1]["sort_price"], 1e30);
}

#[tokio::test]
async fn p18_tool_merge_header_and_ordinary_prompt_cost() {
    let h = Harness::start();
    let (plugin, _) = install_plugin(&h, "merge", "merge-p18").await;
    configure_ok(&h, &plugin).await;
    let client = reqwest::Client::new();

    // Ordinary agent prompt: stopwords/short words match nothing, header reports 0.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "Reply with exactly: hello from router"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-merged-tools")
            .and_then(|value| value.to_str().ok()),
        Some("0")
    );
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("merge-p18", "chat");
    assert!(payloads.last().unwrap().get("tools").is_none());

    // A prompt with real catalog words merges only those entries; header reports the count.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "echo image"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-merged-tools")
            .and_then(|value| value.to_str().ok()),
        Some("2")
    );
    let _ = response.text().await.unwrap();

    // A client that already sends its own tools still merges, but the added JSON stays small.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "echo image"}],
            "tools": [{"type": "function", "function": {"name": "bash", "description": "run", "parameters": {"type": "object"}}}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-merged-tools")
            .and_then(|value| value.to_str().ok()),
        Some("2")
    );
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("merge-p18", "chat");
    let payload = payloads.last().unwrap();
    assert_eq!(payload["tools"].as_array().unwrap().len(), 3, "{payload}");
    assert!(
        payload.to_string().len() < 6000,
        "client tools + added catalog tools must stay small: {} bytes",
        payload.to_string().len()
    );

    // Streaming responses carry the same header.
    let response = client
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "echo image"}],
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("x-atomic-router-merged-tools")
            .and_then(|value| value.to_str().ok()),
        Some("2")
    );
    let _ = response.text().await.unwrap();

    // Sanity: a stopword-free prompt already covered; `add_chat_model` helper compiles.
    add_chat_model(&h, &plugin, "extra-chat", 1.0, 1.0);
    assert!(canonical_ids(&h).await.contains(&"extra-chat".to_string()));
    tokio::time::sleep(Duration::from_millis(1)).await;
}
