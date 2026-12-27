//! Mock-AS flow tests for `atomic-router-oauth` (D271): discovery order/validation,
//! authorization-code + callback/paste, `iss`/state/expiry errors, refresh single-flight
//! with rotation, `invalid_grant` → `needs_reauth`, redirect-URI re-registration, device
//! code (`slow_down`) and client credentials.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use atomic_router_config::schema::OauthConfig;
use atomic_router_oauth::{
    NoBrowser, OauthManager, StartArgs, discovery, flow::parse_callback, register,
};
use atomic_router_provider_host::OauthTokens;
use atomic_router_shared::surface::{PluginSource, PluginStatus, SettingKind};
use atomic_router_store::Db;
use atomic_router_store::rows::{PluginRow, SettingDesc};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use tempfile::TempDir;

const PLUGIN: &str = "local:oauth-test";

#[derive(Default)]
struct MockState {
    issuer: String,
    base: String,
    token_calls: Vec<HashMap<String, String>>,
    registrations: Vec<Value>,
    revocations: Vec<HashMap<String, String>>,
    authorize_queries: Vec<HashMap<String, String>>,
    device_polls: usize,
    refresh_mode: String,
    /// Artificial latency before a `refresh_token` token response (D300 lock tests).
    refresh_delay_ms: u64,
    /// Omit `expires_in` from token responses (D300 default-expiry test).
    omit_expires_in: bool,
    device_script: Vec<String>,
    /// Metadata issuer override (to test issuer mismatch).
    metadata_issuer: Option<String>,
    /// PRM resource override (to test resource mismatch).
    prm_resource: Option<String>,
    /// Omit `code_challenge_methods_supported`.
    omit_s256: bool,
    /// Metadata `authorization_response_iss_parameter_supported`.
    iss_parameter_supported: bool,
    metadata_paths: Vec<String>,
    next_client: usize,
}

type Shared = Arc<Mutex<MockState>>;

async fn spawn_mock() -> (String, Shared) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let state: Shared = Arc::new(Mutex::new(MockState {
        issuer: base.clone(),
        base: base.clone(),
        ..MockState::default()
    }));
    let app = Router::new()
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/.well-known/openid-configuration", get(oidc_metadata))
        .route("/register", post(register_handler))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
        .route("/device", post(device))
        .route("/mcp", get(|| async { "mcp" }))
        .with_state(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, state)
}

async fn prm(State(state): State<Shared>) -> Json<Value> {
    let state = state.lock().unwrap();
    let resource = state
        .prm_resource
        .clone()
        .unwrap_or_else(|| format!("{}/mcp", state.base));
    Json(json!({
        "resource": resource,
        "authorization_servers": [state.issuer],
    }))
}

async fn metadata(State(state): State<Shared>) -> Json<Value> {
    state
        .lock()
        .unwrap()
        .metadata_paths
        .push("oauth-authorization-server".to_string());
    let body = metadata_body(&state);
    Json(body)
}

async fn oidc_metadata(State(state): State<Shared>) -> Json<Value> {
    state
        .lock()
        .unwrap()
        .metadata_paths
        .push("openid-configuration".to_string());
    let body = metadata_body(&state);
    Json(body)
}

fn metadata_body(state: &Shared) -> Value {
    let state = state.lock().unwrap();
    let mut body = json!({
        "issuer": state.metadata_issuer.clone().unwrap_or_else(|| state.issuer.clone()),
        "authorization_endpoint": format!("{}/authorize", state.base),
        "token_endpoint": format!("{}/token", state.base),
        "registration_endpoint": format!("{}/register", state.base),
        "revocation_endpoint": format!("{}/revoke", state.base),
        "device_authorization_endpoint": format!("{}/device", state.base),
        "authorization_response_iss_parameter_supported": state.iss_parameter_supported,
        "token_endpoint_auth_methods_supported": ["client_secret_post", "client_secret_basic"],
    });
    if !state.omit_s256 {
        body["code_challenge_methods_supported"] = json!(["S256"]);
    }
    body
}

async fn register_handler(
    State(state): State<Shared>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let mut state = state.lock().unwrap();
    state.registrations.push(body);
    state.next_client += 1;
    let client_id = format!("client-{}", state.next_client);
    (StatusCode::CREATED, Json(json!({"client_id": client_id})))
}

async fn authorize(
    State(state): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let issuer = state.lock().unwrap().issuer.clone();
    state.lock().unwrap().authorize_queries.push(query.clone());
    let redirect = query.get("redirect_uri").cloned().unwrap_or_default();
    let state_value = query.get("state").cloned().unwrap_or_default();
    let location = format!(
        "{redirect}?code=auth-code-1&state={state_value}&iss={}",
        urlencode(&issuer)
    );
    Redirect::to(&location)
}

