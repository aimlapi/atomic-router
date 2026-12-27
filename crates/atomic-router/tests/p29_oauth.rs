//! P29 — host-managed OAuth end-to-end (D270–D272, contract 0.4.0): ops 36–39, the
//! unauthenticated admin-listener `/oauth/callback`, token injection into settings
//! snapshots, refresh single-flight with rotation, `iss`/state/expiry errors, paste
//! redirect, disconnect, device code, client credentials, DCR re-registration and the
//! contract-0.4.0 incompatibility message.

mod harness;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use harness::Harness;
use serde_json::{Value, json};

const KEY: &str = "local:oauth-plugin";
const PID: &str = "local%3Aoauth-plugin";

#[derive(Default)]
struct MockState {
    base: String,
    token_calls: Vec<HashMap<String, String>>,
    registrations: Vec<Value>,
    revocations: Vec<HashMap<String, String>>,
    probes: Vec<String>,
    device_polls: usize,
    refresh_mode: String,
    device_script: Vec<String>,
}

type Shared = Arc<Mutex<MockState>>;

async fn spawn_mock() -> (String, Shared) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let state: Shared = Arc::new(Mutex::new(MockState {
        base: base.clone(),
        ..MockState::default()
    }));
    let app = Router::new()
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/register", post(register))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
        .route("/device", post(device))
        .route("/install", get(|| async { Json(json!({})) }))
        .route("/mcp", get(|| async { "mcp" }))
        .route("/mcp/probe", get(probe))
        .with_state(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, state)
}

async fn prm(State(state): State<Shared>) -> Json<Value> {
    let state = state.lock().unwrap();
    Json(json!({
        "resource": format!("{}/mcp", state.base),
        "authorization_servers": [state.base],
    }))
}

async fn metadata(State(state): State<Shared>) -> Json<Value> {
    let state = state.lock().unwrap();
    Json(json!({
        "issuer": state.base,
        "authorization_endpoint": format!("{}/authorize", state.base),
        "token_endpoint": format!("{}/token", state.base),
        "registration_endpoint": format!("{}/register", state.base),
        "revocation_endpoint": format!("{}/revoke", state.base),
        "device_authorization_endpoint": format!("{}/device", state.base),
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "token_endpoint_auth_methods_supported": ["client_secret_post", "client_secret_basic"],
    }))
}

async fn register(State(state): State<Shared>, Json(body): Json<Value>) -> impl IntoResponse {
    let mut state = state.lock().unwrap();
    state.registrations.push(body);
    let client_id = format!("client-{}", state.registrations.len());
    (StatusCode::CREATED, Json(json!({"client_id": client_id})))
}

async fn authorize(
    State(state): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let issuer = state.lock().unwrap().base.clone();
    let redirect = query.get("redirect_uri").cloned().unwrap_or_default();
    let state_value = query.get("state").cloned().unwrap_or_default();
    let location = format!("{redirect}?code=code-1&state={state_value}&iss={issuer}");
    (StatusCode::FOUND, [("location", location)])
}

async fn token(
    State(state): State<Shared>,
    _headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let mut state = state.lock().unwrap();
    state.token_calls.push(form.clone());
    if state.refresh_mode == "error_503"
        && form.get("grant_type").map(String::as_str) == Some("refresh_token")
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "temporarily_unavailable"})),
        )
            .into_response();
    }
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let client_id = form.get("client_id").cloned().unwrap_or_default();
            (
                StatusCode::OK,
                Json(json!({
                    "access_token": format!("access-1-{client_id}"),
                    "refresh_token": "refresh-1",
                    "expires_in": 900,
                    "token_type": "Bearer",
                    "scope": "read write",
                })),
            )
                .into_response()
        }
        Some("refresh_token") => {
            if !state.refresh_mode.is_empty() && state.refresh_mode != "ok" {
                let error = state.refresh_mode.clone();
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": error, "error_description": "refresh rejected"})),
                )
                    .into_response();
            }
            if form.get("refresh_token").map(String::as_str) != Some("refresh-1") {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid_grant", "error_description": "stale refresh"})),
                )
                    .into_response();
            }
            (
                StatusCode::OK,
                Json(json!({
                    "access_token": "access-2",
                    "refresh_token": "refresh-2",
                    "expires_in": 900,
                    "token_type": "Bearer",
                    "scope": "read write",
                })),
            )
                .into_response()
        }
        Some("client_credentials") => (
            StatusCode::OK,
            Json(json!({
                "access_token": "cc-access",
                "expires_in": 900,
                "token_type": "Bearer",
                "scope": "read",
            })),
        )
            .into_response(),
        Some("urn:ietf:params:oauth:grant-type:device_code") => {
            let index = state.device_polls;
            state.device_polls += 1;
            let script = state
                .device_script
                .get(index)
                .cloned()
                .unwrap_or_else(|| "ok".to_string());
            match script.as_str() {
                "pending" => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "authorization_pending"})),
                )
                    .into_response(),
                "slow_down" => {
                    (StatusCode::BAD_REQUEST, Json(json!({"error": "slow_down"}))).into_response()
                }
                _ => (
                    StatusCode::OK,
                    Json(json!({
                        "access_token": "device-access",
                        "refresh_token": "device-refresh",
                        "expires_in": 900,
                        "token_type": "Bearer",
                    })),
                )
                    .into_response(),
            }
        }
        _ => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "unsupported_grant_type"})),
        )
            .into_response(),
    }
}