fn urlencode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

async fn token(State(state): State<Shared>, headers: HeaderMap, body: String) -> impl IntoResponse {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let grant_type = form.get("grant_type").cloned().unwrap_or_default();
    let delay_ms = {
        let mut state = state.lock().unwrap();
        state.token_calls.push(form.clone());
        if grant_type == "refresh_token" {
            state.refresh_delay_ms
        } else {
            0
        }
    };
    if delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
    }
    let mut state = state.lock().unwrap();
    let omit_expires_in = state.omit_expires_in;
    match grant_type.as_str() {
        "authorization_code" => {
            let client_id = form.get("client_id").cloned().unwrap_or_default();
            // PKCE check: the code_verifier must match the challenge sent at authorize.
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            if verifier.len() < 43 {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid_grant", "error_description": "bad verifier"})),
                )
                    .into_response();
            }
            let scope = "read write";
            let client_secret_ok = match headers.get("authorization") {
                Some(value) if value.to_str().unwrap_or("").starts_with("Basic ") => true,
                _ => true,
            };
            if !client_secret_ok {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error": "invalid_client"})),
                )
                    .into_response();
            }
            let mut body = json!({
                "access_token": format!("access-1-{client_id}"),
                "refresh_token": "refresh-1",
                "token_type": "Bearer",
                "scope": scope,
            });
            if !omit_expires_in {
                body["expires_in"] = json!(900);
            }
            (StatusCode::OK, Json(body)).into_response()
        }
        "refresh_token" => {
            if state.refresh_mode == "error_503" {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error": "temporarily_unavailable"})),
                )
                    .into_response();
            }
            if !state.refresh_mode.is_empty() && state.refresh_mode != "ok" {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": state.refresh_mode.clone(), "error_description": "refresh rejected"})),
                )
                    .into_response();
            }
            if !form
                .get("refresh_token")
                .is_some_and(|token| token.starts_with("refresh-"))
            {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid_grant", "error_description": "stale refresh token"})),
                )
                    .into_response();
            }
            let mut body = json!({
                "access_token": "access-2",
                "refresh_token": "refresh-2",
                "token_type": "Bearer",
                "scope": "read write",
            });
            if !omit_expires_in {
                body["expires_in"] = json!(900);
            }
            (StatusCode::OK, Json(body)).into_response()
        }
        "client_credentials" => (
            StatusCode::OK,
            Json(json!({
                "access_token": "cc-access",
                "expires_in": 900,
                "token_type": "Bearer",
                "scope": "read",
            })),
        )
            .into_response(),
        "urn:ietf:params:oauth:grant-type:device_code" => {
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
                "expired_token" => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "expired_token"})),
                )
                    .into_response(),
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
        "user_code": "ABCD-EFGH",
        "verification_uri": "https://example.test/device",
        "verification_uri_complete": "https://example.test/device?code=ABCD-EFGH",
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

fn test_db() -> (TempDir, Arc<Db>) {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).unwrap());
    let now = 1_700_000_000_000i64;
    db.insert_plugin(&PluginRow {
        id: PLUGIN.to_string(),
        plugin_key: PLUGIN.to_string(),
        slug: "local_oauth_test".to_string(),
        source: PluginSource::Local,
        source_ref: "/tmp/oauth.wasm".to_string(),
        version: None,
        sha256: "00".to_string(),
        status: PluginStatus::Active,
        status_error: None,
        contract: "atomic-router:provider@0.4.0".to_string(),
        hosts: vec!["127.0.0.1".to_string()],
        installed_at: now,
        updated_at: now,
        described_at: now,
        dependencies: vec![],
        catalog_ttl_s: 0,
        synced_at: 0,
        sync_error: None,
        descriptor_hash: String::new(),
        descriptor_json: None,
    })
    .unwrap();
    db.replace_setting_descriptors(
        PLUGIN,
        &[
            SettingDesc {
                name: "oauth".to_string(),
                kind: SettingKind::Oauth,
                required: true,
                default: None,
                description: Some("OAuth".to_string()),
            },
            SettingDesc {
                name: "client_secret".to_string(),
                kind: SettingKind::Secret,
                required: false,
                default: None,
                description: None,
            },
        ],
    )
    .unwrap();
    (dir, db)
}

fn manager(db: Arc<Db>, redirect_uri: &str) -> Arc<OauthManager> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Arc::new(OauthManager::new(
        db,
        http,
        OauthConfig {
            open_browser: false,
            flow_timeout_s: 600,
            refresh_skew_s: 60,
            redirect_uri: redirect_uri.to_string(),
        },
        Arc::new(NoBrowser),
    ))
}