async fn device(State(_state): State<Shared>, _body: String) -> impl IntoResponse {
    Json(json!({
        "device_code": "device-code-1",
        "user_code": "WXYZ-1234",
        "verification_uri": "https://example.test/device",
        "verification_uri_complete": "https://example.test/device?code=WXYZ-1234",
        "expires_in": 600,
        "interval": 1,
    }))
}

async fn revoke(State(state): State<Shared>, body: String) -> impl IntoResponse {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    state.lock().unwrap().revocations.push(form);
    StatusCode::OK
}

async fn probe(State(state): State<Shared>, headers: HeaderMap) -> Json<Value> {
    let header = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    state.lock().unwrap().probes.push(header.clone());
    Json(json!({"seen": header}))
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

async fn admin_post(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::POST, path, Some(body)).await
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(h, reqwest::Method::PUT, path, Some(body)).await
}

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::GET, path, None).await
}

async fn admin_delete(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::DELETE, path, None).await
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

async fn mcp_tools_call(h: &Harness, name: &str, arguments: Value) -> Value {
    let params = json!({
        "name": name,
        "arguments": arguments,
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "p29", "version": "1.0.0"},
            "io.modelcontextprotocol/clientCapabilities": {},
        }
    });
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": params,
        }))
        .send()
        .await
        .expect("mcp request");
    parse_jsonrpc(&response.text().await.expect("mcp body"))
}

/// Starts a harness with OAuth browser launches disabled.
async fn start_harness() -> Harness {
    Harness::start_with_env(
        "[oauth]\nopen_browser = false\n",
        &[("ATOMIC_ROUTER_NO_BROWSER", "1")],
    )
}