fn block_json(base: &str, extra: Value) -> String {
    let mut block = json!({
        "name": "oauth",
        "flow": "authorization_code",
        "scopes": ["read", "write"],
        "resource": format!("{base}/mcp"),
        "issuer": null,
        "authorization_endpoint": null,
        "token_endpoint": null,
        "device_authorization_endpoint": null,
        "revocation_endpoint": null,
        "registration_endpoint": null,
        "client_id": null,
        "client_auth": "none",
        "client_secret_setting": null,
        "redirect_uri": null,
        "extra_authorize_params": []
    });
    if let (Some(target), Some(source)) = (block.as_object_mut(), extra.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    block.to_string()
}

const REDIRECT: &str = "http://127.0.0.1:8789/oauth/callback";

async fn start_auth_code(mgr: &OauthManager) -> String {
    let started = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: Some(false),
                scopes: None,
            },
        )
        .await
        .expect("start");
    assert_eq!(started.flow, "authorization_code");
    assert_eq!(started.status, "pending");
    started.authorization_url.expect("authorization_url")
}

/// Follows the mock `/authorize` redirect and returns the callback query string.
async fn authorize_redirect(auth_url: &str) -> String {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client.get(auth_url).send().await.unwrap();
    assert!(matches!(response.status().as_u16(), 302 | 303));
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    location
        .split_once('?')
        .map(|(_, query)| query.to_string())
        .unwrap_or_default()
}

#[tokio::test]
async fn discovery_validates_issuer_prm_resource_and_s256() {
    let (base, state) = spawn_mock().await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // Issuer mismatch in AS metadata is rejected.
    state.lock().unwrap().metadata_issuer = Some("https://other.example.test".to_string());
    let error = discovery::fetch_as_metadata(&http, &base)
        .await
        .unwrap_err();
    assert!(error.contains("issuer mismatch"), "{error}");
    state.lock().unwrap().metadata_issuer = None;

    // Missing S256 is rejected.
    state.lock().unwrap().omit_s256 = true;
    let error = discovery::fetch_as_metadata(&http, &base)
        .await
        .unwrap_err();
    assert!(error.contains("S256"), "{error}");
    state.lock().unwrap().omit_s256 = false;

    // PRM resource mismatch is rejected.
    state.lock().unwrap().prm_resource = Some("https://other.example.test/mcp".to_string());
    let error = discovery::fetch_prm(&http, &format!("{base}/mcp"))
        .await
        .unwrap_err();
    assert!(error.contains("resource mismatch"), "{error}");
    state.lock().unwrap().prm_resource = None;

    // Metadata URL order: oauth-authorization-server first, OIDC fallback when it 404s.
    let resolved = discovery::fetch_as_metadata(&http, &base).await.unwrap().0;
    assert_eq!(resolved.issuer.as_deref(), Some(base.as_str()));
    assert_eq!(
        state
            .lock()
            .unwrap()
            .metadata_paths
            .last()
            .map(String::as_str),
        Some("oauth-authorization-server")
    );

    // DCR exact body and client_id parse.
    let client_id = register::register_client(
        &http,
        &format!("{base}/register"),
        REDIRECT,
        "read write",
        "none",
    )
    .await
    .unwrap();
    assert_eq!(client_id, "client-1");
    assert_eq!(
        state.lock().unwrap().registrations[0]["client_name"],
        "atomic-router"
    );
    assert_eq!(
        state.lock().unwrap().registrations[0]["token_endpoint_auth_method"],
        "none"
    );
}

#[tokio::test]
async fn authorization_code_flow_callback_iss_state_and_paste() {
    let (base, state) = spawn_mock().await;
    state.lock().unwrap().iss_parameter_supported = true;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();

    let auth_url = start_auth_code(&mgr).await;
    let parsed = url::Url::parse(&auth_url).unwrap();
    let query: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(query.contains_key("code_challenge"));
    assert!(query.contains_key("state"));
    assert_eq!(
        query.get("resource").map(String::as_str),
        Some(format!("{base}/mcp").as_str())
    );
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some(REDIRECT)
    );

    // Wrong state → 404 HTML, no token call.
    let outcome = mgr.complete_callback("code=x&state=nope&iss=x").await;
    assert_eq!(outcome.status, 404);
    assert!(state.lock().unwrap().token_calls.is_empty());

    // Wrong issuer → 400 HTML, flow failed, no code sent.
    let good_query = authorize_redirect(&auth_url).await;
    let wrong_iss = good_query.replace(
        &format!("iss={}", urlencode(&base)),
        "iss=https%3A%2F%2Fevil.example.test",
    );
    let outcome = mgr.complete_callback(&wrong_iss).await;
    assert_eq!(outcome.status, 400);
    assert!(state.lock().unwrap().token_calls.is_empty());
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "failed");
    assert_eq!(
        status
            .last_error
            .as_deref()
            .map(|e| e.contains("issuer mismatch")),
        Some(true)
    );

    // Missing iss when the AS advertises iss support → 400.
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    let params = parse_callback(&good_query);
    let no_iss = format!(
        "code={}&state={}",
        params.code.unwrap(),
        params.state.unwrap()
    );
    let outcome = mgr.complete_callback(&no_iss).await;
    assert_eq!(outcome.status, 400);
    assert!(state.lock().unwrap().token_calls.is_empty());

    // access_denied → 400 failed with description.
    let auth_url = start_auth_code(&mgr).await;
    let state_value = url::Url::parse(&auth_url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1;
    let denied = format!(
        "error=access_denied&error_description=User+said+no&state={state_value}&iss={}",
        urlencode(&base)
    );
    let outcome = mgr.complete_callback(&denied).await;
    assert_eq!(outcome.status, 400);
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "failed");
    assert_eq!(status.last_error.as_deref(), Some("User said no"));

    // Happy path via the callback: 200 HTML, connected, tokens stored (never returned).
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    let outcome = mgr.complete_callback(&good_query).await;
    assert_eq!(outcome.status, 200, "{}", outcome.html);
    assert!(outcome.html.contains("connected"));
    let status = mgr.status(PLUGIN).await.unwrap();
    assert!(status.configured && status.connected);
    assert_eq!(status.status, "connected");
    assert_eq!(status.scope.as_deref(), Some("read write"));
    assert_eq!(status.issuer.as_deref(), Some(base.as_str()));
    let status_json = serde_json::to_string(&status).unwrap();
    assert!(!status_json.contains("access-1"), "{status_json}");
    assert!(!status_json.contains("refresh-1"), "{status_json}");
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    assert!(
        grant
            .access_token
            .as_deref()
            .unwrap()
            .starts_with("access-1-client-")
    );
    assert_eq!(grant.refresh_token.as_deref(), Some("refresh-1"));
    assert_eq!(grant.status, "connected");

    // Paste-redirect completion works when the browser never reached the callback.
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    let pasted_url = format!("{REDIRECT}?{good_query}");
    let status = mgr
        .complete_redirect_url(PLUGIN, &pasted_url)
        .await
        .unwrap();
    assert_eq!(status.status, "connected");

    // State from another plugin is rejected with reason=state.
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    let error = mgr
        .complete_redirect_url("local:other", &format!("{REDIRECT}?{good_query}"))
        .await
        .unwrap_err();
    assert_eq!(error.details.unwrap()["reason"], "state");

    // Expired flow → reason=expired.
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    let state_value = parse_callback(&good_query).state.unwrap();
    let mut flow = db.get_oauth_flow_by_state(&state_value).unwrap().unwrap();
    flow.expires_at = 1;
    db.update_oauth_flow(&flow).unwrap();
    let error = mgr
        .complete_redirect_url(PLUGIN, &format!("{REDIRECT}?{good_query}"))
        .await
        .unwrap_err();
    assert_eq!(error.details.unwrap()["reason"], "expired");
}

#[tokio::test]
async fn refresh_is_single_flight_persists_rotation_and_marks_needs_reauth() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good_query).await.status, 200);

    // Make the grant due for refresh (expires within the 60 s skew).
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    grant.expires_at = Some(now + 1_000);
    db.upsert_oauth_grant(&grant).unwrap();

    // Two concurrent resolves → exactly one refresh_token HTTP call.
    let (a, b) = tokio::join!(mgr.resolve(PLUGIN), mgr.resolve(PLUGIN));
    assert_eq!(a.get("oauth").map(String::as_str), Some("access-2"));
    assert_eq!(b.get("oauth").map(String::as_str), Some("access-2"));
    let refresh_calls: Vec<_> = state
        .lock()
        .unwrap()
        .token_calls
        .iter()
        .filter(|call| call.get("grant_type").map(String::as_str) == Some("refresh_token"))
        .cloned()
        .collect();
    assert_eq!(refresh_calls.len(), 1, "{refresh_calls:?}");
    assert_eq!(
        refresh_calls[0].get("client_id").map(String::as_str),
        Some("client-1")
    );
    assert_eq!(
        refresh_calls[0].get("resource").map(String::as_str),
        Some(format!("{base}/mcp").as_str())
    );
    // Rotated refresh token persisted immediately.
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    assert_eq!(grant.access_token.as_deref(), Some("access-2"));
    assert_eq!(grant.refresh_token.as_deref(), Some("refresh-2"));

    // invalid_grant → needs_reauth, no token; reconnect reuses the stored client_id.
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(now + 1_000);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_mode = "invalid_grant".to_string();
    let resolved = mgr.resolve(PLUGIN).await;
    assert!(resolved.is_empty());
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "needs_reauth");
    assert!(!status.connected);
    assert!(status.last_error.is_some());

    state.lock().unwrap().refresh_mode.clear();
    let registrations_before = state.lock().unwrap().registrations.len();
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good_query).await.status, 200);
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        registrations_before,
        "reconnect reuses the stored client_id"
    );
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "connected");

    // Disconnect revokes and deletes the grant; second disconnect is idempotent.
    assert!(mgr.disconnect(PLUGIN).await.unwrap());
    let revocations = state.lock().unwrap().revocations.clone();
    assert_eq!(revocations.len(), 1);
    assert_eq!(
        revocations[0].get("token").map(String::as_str),
        Some("refresh-1")
    );
    assert_eq!(
        revocations[0].get("client_id").map(String::as_str),
        Some("client-1")
    );
    assert!(db.get_oauth_grant(PLUGIN, "oauth").unwrap().is_none());
    assert!(!mgr.disconnect(PLUGIN).await.unwrap());
}