/// Installs the oauth-feature test plugin against the mock upstream and refreshes it so
/// the descriptor carries the mock endpoints.
async fn install_oauth_plugin(h: &Harness, base: &str) {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/conformance/fixtures/wasm/oauth-plugin.wasm");
    let path = h.home.path().join("oauth-plugin.wasm");
    std::fs::copy(&fixture, &path).expect("copy oauth fixture");
    let (status, body) = admin_post(
        h,
        "/plugins",
        json!({
            "source": path.to_string_lossy(),
            "settings": {"api_key": "test-key", "upstream_url": base},
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active", "{body}");
    let (status, body) = admin_put(
        h,
        &format!("/settings/{PID}/upstream_url"),
        json!({"value": base}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin_post(h, &format!("/plugins/{PID}/refresh"), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active", "{body}");
}

async fn configure(h: &Harness, name: &str, value: &str) {
    let (status, body) = admin_put(
        h,
        &format!("/settings/{PID}/{name}"),
        json!({"value": value}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
}

async fn refresh(h: &Harness) {
    let (status, body) = admin_post(h, &format!("/plugins/{PID}/refresh"), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active", "{body}");
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// Follows the mock authorize URL and returns the query string of the redirect.
async fn authorize_query(auth_url: &str) -> String {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client.get(auth_url).send().await.unwrap();
    assert!(
        matches!(response.status().as_u16(), 302 | 303),
        "{}",
        response.status()
    );
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    location
        .split_once('?')
        .map(|(_, q)| q.to_string())
        .unwrap_or_default()
}

async fn callback_get(h: &Harness, query: &str) -> (u16, String, String) {
    let response = reqwest::Client::new()
        .get(h.admin_url(&format!("/oauth/callback?{query}")))
        .send()
        .await
        .expect("callback");
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = response.text().await.expect("callback body");
    (status, content_type, body)
}

#[tokio::test]
async fn p29_oauth_authorization_code_callback_injection_refresh_and_reauth() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;

    // 1. start → 200 with authorization_url carrying PKCE S256, state, resource, redirect.
    let (status, started) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"flow": "authorization_code", "open_browser": false}),
    )
    .await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["flow"], "authorization_code");
    assert_eq!(started["status"], "pending");
    assert_eq!(started["browser_opened"], false);
    let redirect_uri = format!("http://{}/oauth/callback", h.admin_addr);
    assert_eq!(started["redirect_uri"], redirect_uri);
    let auth_url = started["authorization_url"].as_str().unwrap().to_string();
    let parsed = url::Url::parse(&auth_url).unwrap();
    let query: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert!(query.contains_key("code_challenge"));
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(query.contains_key("state"));
    assert_eq!(
        query.get("resource").map(String::as_str),
        Some(format!("{base}/mcp").as_str())
    );
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some(redirect_uri.as_str())
    );
    assert_eq!(query.get("scope").map(String::as_str), Some("read write"));

    // 2. No-bearer loopback callback → 200 HTML; status connected; grant row has tokens;
    // admin_settings_list reveal=true shows value null and no token.
    let callback_query = authorize_query(&auth_url).await;
    let (status, content_type, html) = callback_get(&h, &callback_query).await;
    assert_eq!(status, 200, "{html}");
    assert!(content_type.starts_with("text/html"), "{content_type}");
    assert!(html.contains("connected"), "{html}");
    let (status, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{oauth_status}");
    assert_eq!(oauth_status["connected"], true);
    assert_eq!(oauth_status["status"], "connected");
    assert_eq!(oauth_status["issuer"], base.as_str());
    let status_json = oauth_status.to_string();
    assert!(!status_json.contains("access-1"), "{status_json}");
    assert!(!status_json.contains("refresh-1"), "{status_json}");
    let db = harness::open_db(&h);
    let grant = db
        .get_oauth_grant(KEY, "oauth")
        .unwrap()
        .expect("grant row");
    let access_token = grant.access_token.clone().expect("access token");
    assert!(access_token.starts_with("access-1-client-"));
    assert_eq!(grant.refresh_token.as_deref(), Some("refresh-1"));
    let (status, settings) = admin_get(&h, "/settings?reveal=true").await;
    assert_eq!(status, 200);
    let settings_json = settings.to_string();
    assert!(!settings_json.contains("access-1"), "{settings_json}");
    assert!(!settings_json.contains("refresh-1"), "{settings_json}");
    let oauth_setting = settings["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "oauth")
        .expect("oauth setting");
    assert_eq!(oauth_setting["kind"], "oauth");
    assert!(oauth_setting["value"].is_null(), "{oauth_setting}");

    // 3. Guest invoke: get_setting("oauth") = access token; mock MCP sees it.
    let mcp = mcp_tools_call(
        &h,
        "local_oauth-plugin__oauth_probe",
        json!({"arguments": {}}),
    )
    .await;
    let text = mcp["result"]["content"][0]["text"].as_str().unwrap();
    let seen: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    assert_eq!(seen["seen"], format!("Bearer {access_token}"), "{mcp}");
    assert_eq!(
        state.lock().unwrap().probes.last().unwrap(),
        &format!("Bearer {access_token}")
    );

    // Expire the grant → next invoke refreshes (refresh_token grant with client_id +
    // resource), persists the rotated refresh token, and uses the new access token.
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.expires_at = Some(now_ms() - 1000);
    db.upsert_oauth_grant(&grant).unwrap();
    let mcp = mcp_tools_call(
        &h,
        "local_oauth-plugin__oauth_probe",
        json!({"arguments": {}}),
    )
    .await;
    assert_eq!(mcp["result"]["isError"], false, "{mcp}");
    let seen: Value =
        serde_json::from_str(mcp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(seen["seen"], "Bearer access-2", "{mcp}");
    let refresh_calls: Vec<_> = state
        .lock()
        .unwrap()
        .token_calls
        .iter()
        .filter(|call| call.get("grant_type").map(String::as_str) == Some("refresh_token"))
        .cloned()
        .collect();
    assert_eq!(refresh_calls.len(), 1, "{refresh_calls:?}");
    assert!(refresh_calls[0].contains_key("client_id"));
    assert_eq!(
        refresh_calls[0].get("resource").map(String::as_str),
        Some(format!("{base}/mcp").as_str())
    );
    let grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    assert_eq!(grant.refresh_token.as_deref(), Some("refresh-2"));
    assert_eq!(grant.access_token.as_deref(), Some("access-2"));

    // 4. invalid_grant → needs_reauth, get_setting None → missing_setting; reconnect
    // reuses the stored client_id.
    state.lock().unwrap().refresh_mode = "invalid_grant".to_string();
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.expires_at = Some(now_ms() - 1000);
    db.upsert_oauth_grant(&grant).unwrap();
    let mcp = mcp_tools_call(
        &h,
        "local_oauth-plugin__oauth_probe",
        json!({"arguments": {}}),
    )
    .await;
    let error_text = mcp["result"].to_string();
    assert!(
        error_text.contains("missing required setting") && error_text.contains("`oauth`"),
        "{mcp}"
    );
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "needs_reauth", "{oauth_status}");
    assert_eq!(oauth_status["connected"], false);

    state.lock().unwrap().refresh_mode.clear();
    let registrations_before = state.lock().unwrap().registrations.len();
    let (status, restarted) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"open_browser": false}),
    )
    .await;
    assert_eq!(status, 200, "{restarted}");
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        registrations_before,
        "reconnect reuses the stored client_id"
    );
    let callback_query = authorize_query(restarted["authorization_url"].as_str().unwrap()).await;
    let (status, _, html) = callback_get(&h, &callback_query).await;
    assert_eq!(status, 200, "{html}");
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "connected", "{oauth_status}");

    // 10. A changed redirect URI re-registers via DCR.
    let registrations_before = state.lock().unwrap().registrations.len();
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.redirect_uri = "http://127.0.0.1:1/stale".to_string();
    db.upsert_oauth_grant(&grant).unwrap();
    let (status, restarted) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"open_browser": false}),
    )
    .await;
    assert_eq!(status, 200, "{restarted}");
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        registrations_before + 1
    );
    assert_eq!(
        state.lock().unwrap().registrations.last().unwrap()["redirect_uris"],
        json!([redirect_uri])
    );
}