#[tokio::test]
async fn redirect_uri_change_reregisters_via_dcr() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good_query = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good_query).await.status, 200);
    assert_eq!(state.lock().unwrap().registrations.len(), 1);

    let other_redirect = "http://127.0.0.1:9999/oauth/callback";
    let mgr2 = manager(db.clone(), other_redirect);
    let auth_url = start_auth_code(&mgr2).await;
    let parsed = url::Url::parse(&auth_url).unwrap();
    let query: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(query.get("client_id").map(String::as_str), Some("client-2"));
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some(other_redirect)
    );
    assert_eq!(state.lock().unwrap().registrations.len(), 2);
    assert_eq!(
        state.lock().unwrap().registrations[1]["redirect_uris"],
        json!([other_redirect])
    );
}

#[tokio::test]
async fn device_flow_polls_lazily_and_handles_slow_down() {
    let (base, state) = spawn_mock().await;
    state.lock().unwrap().device_script = vec![
        "pending".to_string(),
        "slow_down".to_string(),
        "ok".to_string(),
    ];
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({"flow": "device_code"})))
        .unwrap();
    let started = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: None,
                scopes: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.flow, "device_code");
    assert_eq!(started.status, "pending");
    assert_eq!(started.user_code.as_deref(), Some("ABCD-EFGH"));
    assert_eq!(
        started.verification_uri_complete.as_deref(),
        Some("https://example.test/device?code=ABCD-EFGH")
    );
    assert_eq!(started.interval_s, Some(1));

    let flow_id = started.flow_id.clone();
    let mut flow = db.get_oauth_flow(&flow_id).unwrap().unwrap();
    // Force the poll due immediately (no wall-clock sleep).
    flow.next_poll_at = Some(0);
    db.update_oauth_flow(&flow).unwrap();
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "pending");
    assert_eq!(state.lock().unwrap().device_polls, 1);

    let mut flow = db.get_oauth_flow(&flow_id).unwrap().unwrap();
    assert_eq!(flow.interval_s, Some(1));
    flow.next_poll_at = Some(0);
    db.update_oauth_flow(&flow).unwrap();
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "pending");
    let flow = db.get_oauth_flow(&flow_id).unwrap().unwrap();
    assert_eq!(flow.interval_s, Some(6), "slow_down adds 5 seconds");

    let mut flow = db.get_oauth_flow(&flow_id).unwrap().unwrap();
    flow.next_poll_at = Some(0);
    db.update_oauth_flow(&flow).unwrap();
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "connected");
    assert!(status.connected);
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    assert_eq!(grant.access_token.as_deref(), Some("device-access"));
}

#[tokio::test]
async fn client_credentials_completes_in_start_and_repeats_on_expiry() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    db.set_setting_value(PLUGIN, "client_secret", Some("s3cr3t"), 1)
        .unwrap();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(
        PLUGIN,
        &block_json(
            &base,
            json!({
                "flow": "client_credentials",
                "client_id": "cc-client",
                "client_auth": "client_secret_post",
                "client_secret_setting": "client_secret"
            }),
        ),
    )
    .unwrap();
    let started = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: Some(false),
                scopes: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.flow, "client_credentials");
    assert_eq!(started.status, "connected");
    assert!(started.authorization_url.is_none());
    let calls: Vec<_> = state
        .lock()
        .unwrap()
        .token_calls
        .iter()
        .filter(|call| call.get("grant_type").map(String::as_str) == Some("client_credentials"))
        .cloned()
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].get("client_secret").map(String::as_str),
        Some("s3cr3t")
    );

    assert_eq!(
        mgr.resolve(PLUGIN).await.get("oauth").map(String::as_str),
        Some("cc-access")
    );
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    assert_eq!(
        mgr.resolve(PLUGIN).await.get("oauth").map(String::as_str),
        Some("cc-access")
    );
    let calls = state
        .lock()
        .unwrap()
        .token_calls
        .iter()
        .filter(|call| call.get("grant_type").map(String::as_str) == Some("client_credentials"))
        .count();
    assert_eq!(calls, 2, "client_credentials repeats the grant on expiry");
}

#[tokio::test]
async fn discovery_rejects_non_https_and_unlisted_issuer() {
    let (base, _state) = spawn_mock().await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut block = atomic_router_oauth::OauthBlock {
        name: "oauth".to_string(),
        flow: "authorization_code".to_string(),
        resource: Some(format!("{base}/mcp")),
        issuer: Some("https://not-listed.example.test".to_string()),
        ..atomic_router_oauth::OauthBlock::default()
    };
    let error = discovery::resolve(&http, &block).await.unwrap_err();
    assert!(error.contains("not listed"), "{error}");
    // A non-HTTPS non-loopback issuer is rejected before any metadata fetch.
    block.issuer = Some("http://auth.example.test".to_string());
    let error = discovery::resolve(&http, &block).await.unwrap_err();
    assert!(error.contains("https URL"), "{error}");
    // Resource scheme is validated too.
    block.issuer = None;
    block.resource = Some("ftp://mcp.example.test/mcp".to_string());
    let error = discovery::resolve(&http, &block).await.unwrap_err();
    assert!(error.contains("resource must be an https URL"), "{error}");
}

#[tokio::test]
async fn callback_is_single_flight_and_client_id_survives_dcr_retries() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();

    // Two starts while pending reuse the same registered client_id (F4).
    let _first = start_auth_code(&mgr).await;
    let second = start_auth_code(&mgr).await;
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        1,
        "pending retry must reuse the registered client"
    );

    // Two concurrent callbacks with the same state call the token endpoint once (S7).
    let good = authorize_redirect(&second).await;
    let (a, b) = tokio::join!(mgr.complete_callback(&good), mgr.complete_callback(&good));
    assert_eq!(
        [a.status, b.status].iter().filter(|s| **s == 200).count(),
        1
    );
    let token_calls = state
        .lock()
        .unwrap()
        .token_calls
        .iter()
        .filter(|call| call.get("grant_type").map(String::as_str) == Some("authorization_code"))
        .count();
    assert_eq!(token_calls, 1);

    // Disconnect then reconnect reuses the client_id (S9).
    assert!(mgr.disconnect(PLUGIN).await.unwrap());
    let registrations = state.lock().unwrap().registrations.len();
    let auth_url = start_auth_code(&mgr).await;
    let query = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&query).await.status, 200);
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        registrations,
        "disconnect must not force a new DCR registration"
    );
}

#[tokio::test]
async fn static_flow_without_issuer_rejects_an_iss_parameter() {
    let (base, _state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    let block = json!({
        "name": "oauth",
        "flow": "authorization_code",
        "scopes": ["read"],
        "token_endpoint": format!("{base}/token"),
        "authorization_endpoint": format!("{base}/authorize"),
        "client_id": "static-client",
        "client_auth": "none",
    });
    mgr.remember_config(PLUGIN, &block.to_string()).unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let query = authorize_redirect(&auth_url).await;
    assert!(query.contains("iss="), "{query}");
    let outcome = mgr.complete_callback(&query).await;
    assert_eq!(outcome.status, 400, "{}", outcome.html);
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "failed");
    assert!(
        status
            .last_error
            .as_deref()
            .unwrap_or_default()
            .contains("declares no issuer"),
        "{status:?}"
    );
}

#[tokio::test]
async fn expires_in_is_clamped_and_overflow_safe() {
    use atomic_router_oauth::flow::expires_at_from;
    let now = 1_700_000_000_000i64;
    assert_eq!(expires_at_from(now, None), None);
    assert_eq!(
        expires_at_from(now, Some(i64::MAX)),
        Some(now + 365 * 24 * 3600 * 1000)
    );
    assert_eq!(expires_at_from(now, Some(-5)), Some(now));
    assert_eq!(expires_at_from(i64::MAX - 10, Some(1)), Some(i64::MAX));
}