async fn start_flow(h: &Harness) -> (String, Value) {
    let (status, started) = admin_post(
        h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"open_browser": false}),
    )
    .await;
    assert_eq!(status, 200, "{started}");
    (
        started["authorization_url"].as_str().unwrap().to_string(),
        started,
    )
}

#[tokio::test]
async fn p29_oauth_callback_errors_paste_and_disconnect() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;
    let redirect_uri = format!("http://{}/oauth/callback", h.admin_addr);

    // 5. Wrong state → 404 HTML (unknown state), no token request.
    let (status, content_type, html) = callback_get(&h, "code=x&state=wrong&iss=x").await;
    assert_eq!(status, 404);
    assert!(content_type.starts_with("text/html"));
    assert!(!html.contains("access-"));
    assert!(state.lock().unwrap().token_calls.is_empty());

    // Wrong iss → failed, no code sent.
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let wrong_iss = format!(
        "code=code-1&state={}&iss=https%3A%2F%2Fevil.test",
        query_value(&good, "state")
    );
    let (status, _, html) = callback_get(&h, &wrong_iss).await;
    assert_eq!(status, 400, "{html}");
    assert!(state.lock().unwrap().token_calls.is_empty());
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "failed", "{oauth_status}");
    assert!(
        oauth_status["last_error"]
            .as_str()
            .unwrap()
            .contains("issuer mismatch")
    );

    // Missing iss when advertised → failed via complete (400 reason iss).
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let no_iss = format!("code=code-1&state={}", query_value(&good, "state"));
    let (status, body) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{no_iss}")}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "iss");

    // error=access_denied → failed with description.
    let (auth_url, _) = start_flow(&h).await;
    let state_value = url::Url::parse(&auth_url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1;
    let denied =
        format!("error=access_denied&error_description=User+denied&state={state_value}&iss={base}");
    let (status, _, _) = callback_get(&h, &denied).await;
    assert_eq!(status, 400);
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["last_error"], "User denied");

    // Expired flow → complete returns reason expired.
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let state_value = query_value(&good, "state");
    let db = harness::open_db(&h);
    let mut flow = db.get_oauth_flow_by_state(&state_value).unwrap().unwrap();
    flow.expires_at = 1;
    db.update_oauth_flow(&flow).unwrap();
    let (status, body) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{good}")}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "expired");

    // 6. Manual paste completion works.
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, completed) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{good}")}),
    )
    .await;
    assert_eq!(status, 200, "{completed}");
    assert_eq!(completed["status"], "connected");

    // 7. Disconnect revokes with token + client_id and deletes the grant; idempotent.
    let (status, body) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["removed"], true);
    let revocations = state.lock().unwrap().revocations.clone();
    assert_eq!(revocations.len(), 1, "{revocations:?}");
    assert_eq!(
        revocations[0].get("token").map(String::as_str),
        Some("refresh-1")
    );
    assert!(revocations[0].contains_key("client_id"));
    assert_eq!(
        revocations[0].get("token_type_hint").map(String::as_str),
        Some("refresh_token")
    );
    assert!(db.get_oauth_grant(KEY, "oauth").unwrap().is_none());
    let (status, body) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["removed"], false);
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "disconnected");
}