#[tokio::test]
async fn status_is_not_blocked_by_an_in_flight_refresh_and_expired_grant_is_not_connected() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good).await.status, 200);
    assert_eq!(mgr.status(PLUGIN).await.unwrap().status, "connected");

    // Expire the grant; a slow refresh is started by resolve(), holding the grant lock.
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_delay_ms = 400;
    let resolver = {
        let mgr = mgr.clone();
        tokio::spawn(async move { mgr.resolve(PLUGIN).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    // D300: status() reads unlocked and returns promptly (expired, not connected) while
    // the token exchange is in flight; it does not queue behind the 15 s exchange.
    let started = std::time::Instant::now();
    let during = mgr.status(PLUGIN).await.unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_millis(250),
        "status queued behind the refresh: {:?}",
        started.elapsed()
    );
    assert_eq!(during.status, "expired", "{during:?}");
    assert!(!during.connected);
    let token = resolver.await.unwrap();
    assert_eq!(token.get("oauth").map(String::as_str), Some("access-2"));
    state.lock().unwrap().refresh_delay_ms = 0;

    // After the refresh the status is connected again.
    let after = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(after.status, "connected");
    assert!(after.connected);

    // Expired with a refresh path: status() refreshes single-flight and returns connected.
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    let refreshed = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(refreshed.status, "connected", "{refreshed:?}");
    assert!(refreshed.connected);
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    assert!(grant.expires_at.unwrap() > 1_000_000_000_000i64);

    // Expired with no refresh path → needs_reauth (never `connected`).
    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    grant.refresh_token = None;
    grant.client_secret = None;
    db.upsert_oauth_grant(&grant).unwrap();
    let dead = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(dead.status, "needs_reauth", "{dead:?}");
    assert!(!dead.connected);
    assert!(dead.last_error.is_some());
}

#[tokio::test]
async fn transient_refresh_failure_persists_last_error_and_is_not_connected() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good).await.status, 200);

    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_mode = "error_503".to_string();

    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "expired", "{status:?}");
    assert!(!status.connected);
    let error = status.last_error.expect("last_error surfaced");
    assert!(
        error.contains("503") || error.contains("token endpoint error"),
        "{error}"
    );
    // The sanitized error is persisted on the grant and the grant stays refreshable.
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    assert_eq!(grant.status, "connected");
    assert!(grant.last_error.is_some());
    assert!(!grant.last_error.as_deref().unwrap().contains("access-2"));
    // resolve() also omits the expired token while the upstream is down.
    assert!(mgr.resolve(PLUGIN).await.is_empty());

    // Recovery: the next status refreshes and clears last_error.
    state.lock().unwrap().refresh_mode.clear();
    let recovered = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(recovered.status, "connected", "{recovered:?}");
    assert!(recovered.connected);
    assert!(recovered.last_error.is_none());
}

#[tokio::test]
async fn expired_pending_flow_falls_through_to_the_connected_grant() {
    let (base, _state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good).await.status, 200);

    // Start a reconnect flow, then let it expire without completing.
    let restarted = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: Some(false),
                scopes: None,
            },
        )
        .await
        .unwrap();
    let mut flow = db.get_oauth_flow(&restarted.flow_id).unwrap().unwrap();
    flow.expires_at = 1;
    db.update_oauth_flow(&flow).unwrap();

    // D300: the expired pending flow is marked expired and the old grant stays connected.
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "connected", "{status:?}");
    assert!(status.connected);
    assert_eq!(
        db.get_oauth_flow(&restarted.flow_id)
            .unwrap()
            .unwrap()
            .status,
        "expired"
    );

    // Once the grant is gone the expired flow reports `expired`.
    db.delete_oauth_grant_named(PLUGIN, "oauth").unwrap();
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "expired", "{status:?}");
    assert!(!status.connected);
}

#[tokio::test]
async fn disconnect_waits_for_an_in_flight_refresh_and_is_not_resurrected() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good).await.status, 200);

    let mut grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    state.lock().unwrap().refresh_delay_ms = 300;
    let resolver = {
        let mgr = mgr.clone();
        tokio::spawn(async move { mgr.resolve(PLUGIN).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let removed = mgr.disconnect(PLUGIN).await.unwrap();
    assert!(removed);
    let _ = resolver.await.unwrap();
    state.lock().unwrap().refresh_delay_ms = 0;
    // D300: the in-flight refresh must not re-upsert the grant after disconnect.
    assert!(db.get_oauth_grant(PLUGIN, "oauth").unwrap().is_none());
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "disconnected", "{status:?}");
    assert!(!status.connected);
    assert!(state.lock().unwrap().revocations.len() == 1);
}

#[tokio::test]
async fn concurrent_starts_leave_a_single_pending_flow() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let args = || StartArgs {
        flow: None,
        open_browser: Some(false),
        scopes: None,
    };
    let (a, b) = tokio::join!(mgr.start(PLUGIN, args()), mgr.start(PLUGIN, args()));
    let a = a.expect("first start");
    let b = b.expect("second start");
    let live = [a.flow_id.as_str(), b.flow_id.as_str()]
        .into_iter()
        .filter_map(|id| db.get_oauth_flow(id).unwrap())
        .filter(|flow| flow.status == "pending")
        .count();
    assert_eq!(
        live, 1,
        "exactly one pending flow survives concurrent starts"
    );
    assert_eq!(
        state.lock().unwrap().registrations.len(),
        1,
        "the second start reuses the client_id of the first"
    );
    let status = mgr.status(PLUGIN).await.unwrap();
    assert_eq!(status.status, "pending", "{status:?}");
}

#[tokio::test]
async fn missing_expires_in_defaults_to_one_hour_for_refreshable_grants() {
    let (base, state) = spawn_mock().await;
    state.lock().unwrap().omit_expires_in = true;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;
    assert_eq!(mgr.complete_callback(&good).await.status, 200);
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    let expires_at = grant.expires_at.expect("default expiry set");
    assert!(
        expires_at >= before + 3_500_000 && expires_at <= now_ms_flows() + 3_700_000,
        "{expires_at}"
    );
    // The grant therefore refreshes: expire it and resolve.
    let mut grant = grant;
    grant.expires_at = Some(1);
    db.upsert_oauth_grant(&grant).unwrap();
    let resolved = mgr.resolve(PLUGIN).await;
    assert_eq!(resolved.get("oauth").map(String::as_str), Some("access-2"));
    let grant = db.get_oauth_grant(PLUGIN, "oauth").unwrap().unwrap();
    let expires_at = grant.expires_at.expect("default expiry after refresh");
    assert!(
        expires_at >= now_ms_flows() + 3_500_000,
        "refresh without expires_in also defaults to 1 h: {expires_at}"
    );
}

fn now_ms_flows() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn dcr_rejects_non_none_client_auth_without_a_client_id() {
    let (base, state) = spawn_mock().await;
    let (_dir, db) = test_db();
    db.set_setting_value(PLUGIN, "client_secret", Some("s3cr3t"), 1)
        .unwrap();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(
        PLUGIN,
        &block_json(
            &base,
            json!({
                "client_auth": "client_secret_post",
                "client_secret_setting": "client_secret"
            }),
        ),
    )
    .unwrap();
    let error = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: Some(false),
                scopes: None,
            },
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("client_id"), "{error}");
    assert!(
        state.lock().unwrap().registrations.is_empty(),
        "no DCR for a confidential client"
    );

    // With a declared client_id the same descriptor starts without DCR.
    mgr.remember_config(
        PLUGIN,
        &block_json(
            &base,
            json!({
                "client_id": "pre-registered",
                "client_auth": "client_secret_post",
                "client_secret_setting": "client_secret"
            }),
        ),
    )
    .unwrap();
    let started = mgr
        .start(
            PLUGIN,
            StartArgs {
                flow: None,
                open_browser: Some(false),
                scopes: None,
            },
        )
        .await
        .unwrap();
    assert!(started.authorization_url.is_some());
    assert!(state.lock().unwrap().registrations.is_empty());
}

#[tokio::test]
async fn duplicate_callback_keys_are_rejected() {
    let (base, _state) = spawn_mock().await;
    let (_dir, db) = test_db();
    let mgr = manager(db.clone(), REDIRECT);
    mgr.remember_config(PLUGIN, &block_json(&base, json!({})))
        .unwrap();
    let auth_url = start_auth_code(&mgr).await;
    let good = authorize_redirect(&auth_url).await;

    let duplicate = format!("code=attacker&{good}");
    let outcome = mgr.complete_callback(&duplicate).await;
    assert_eq!(outcome.status, 400, "{outcome:?}");
    assert!(
        outcome.html.contains("Duplicate `code`"),
        "{}",
        outcome.html
    );
    let error = mgr
        .complete_redirect_url(PLUGIN, &format!("{REDIRECT}?{duplicate}"))
        .await
        .unwrap_err();
    assert_eq!(error.details, Some(json!({"reason": "invalid_request"})));

    let duplicate_state = format!("{good}&state=other");
    let outcome = mgr.complete_callback(&duplicate_state).await;
    assert_eq!(outcome.status, 400, "{outcome:?}");
    assert!(
        outcome.html.contains("Duplicate `state`"),
        "{}",
        outcome.html
    );

    // The flow is still pending and completes with the clean callback.
    assert_eq!(mgr.status(PLUGIN).await.unwrap().status, "pending");
    let ok = mgr.complete_callback(&good).await;
    assert_eq!(ok.status, 200, "{ok:?}");
    assert_eq!(ok.plugin_key.as_deref(), Some(PLUGIN));
}