#[tokio::test]
async fn p29_oauth_pending_reconnect_keeps_the_grant_and_cancel_clears_the_flow() {
    let (base, _state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;
    let redirect_uri = format!("http://{}/oauth/callback", h.admin_addr);

    // Connect once.
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, completed) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{good}")}),
    )
    .await;
    assert_eq!(status, 200, "{completed}");
    assert_eq!(completed["status"], "connected");

    // A misclicked Reconnect leaves a pending flow; the existing grant stays visible as
    // `connected: true` with `status: "pending"` (D336).
    let (_auth_url, _started) = start_flow(&h).await;
    let (status, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{oauth_status}");
    assert_eq!(oauth_status["status"], "pending", "{oauth_status}");
    assert_eq!(oauth_status["connected"], true, "{oauth_status}");
    assert_eq!(oauth_status["scope"], "read write");
    assert!(oauth_status["flow"].is_object(), "{oauth_status}");

    // Cancel clears the pending flow without touching the grant; idempotent.
    let (status, body) = admin_post(&h, &format!("/plugins/{PID}/oauth/cancel"), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["cancelled"], true);
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "connected", "{oauth_status}");
    assert_eq!(oauth_status["connected"], true);
    assert!(oauth_status.get("flow").is_none(), "{oauth_status}");
    let (_, body) = admin_post(&h, &format!("/plugins/{PID}/oauth/cancel"), json!({})).await;
    assert_eq!(body["cancelled"], false);

    // Cancel with no grant: pending start → cancel → disconnected.
    let (status, body) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{body}");
    let (_auth_url, _started) = start_flow(&h).await;
    let (_, body) = admin_post(&h, &format!("/plugins/{PID}/oauth/cancel"), json!({})).await;
    assert_eq!(body["cancelled"], true);
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "disconnected", "{oauth_status}");
    assert_eq!(oauth_status["connected"], false);
    assert!(oauth_status.get("flow").is_none());
}

fn query_value(query: &str, key: &str) -> String {
    url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
        .unwrap_or_default()
}

#[tokio::test]
async fn p29_oauth_device_code_and_client_credentials() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;

    // 8. Device compound: start returns user_code; status polls pending → slow_down → ok.
    configure(&h, "oauth_flow", "device_code").await;
    refresh(&h).await;
    state.lock().unwrap().device_script = vec![
        "pending".to_string(),
        "slow_down".to_string(),
        "ok".to_string(),
    ];
    let (status, started) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"flow": "device_code"}),
    )
    .await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["flow"], "device_code");
    assert_eq!(started["status"], "pending");
    assert_eq!(started["user_code"], "WXYZ-1234");
    assert_eq!(started["verification_uri"], "https://example.test/device");
    let flow_id = started["flow_id"].as_str().unwrap().to_string();
    let db = harness::open_db(&h);
    for _ in 0..3 {
        let mut flow = db.get_oauth_flow(&flow_id).unwrap().unwrap();
        flow.next_poll_at = Some(0);
        db.update_oauth_flow(&flow).unwrap();
        let _ = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    }
    let (_, oauth_status) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(oauth_status["status"], "connected", "{oauth_status}");
    assert_eq!(state.lock().unwrap().device_polls, 3);
    assert_eq!(
        db.get_oauth_grant(KEY, "oauth")
            .unwrap()
            .unwrap()
            .access_token
            .as_deref(),
        Some("device-access")
    );
    let (status, body) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{body}");

    // 9. Client credentials completes in start and repeats the grant on expiry.
    configure(&h, "oauth_flow", "client_credentials").await;
    configure(&h, "oauth_client_id", "cc-client").await;
    configure(&h, "oauth_client_auth", "client_secret_post").await;
    configure(&h, "oauth_client_secret", "s3cr3t").await;
    refresh(&h).await;
    let (status, started) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/start"),
        json!({"flow": "client_credentials"}),
    )
    .await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["flow"], "client_credentials");
    assert_eq!(started["status"], "connected");
    let cc_calls = |state: &Shared| {
        state
            .lock()
            .unwrap()
            .token_calls
            .iter()
            .filter(|call| call.get("grant_type").map(String::as_str) == Some("client_credentials"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(cc_calls(&state).len(), 1);
    assert_eq!(
        cc_calls(&state)[0].get("client_secret").map(String::as_str),
        Some("s3cr3t")
    );
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    assert_eq!(grant.access_token.as_deref(), Some("cc-access"));
    grant.expires_at = Some(now_ms() - 1000);
    db.upsert_oauth_grant(&grant).unwrap();
    let mcp = mcp_tools_call(
        &h,
        "local_oauth-plugin__oauth_probe",
        json!({"arguments": {}}),
    )
    .await;
    let text = mcp["result"]["content"][0]["text"].as_str().unwrap();
    let seen: Value = serde_json::from_str(text).unwrap();
    assert_eq!(seen["seen"], "Bearer cc-access", "{mcp}");
    assert_eq!(
        cc_calls(&state).len(),
        2,
        "expiry repeats the client-credentials grant"
    );
}

#[tokio::test]
async fn p29_oauth_old_contract_wasm_is_incompatible() {
    let h = start_harness().await;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/conformance/fixtures/wasm/old-contract.wasm");
    let path = h.home.path().join("old-contract.wasm");
    std::fs::copy(&fixture, &path).expect("copy old contract fixture");
    let (status, body) =
        admin_post(&h, "/plugins", json!({"source": path.to_string_lossy()})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "incompatible", "{body}");
    let message = body["status_error"].as_str().unwrap_or_default();
    assert!(
        message.contains("atomic-router:provider@0.4.0")
            && message.contains("v0.5.0 release asset"),
        "{body}"
    );
    // A plugin with no oauth block: status is configured=false; start is 400.
    let (status, body) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn p29_oauth_host_check_dcr_reuse_and_install_remembers_config() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;
    // C10: installing a plugin with a descriptor oauth block remembers the config.
    let db = harness::open_db(&h);
    assert!(
        db.oauth_config(KEY).unwrap().is_some(),
        "install must remember the oauth block"
    );

    // S6: a non-loopback Host is rejected before any flow lookup.
    let response = reqwest::Client::new()
        .get(h.admin_url("/oauth/callback?state=wrong"))
        .header("Host", "evil.example.test")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 400);
    let body = response.text().await.unwrap();
    assert!(body.contains("Unexpected Host"), "{body}");

    // F4: retrying start while pending reuses the registered client_id.
    let (_url, first) = start_flow(&h).await;
    let _ = first;
    let _ = start_flow(&h).await;
    let _ = start_flow(&h).await;
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        1,
        "pending retries must not re-register"
    );

    // S9: disconnect then reconnect reuses the client_id.
    let registrations = state.lock().unwrap().registrations.len();
    let (status, _) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200);
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, _, _) = callback_get(&h, &good).await;
    assert_eq!(status, 200);
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        registrations,
        "reconnect after disconnect must not re-register"
    );
}

/// D300: `missing_required_settings` skips the oauth kind so the sync gate lets an OAuth
/// plugin sync; connecting (paste complete or loopback callback) resets `synced_at` and
/// wakes the background catalog sync loop.
#[tokio::test]
async fn p29_oauth_connect_wakes_catalog_sync_and_oauth_is_not_a_missing_setting() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;
    let db = harness::open_db(&h);
    let redirect_uri = format!("http://{}/oauth/callback", h.admin_addr);

    // The UI `missing_settings` list still reports the oauth setting for onboarding,
    // while the sync gate ignores it (D300).
    let (status, detail) = admin_get(&h, &format!("/plugins/{PID}")).await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["plugin"]["missing_settings"], json!(["oauth"]));

    // Mark the plugin dynamic and due with a stale sentinel `synced_at`.
    let make_due = |synced_at: i64| {
        let mut row = db.get_plugin(KEY).unwrap().expect("plugin row");
        row.catalog_ttl_s = 3600;
        row.synced_at = synced_at;
        db.upsert_plugin(&row).unwrap();
    };
    make_due(12_345);

    // Paste completion (complete) wakes the loop: the guest sync() + describe() run and
    // `synced_at` becomes now (the oauth gate no longer blocks sync).
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, completed) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{good}")}),
    )
    .await;
    assert_eq!(status, 200, "{completed}");
    assert_eq!(completed["status"], "connected");
    let synced = wait_synced(&h).await;
    assert_eq!(synced["plugin"]["sync_error"], serde_json::Value::Null);
    assert_eq!(synced["plugin"]["status"], "active", "{synced}");

    // Loopback callback completion also wakes the loop.
    let (status, body) = admin_delete(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["removed"], true);
    make_due(12_345);
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, _, html) = callback_get(&h, &good).await;
    assert_eq!(status, 200, "{html}");
    let synced = wait_synced(&h).await;
    assert_eq!(synced["plugin"]["sync_error"], serde_json::Value::Null);
    assert_eq!(state.lock().unwrap().probes.len(), 0);
}

async fn wait_synced(h: &Harness) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let (status, body) = admin_get(h, &format!("/plugins/{PID}")).await;
        assert_eq!(status, 200, "{body}");
        let synced_at = body["plugin"]["synced_at"].as_i64().unwrap_or(0);
        if synced_at > 1_000_000_000_000 {
            return body;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "catalog sync never ran after OAuth connect: {body}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// D300: an expired grant is never reported `connected`; status refreshes when a refresh
/// path exists, surfaces `needs_reauth` + `last_error` when the refresh is rejected.
#[tokio::test]
async fn p29_oauth_status_refreshes_or_reports_needs_reauth_for_an_expired_grant() {
    let (base, state) = spawn_mock().await;
    let h = start_harness().await;
    install_oauth_plugin(&h, &base).await;
    let db = harness::open_db(&h);
    let redirect_uri = format!("http://{}/oauth/callback", h.admin_addr);

    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, completed) = admin_post(
        &h,
        &format!("/plugins/{PID}/oauth/complete"),
        json!({"redirect_url": format!("{redirect_uri}?{good}")}),
    )
    .await;
    assert_eq!(status, 200, "{completed}");
    assert_eq!(completed["status"], "connected");

    // Expire the stored grant: GET /oauth refreshes single-flight and reports connected.
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    let (status, refreshed) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{refreshed}");
    assert_eq!(refreshed["status"], "connected", "{refreshed}");
    assert_eq!(refreshed["connected"], true);
    let grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    assert!(grant.expires_at.unwrap() > 1_000_000_000_000);
    assert_eq!(grant.access_token.as_deref(), Some("access-2"));

    // Expired + rejected refresh → needs_reauth with the sanitized error.
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_mode = "invalid_grant".to_string();
    let (status, dead) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{dead}");
    assert_eq!(dead["status"], "needs_reauth", "{dead}");
    assert_eq!(dead["connected"], false);
    assert!(
        dead["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("invalid_grant"),
        "{dead}"
    );

    // Transient failure: expired, not connected, last_error persisted, grant kept.
    state.lock().unwrap().refresh_mode = "ok".to_string();
    let (auth_url, _) = start_flow(&h).await;
    let good = authorize_query(&auth_url).await;
    let (status, _, html) = callback_get(&h, &good).await;
    assert_eq!(status, 200, "{html}");
    let mut grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_mode = "error_503".to_string();
    let (status, down) = admin_get(&h, &format!("/plugins/{PID}/oauth")).await;
    assert_eq!(status, 200, "{down}");
    assert_eq!(down["status"], "expired", "{down}");
    assert_eq!(down["connected"], false);
    assert!(down["last_error"].is_string(), "{down}");
    let grant = db.get_oauth_grant(KEY, "oauth").unwrap().unwrap();
    assert_eq!(grant.status, "connected");
    assert!(grant.last_error.is_some());
}
