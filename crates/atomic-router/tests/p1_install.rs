//! P1 named tests (spec/implementation-plan.md "Test plan — named cases").

mod harness;
mod support;

use atomic_router_shared::error::ErrorKind;
use atomic_router_shared::naming::sha256_hex;
use atomic_router_shared::price::{Price, PriceRule, sort_price};
use atomic_router_shared::surface::PluginStatus;
use atomic_router_shared::surface::SettingKind;
use atomic_router_shared::surface::Surface;
use atomic_router_shared::validate::{validate, validate_setting_value};
use harness::Harness;
use serde_json::{Value, json};
use tempfile::tempdir;

async fn admin_request(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (u16, Value) {
    let mut request =
        reqwest::Client::new().request(method, h.admin_url(&format!("/api/v1/admin{path}")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::GET, path, None, Some(&h.admin_token)).await
}

async fn admin_post(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(
        h,
        reqwest::Method::POST,
        path,
        Some(body),
        Some(&h.admin_token),
    )
    .await
}

async fn admin_put(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    admin_request(
        h,
        reqwest::Method::PUT,
        path,
        Some(body),
        Some(&h.admin_token),
    )
    .await
}

async fn admin_delete(h: &Harness, path: &str) -> (u16, Value) {
    admin_request(h, reqwest::Method::DELETE, path, None, Some(&h.admin_token)).await
}

fn fts_rows(h: &Harness) -> i64 {
    let conn = rusqlite::Connection::open(&h.database_path).unwrap();
    conn.query_row("SELECT count(*) FROM entries_fts", [], |row| row.get(0))
        .unwrap()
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

const LOCAL_KEY: &str = "local:atomic_router_test_plugin";
const LOCAL_SLUG: &str = "local_atomic_router_test_plugin";

#[tokio::test]
async fn p1_install_local_test_plugin() {
    let upstream_id = "local1";
    let base = support::base(upstream_id);
    let h = Harness::start();
    let wasm_path = support::test_plugin_wasm_path();
    let wasm = support::test_plugin_wasm_bytes();
    let source = wasm_path.to_string_lossy().to_string();

    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "install failed: {body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["id"], LOCAL_KEY);
    assert_eq!(body["plugin_key"], LOCAL_KEY);
    assert_eq!(body["slug"], LOCAL_SLUG);
    assert_eq!(body["source"], "local");
    assert_eq!(body["source_ref"], source);
    assert!(body["version"].is_null());
    assert_eq!(body["sha256"], sha256_hex(&wasm));
    assert_eq!(body["contract"], "atomic-router:provider@0.4.0");
    assert_eq!(body["hosts"], json!(["127.0.0.1"]));
    assert!(body["status_error"].is_null());
    assert!(body["described_at"].as_i64().unwrap() > 0);
    assert_eq!(support::install_hits(upstream_id), 1);
    let plugin_id = body["id"].as_str().unwrap().to_string();

    // admin_plugins_get: plugin, descriptor view and setting descriptors.
    let (status, get) = admin_get(&h, &format!("/plugins/{}", pid(&plugin_id))).await;
    assert_eq!(status, 200, "{get}");
    assert_eq!(get["plugin"]["id"], plugin_id);
    assert_eq!(get["plugin"]["status"], "active");
    let descriptor = &get["descriptor"];
    assert_eq!(descriptor["contract"], "atomic-router:provider@0.4.0");
    assert_eq!(descriptor["hosts"], json!(["127.0.0.1"]));
    let models = descriptor["models"].as_array().unwrap();
    assert_eq!(models.len(), 6);
    let chat = models
        .iter()
        .find(|model| model["declared_name"] == "test-chat")
        .expect("test-chat model");
    assert_eq!(chat["surface"], "chat");
    assert_eq!(chat["capabilities"], json!(["streaming", "tools"]));
    assert_eq!(chat["price"]["currency"], "USD");
    assert_eq!(chat["price"]["rules"][0]["measure"], "input_tokens");
    for (name, surface) in [
        ("test-embed", "embedding"),
        ("test-decide", "decision"),
        ("test-tts", "audio_tts"),
        ("test-stt", "audio_stt"),
        ("test-realtime", "realtime"),
    ] {
        let model = models
            .iter()
            .find(|model| model["declared_name"] == name)
            .unwrap_or_else(|| panic!("missing model {name}"));
        assert_eq!(model["surface"], surface);
    }
    let entries = descriptor["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let echo = entries
        .iter()
        .find(|entry| entry["manifest"]["name"] == "echo")
        .expect("echo entry");
    assert_eq!(echo["kind"], "tool");
    assert_eq!(echo["manifest"]["input_schema"], json!({"type": "object"}));
    assert!(echo["manifest"]["output_schema"].is_null());
    assert_eq!(echo["manifest"]["tags"], json!(["echo", "test"]));
    let image = entries
        .iter()
        .find(|entry| entry["manifest"]["name"] == "image")
        .expect("image entry");
    assert_eq!(image["kind"], "media");
    assert_eq!(descriptor["skills"][0]["name"], "test-skill");
    let settings = get["settings"].as_array().unwrap();
    assert_eq!(settings.len(), 4);
    let api_key = settings
        .iter()
        .find(|setting| setting["name"] == "api_key")
        .unwrap();
    assert_eq!(api_key["kind"], "secret");
    assert_eq!(api_key["required"], true);
    assert!(api_key["default"].is_null());
    let upstream = settings
        .iter()
        .find(|setting| setting["name"] == "upstream_url")
        .unwrap();
    assert_eq!(upstream["kind"], "url");
    assert_eq!(upstream["default"], "http://127.0.0.1:18080");

    // DB rows: plugin active, described_at set, catalog + settings descriptors present.
    let db = harness::open_db(&h);
    let plugins = db.list_plugins().unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].plugin_key, LOCAL_KEY);
    assert_eq!(plugins[0].status, PluginStatus::Active);
    assert!(plugins[0].described_at > 0);
    let models = db.list_models().unwrap();
    assert_eq!(models.len(), 6);
    let entries = db.list_entries().unwrap();
    assert_eq!(entries.len(), 2);
    let echo_mcp = atomic_router_shared::naming::mcp_name(LOCAL_KEY, "echo");
    assert_eq!(echo_mcp, "local_atomic_router_test_plugin__echo");
    assert!(entries.iter().any(|entry| entry.mcp_name == echo_mcp));
    assert_eq!(db.list_setting_descriptors(LOCAL_KEY).unwrap().len(), 4);
    let rows = db.list_settings(Some(LOCAL_KEY)).unwrap();
    assert_eq!(rows.len(), 4);
    let upstream_row = rows.iter().find(|row| row.name == "upstream_url").unwrap();
    assert_eq!(upstream_row.value.as_deref(), Some(base.as_str()));
    let api_key_row = rows.iter().find(|row| row.name == "api_key").unwrap();
    assert!(api_key_row.value.is_none());
    assert_eq!(db.list_skills().unwrap().len(), 1);
    assert_eq!(db.list_skills().unwrap()[0].name, "test-skill");
    assert_eq!(fts_rows(&h), 2);

    // Module copied and data directory created.
    let plugin_dir = h.managed_dir.join("plugins").join(LOCAL_SLUG);
    assert_eq!(std::fs::read(plugin_dir.join("module.wasm")).unwrap(), wasm);
    assert!(plugin_dir.join("data").is_dir());

    // Settings are writable via the admin REST API.
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/behavior", pid(&plugin_id)),
        json!({"value": "error"}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["value"], "error");
    assert_eq!(body["plugin_id"], plugin_id);
    assert_eq!(body["name"], "behavior");

    let (status, list) = admin_get(&h, &format!("/settings?plugin_id={}", pid(&plugin_id))).await;
    assert_eq!(status, 200);
    let behavior = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "behavior")
        .unwrap();
    assert_eq!(behavior["value"], "error");

    // Secrets are masked unless reveal=true; {"value": null} clears.
    let (status, _) = admin_put(
        &h,
        &format!("/settings/{}/api_key", pid(&plugin_id)),
        json!({"value": "sk-test"}),
    )
    .await;
    assert_eq!(status, 200);
    let (_, list) = admin_get(&h, &format!("/settings?plugin_id={}", pid(&plugin_id))).await;
    let key = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "api_key")
        .unwrap();
    assert_eq!(key["value"], "••••");
    let (_, list) = admin_get(
        &h,
        &format!("/settings?plugin_id={}&reveal=true", pid(&plugin_id)),
    )
    .await;
    let key = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "api_key")
        .unwrap();
    assert_eq!(key["value"], "sk-test");
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/api_key", pid(&plugin_id)),
        json!({"value": null}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(body["value"].is_null());

    // Kind validation, undeclared setting, missing bearer token.
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/upstream_url", pid(&plugin_id)),
        json!({"value": "not a url"}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "value");
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/nope", pid(&plugin_id)),
        json!({"value": "x"}),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"]["code"], "not_found");

    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins", None, None).await;
    assert_eq!(status, 401);
    assert_eq!(body["error"]["code"], "unauthorized");
}

#[tokio::test]
async fn p1_install_incompatible_record() {
    let dir = tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/conformance/fixtures/wasm/incompatible.wasm");
    let fixture_bytes = std::fs::read(&fixture).expect("incompatible.wasm fixture");
    let incompatible_path = dir.path().join("incompatible.wasm");
    std::fs::write(&incompatible_path, &fixture_bytes).unwrap();

    let h = Harness::start();
    // An incompatible install ignores the settings map entirely (D107).
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": incompatible_path.to_string_lossy(), "settings": { "bogus": "x" } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "incompatible");
    // Rebuilt fixture (typed 0.3.0 WIT, descriptor returns the old 0.1.0 contract string).
    assert_eq!(body["contract"], "atomic-router:provider@0.1.0");
    assert_eq!(body["described_at"], 0);
    assert_eq!(body["hosts"], json!([]));
    assert_eq!(body["plugin_key"], "local:incompatible");
    assert_eq!(body["slug"], "local_incompatible");
    assert_eq!(body["sha256"], sha256_hex(&fixture_bytes));
    assert!(body["status_error"].is_string());
    let status_error = body["status_error"].as_str().unwrap();
    assert!(
        status_error.contains("older provider contract")
            && status_error.contains("atomic-router:provider@0.4.0")
            && status_error.contains("reinstall the plugin from a v0.5.0 release asset"),
        "contract mismatch records an actionable message: {body}"
    );

    // Module copied, no data dir, no catalog rows, no setting descriptors.
    let dir_slug = h.managed_dir.join("plugins/local_incompatible");
    assert_eq!(
        std::fs::read(dir_slug.join("module.wasm")).unwrap(),
        fixture_bytes
    );
    assert!(!dir_slug.join("data").exists());
    let db = harness::open_db(&h);
    assert_eq!(db.list_plugins().unwrap().len(), 1);
    assert_eq!(
        db.list_plugins().unwrap()[0].status,
        PluginStatus::Incompatible
    );
    assert!(db.list_models().unwrap().is_empty());
    assert!(db.list_entries().unwrap().is_empty());
    assert!(db.list_skills().unwrap().is_empty());
    assert!(
        db.list_setting_descriptors("local:incompatible")
            .unwrap()
            .is_empty()
    );
    assert_eq!(fts_rows(&h), 0);

    // Reinstall the same key with the good module replaces the record.
    let good_bytes = support::test_plugin_wasm_bytes();
    std::fs::write(&incompatible_path, &good_bytes).unwrap();
    let base = support::base("incompat_good");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": incompatible_path.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["id"], "local:incompatible");
    assert_eq!(body["plugin_key"], "local:incompatible");
    assert_eq!(body["contract"], "atomic-router:provider@0.4.0");
    assert_eq!(body["hosts"], json!(["127.0.0.1"]));
    assert!(body["described_at"].as_i64().unwrap() > 0);
    assert!(body["status_error"].is_null());
    let db = harness::open_db(&h);
    assert_eq!(db.list_plugins().unwrap()[0].status, PluginStatus::Active);
    assert_eq!(db.list_models().unwrap().len(), 6);
    assert_eq!(db.list_entries().unwrap().len(), 2);
    assert_eq!(
        std::fs::read(dir_slug.join("module.wasm")).unwrap(),
        good_bytes
    );
}

#[tokio::test]
async fn p1_install_hook_failure_rolls_back() {
    let upstream_id = "hookfail";
    let base = support::base(upstream_id);
    support::set_install_status(upstream_id, 500);
    let h = Harness::start();
    let source = support::test_plugin_wasm_path()
        .to_string_lossy()
        .to_string();

    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "install");
    // The hook received the install request's settings (it reached the fake upstream).
    assert_eq!(support::install_hits(upstream_id), 1);

    // Nothing persisted: no record, catalog, settings, module or data dir.
    let (_, list) = admin_get(&h, "/plugins").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    let db = harness::open_db(&h);
    assert!(db.list_plugins().unwrap().is_empty());
    assert!(db.list_models().unwrap().is_empty());
    assert!(db.list_entries().unwrap().is_empty());
    assert!(db.list_settings(None).unwrap().is_empty());
    assert!(db.list_skills().unwrap().is_empty());
    assert_eq!(fts_rows(&h), 0);
    let plugin_dir = h.managed_dir.join("plugins").join(LOCAL_SLUG);
    assert!(
        !plugin_dir.exists(),
        "a failed fresh install leaves no plugins/<slug> dir"
    );
}

#[tokio::test]
async fn p1_install_update_keeps_state() {
    let upstream_id = "ghupdate";
    let base = support::base(upstream_id);
    let github_base = support::base_url();
    let h = Harness::start_with_env(
        "",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str())],
    );
    let source_v1 = "github:org/repo:v1:test-plugin.wasm";
    let source_v2 = "github:org/repo:v2:test-plugin.wasm";
    let key = "github:org/repo:test-plugin.wasm";
    let slug = "github_org_repo__test-plugin.wasm";

    let (status, v1) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source_v1, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{v1}");
    assert_eq!(v1["status"], "active");
    assert_eq!(v1["id"], source_v1);
    assert_eq!(v1["plugin_key"], key);
    assert_eq!(v1["slug"], slug);
    assert_eq!(v1["source"], "github");
    assert_eq!(v1["source_ref"], source_v1);
    assert_eq!(v1["version"], "v1");
    assert_eq!(v1["hosts"], json!(["127.0.0.1"]));
    let installed_at = v1["installed_at"].as_i64().unwrap();
    let described_at_v1 = v1["described_at"].as_i64().unwrap();

    // Operator price written directly through `store` on the test-chat model row (D107).
    let db = harness::open_db(&h);
    let operator_price = Price {
        currency: "USD".to_string(),
        rules: vec![PriceRule {
            measure: "input_tokens".to_string(),
            rate: 9.0,
            per: 1000.0,
        }],
    };
    let operator_sort = sort_price(Surface::Chat, &operator_price);
    assert!(
        db.set_model_price(
            key,
            Surface::Chat,
            "test-chat",
            &operator_price,
            operator_sort
        )
        .unwrap()
    );

    // Setting value and data-dir content survive an update.
    let (status, _) = admin_put(
        &h,
        &format!("/settings/{}/api_key", pid(source_v1)),
        json!({ "value": "key-v1" }),
    )
    .await;
    assert_eq!(status, 200);
    let data_dir = h.managed_dir.join("plugins").join(slug).join("data");
    std::fs::write(data_dir.join("state.txt"), "keep").unwrap();

    // New tag, same key.
    let (status, v2) = admin_post(&h, "/plugins", json!({ "source": source_v2 })).await;
    assert_eq!(status, 200, "{v2}");
    assert_eq!(v2["status"], "active");
    assert_eq!(v2["id"], source_v2);
    assert_eq!(v2["plugin_key"], key);
    assert_eq!(v2["slug"], slug);
    assert_eq!(v2["version"], "v2");
    assert_eq!(
        v2["installed_at"], installed_at,
        "installed_at is preserved"
    );
    assert!(v2["described_at"].as_i64().unwrap() >= described_at_v1);
    assert_eq!(support::install_hits(upstream_id), 2);

    // Setting value survives.
    let (_, list) = admin_get(
        &h,
        &format!("/settings?plugin_id={}&reveal=true", pid(source_v2)),
    )
    .await;
    let api_key = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "api_key")
        .expect("api_key row");
    assert_eq!(api_key["value"], "key-v1");

    // Operator price survives: effective price is the operator one, price_source operator.
    let db = harness::open_db(&h);
    let row = db
        .get_model(key, Surface::Chat, "test-chat")
        .unwrap()
        .expect("test-chat row");
    assert_eq!(row.price_source.as_str(), "operator");
    assert_eq!(row.price, operator_price);
    assert!((row.sort_price - operator_sort).abs() < 1e-12);
    assert_ne!(row.plugin_price, operator_price);
    assert_eq!(row.plugin_price.rules[0].rate, 1.0);

    // Data dir survives.
    assert_eq!(
        std::fs::read_to_string(data_dir.join("state.txt")).unwrap(),
        "keep"
    );
    assert_eq!(db.list_models().unwrap().len(), 6);
    assert_eq!(db.list_entries().unwrap().len(), 2);
}

#[tokio::test]
async fn p1_install_update_hook_failure_rolls_back() {
    let upstream_id = "ghrollback";
    let base = support::base(upstream_id);
    let github_base = support::base_url();
    let h = Harness::start_with_env(
        "",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str())],
    );
    let source_v1 = "github:org/repo:v1:test-plugin.wasm";
    let source_v2 = "github:org/repo:v2:test-plugin.wasm";
    let key = "github:org/repo:test-plugin.wasm";
    let slug = "github_org_repo__test-plugin.wasm";

    let (status, v1) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source_v1, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{v1}");
    let sha_v1 = v1["sha256"].as_str().unwrap().to_string();
    let described_v1 = v1["described_at"].as_i64().unwrap();
    let updated_v1 = v1["updated_at"].as_i64().unwrap();

    let (status, _) = admin_put(
        &h,
        &format!("/settings/{}/api_key", pid(source_v1)),
        json!({ "value": "key-v1" }),
    )
    .await;
    assert_eq!(status, 200);
    let db = harness::open_db(&h);
    let operator_price = Price {
        currency: "USD".to_string(),
        rules: vec![PriceRule {
            measure: "output_tokens".to_string(),
            rate: 7.0,
            per: 1000.0,
        }],
    };
    let operator_sort = sort_price(Surface::Chat, &operator_price);
    db.set_model_price(
        key,
        Surface::Chat,
        "test-chat",
        &operator_price,
        operator_sort,
    )
    .unwrap();
    drop(db);
    let data_dir = h.managed_dir.join("plugins").join(slug).join("data");
    std::fs::write(data_dir.join("state.txt"), "keep").unwrap();

    // The update's install hook fails.
    support::set_install_status(upstream_id, 500);
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source_v2, "settings": { "api_key": "changed" } }),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "install");
    assert_eq!(support::install_hits(upstream_id), 2);

    // Previous record, module and catalog restored; child rows/settings/data dir survive.
    let (status, get) = admin_get(&h, &format!("/plugins/{}", pid(key))).await;
    assert_eq!(status, 200, "{get}");
    assert_eq!(get["plugin"]["id"], source_v1);
    assert_eq!(get["plugin"]["version"], "v1");
    assert_eq!(get["plugin"]["sha256"], sha_v1);
    assert_eq!(get["plugin"]["updated_at"], updated_v1);
    assert_eq!(get["plugin"]["described_at"], described_v1);
    assert_eq!(get["plugin"]["status"], "active");
    assert!(get["plugin"]["status_error"].is_null());
    assert_eq!(get["plugin"]["hosts"], json!(["127.0.0.1"]));
    assert_eq!(get["descriptor"]["models"].as_array().unwrap().len(), 6);
    assert_eq!(get["descriptor"]["entries"].as_array().unwrap().len(), 2);
    assert_eq!(get["settings"].as_array().unwrap().len(), 4);

    let module =
        std::fs::read(h.managed_dir.join("plugins").join(slug).join("module.wasm")).unwrap();
    assert_eq!(sha256_hex(&module), sha_v1);

    let (_, list) = admin_get(
        &h,
        &format!("/settings?plugin_id={}&reveal=true", pid(source_v1)),
    )
    .await;
    let api_key = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "api_key")
        .expect("api_key row");
    assert_eq!(
        api_key["value"], "key-v1",
        "previous setting value restored"
    );

    let db = harness::open_db(&h);
    let row = db
        .get_model(key, Surface::Chat, "test-chat")
        .unwrap()
        .unwrap();
    assert_eq!(row.price_source.as_str(), "operator");
    assert_eq!(row.price, operator_price);
    assert!((row.sort_price - operator_sort).abs() < 1e-12);
    assert_eq!(db.list_models().unwrap().len(), 6);
    assert_eq!(
        std::fs::read_to_string(data_dir.join("state.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn p1_remove_deletes_all() {
    let upstream_id = "remove1";
    let base = support::base(upstream_id);
    let h = Harness::start();
    let source = support::test_plugin_wasm_path()
        .to_string_lossy()
        .to_string();
    let (status, plugin) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{plugin}");
    let plugin_id = plugin["id"].as_str().unwrap().to_string();
    let dir = h.managed_dir.join("plugins").join(LOCAL_SLUG);
    std::fs::write(dir.join("data/state.txt"), "x").unwrap();
    assert!(dir.join("module.wasm").exists());

    let (status, body) = admin_delete(&h, &format!("/plugins/{}", pid(&plugin_id))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({ "removed": true }));

    let (status, body) = admin_get(&h, &format!("/plugins/{}", pid(&plugin_id))).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    let (_, list) = admin_get(&h, "/plugins").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);

    let db = harness::open_db(&h);
    assert!(db.list_plugins().unwrap().is_empty());
    assert!(db.list_models().unwrap().is_empty());
    assert!(db.list_entries().unwrap().is_empty());
    assert!(db.list_settings(None).unwrap().is_empty());
    assert!(db.list_skills().unwrap().is_empty());
    assert_eq!(fts_rows(&h), 0);
    assert!(!dir.exists(), "plugin directory (module + data) removed");

    let (status, body) = admin_delete(&h, &format!("/plugins/{}", pid(&plugin_id))).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
}

fn valid_descriptor() -> Value {
    json!({
        "contract": "atomic-router:provider@0.4.0",
        "models": [{
            "declared_name": "claude-sonnet-5.5",
            "surface": "chat",
            "capabilities": ["streaming", "tools"],
            "price": {"currency": "USD", "rules": [{"measure": "input_tokens", "rate": 3.0, "per": 1000000}]}
        }],
        "entries": [{
            "kind": "tool",
            "manifest": {
                "name": "echo",
                "description": "echo",
                "input_schema": {"type": "object"},
                "output_schema": null,
                "tags": ["echo"],
                "price": {"currency": "USD", "rules": [{"measure": "calls", "rate": 0.01, "per": 1}]}
            }
        }],
        "skills": [{
            "name": "test-skill",
            "description": "skill",
            "files": [{"path": "SKILL.md", "contents": "---\nname: test-skill\ndescription: s\n---\nbody"}]
        }],
        "settings": [{
            "name": "api_key",
            "kind": "secret",
            "required": true,
            "default": null,
            "description": "key"
        }],
        "hosts": ["127.0.0.1"],
        "dependencies": [],
        "catalog_ttl_s": 0
    })
}

fn expect_kind(descriptor: &Value, kind: ErrorKind) {
    let errors = validate("local:demo", descriptor)
        .expect_err(&format!("descriptor should be invalid:\n{descriptor}"));
    assert_eq!(
        errors.kind(),
        Some(kind),
        "wrong kind for {descriptor}: {:?}",
        errors
    );
    if kind == ErrorKind::InvalidDescriptor {
        assert!(!errors.descriptor.is_empty());
    }
    if kind == ErrorKind::InvalidSkill {
        assert!(!errors.skill.is_empty());
    }
    if kind == ErrorKind::Conflict {
        assert!(!errors.conflicts.is_empty());
    }
}

fn expect_conflict(descriptor: &Value, needle: &str) {
    let errors = validate("local:demo", descriptor).expect_err("expected conflict");
    assert_eq!(errors.kind(), Some(ErrorKind::Conflict), "{errors:?}");
    assert!(
        errors.conflicts.iter().any(|name| name.contains(needle)),
        "{:?} should contain {needle}",
        errors.conflicts
    );
}

#[test]
fn p1_descriptor_validation() {
    // A valid descriptor passes.
    assert_eq!(validate("local:demo", &valid_descriptor()), Ok(()));

    // Counts: <= 8192 models, <= 8192 entries, <= 64 settings, <= 64 hosts, <= 16 skills
    // (D147 raised the model/entry caps).
    let mut d = valid_descriptor();
    d["models"] = Value::Array(
        (0..8193)
            .map(|index| {
                json!({
                    "declared_name": format!("m{index}"),
                    "surface": "chat",
                    "capabilities": [],
                    "price": {"currency": "USD", "rules": []}
                })
            })
            .collect(),
    );
    expect_kind(&d, ErrorKind::InvalidDescriptor);

    let mut d = valid_descriptor();
    d["entries"] = Value::Array(
        (0..8193)
            .map(|index| {
                json!({
                    "kind": "tool",
                    "manifest": {
                        "name": format!("e{index}"),
                        "description": "e",
                        "input_schema": {"type": "object"},
                        "tags": [],
                        "price": {"currency": "USD", "rules": []}
                    }
                })
            })
            .collect(),
    );
    expect_kind(&d, ErrorKind::InvalidDescriptor);

    let mut d = valid_descriptor();
    d["settings"] = Value::Array(
        (0..65)
            .map(|index| json!({"name": format!("s{index}"), "kind": "string", "required": false}))
            .collect(),
    );
    expect_kind(&d, ErrorKind::InvalidDescriptor);

    let mut d = valid_descriptor();
    d["hosts"] = Value::Array(
        (0..65)
            .map(|index| Value::String(format!("h{index}.example")))
            .collect(),
    );
    expect_kind(&d, ErrorKind::InvalidDescriptor);

    let mut d = valid_descriptor();
    d["skills"] = Value::Array(
        (0..17)
            .map(|index| {
                json!({
                    "name": format!("skill{index}"),
                    "description": "s",
                    "files": [{"path": "SKILL.md", "contents": "---\nname: s\ndescription: d\n---\n"}]
                })
            })
            .collect(),
    );
    expect_kind(&d, ErrorKind::InvalidSkill);

    // Model rules.
    for surface in [
        "chat",
        "realtime",
        "decision",
        "audio_tts",
        "audio_stt",
        "embedding",
    ] {
        let mut d = valid_descriptor();
        d["models"][0]["surface"] = json!(surface);
        assert_eq!(validate("local:demo", &d), Ok(()), "surface {surface}");
    }
    for bad_surface in ["tool", "media", "bogus"] {
        let mut d = valid_descriptor();
        d["models"][0]["surface"] = json!(bad_surface);
        expect_kind(&d, ErrorKind::InvalidDescriptor);
    }
    let mut d = valid_descriptor();
    d["models"][0]["declared_name"] = json!("");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["models"][0]["declared_name"] = json!("x".repeat(129));
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    let duplicate = d["models"][0].clone();
    d["models"].as_array_mut().unwrap().push(duplicate);
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["models"][0]["capabilities"] = json!(["streaming", "telepathy"]);
    expect_kind(&d, ErrorKind::InvalidDescriptor);

    // Entry rules.
    let mut d = valid_descriptor();
    d["entries"][0]["kind"] = json!("widget");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["name"] = json!("");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["name"] = json!("x".repeat(129));
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    let duplicate = d["entries"][0].clone();
    d["entries"].as_array_mut().unwrap().push(duplicate);
    // A duplicate (kind, name) also replicates its mcp_name, so the conflicts list wins.
    let errors = validate("local:demo", &d).unwrap_err();
    assert!(
        errors
            .descriptor
            .iter()
            .any(|message| message.contains("duplicate entry")),
        "{:?}",
        errors
    );
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["input_schema"] = json!("not an object");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["output_schema"] = json!("not an object");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["entries"][0]["kind"] = json!("tool");
    d["entries"][0]["manifest"]["name"] = json!("Echo");
    let mut second = d["entries"][0].clone();
    second["kind"] = json!("media");
    second["manifest"]["name"] = json!("echo");
    d["entries"].as_array_mut().unwrap().push(second);
    // (tool, Echo) and (media, echo) are distinct entries but normalize to one mcp_name.
    expect_conflict(&d, "local_demo__echo");

    // Price rules.
    for price in [
        json!({"currency": "EUR", "rules": []}),
        json!({"currency": "USD", "rules": [{"measure": "", "rate": 1.0, "per": 1.0}]}),
        json!({"currency": "USD", "rules": [{"measure": "x", "rate": -1.0, "per": 1.0}]}),
        json!({"currency": "USD", "rules": [{"measure": "x", "rate": 1.0, "per": 0.0}]}),
        json!({"currency": "USD", "rules": (0..65).map(|_| json!({"measure": "x", "rate": 1.0, "per": 1.0})).collect::<Vec<_>>()}),
    ] {
        let mut d = valid_descriptor();
        d["models"][0]["price"] = price;
        expect_kind(&d, ErrorKind::InvalidDescriptor);
    }

    // Setting rules.
    let mut d = valid_descriptor();
    d["settings"][0]["name"] = json!("");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["settings"][0] = json!({"name": "n", "kind": "color", "required": false});
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    let duplicate = d["settings"][0].clone();
    d["settings"].as_array_mut().unwrap().push(duplicate);
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    for (kind, default) in [("bool", "yes"), ("number", "abc"), ("url", "not a url")] {
        let mut d = valid_descriptor();
        d["settings"][0] =
            json!({"name": "n", "kind": kind, "required": false, "default": default});
        expect_kind(&d, ErrorKind::InvalidDescriptor);
    }
    for (kind, default) in [
        ("bool", "true"),
        ("number", "1.5"),
        ("url", "https://example.com/x"),
        ("string", ""),
        ("secret", "s"),
    ] {
        let mut d = valid_descriptor();
        d["settings"][0] =
            json!({"name": "n", "kind": kind, "required": false, "default": default});
        assert_eq!(validate("local:demo", &d), Ok(()), "{kind}={default}");
    }
    assert!(validate_setting_value(SettingKind::Bool, "true").is_ok());
    assert!(validate_setting_value(SettingKind::Bool, "1").is_err());

    // Skill rules.
    let mut d = valid_descriptor();
    d["skills"][0]["name"] = json!("");
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    let duplicate = d["skills"][0].clone();
    d["skills"].as_array_mut().unwrap().push(duplicate);
    expect_kind(&d, ErrorKind::InvalidSkill);
    for bad_path in ["/abs/SKILL.md", "../SKILL.md"] {
        let mut d = valid_descriptor();
        d["skills"][0]["files"][0]["path"] = json!(bad_path);
        expect_kind(&d, ErrorKind::InvalidSkill);
    }
    let mut d = valid_descriptor();
    d["skills"][0]["files"][0]["path"] = json!("README.md");
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    d["skills"][0]["files"][0]["contents"] = json!("no frontmatter");
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    d["skills"][0]["files"][0]["contents"] = json!("---\nname: test-skill\n---\nbody");
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    let mut files: Vec<Value> = (0..32)
        .map(|index| json!({"path": format!("f{index}.md"), "contents": "x"}))
        .collect();
    files.push(json!({"path": "SKILL.md", "contents": "---\nname: s\ndescription: d\n---\n"}));
    d["skills"][0]["files"] = Value::Array(files);
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    let big = format!(
        "---\nname: s\ndescription: d\n---\n{}",
        "x".repeat(128 * 1024)
    );
    d["skills"][0]["files"][0]["contents"] = json!(big);
    expect_kind(&d, ErrorKind::InvalidSkill);

    // Host rules.
    for bad in [
        json!(["ftp://example.com"]),
        json!(["EXAMPLE.com"]),
        json!(["example.com/path"]),
        json!(["*.example.com"]),
        json!(["example.com:0"]),
        json!(["example.com:70000"]),
        json!(["example.com", "example.com:443"]),
        json!(["example.com", "example.com"]),
    ] {
        let mut d = valid_descriptor();
        d["hosts"] = bad;
        expect_kind(&d, ErrorKind::InvalidDescriptor);
    }
    let mut d = valid_descriptor();
    d["hosts"] = json!(["example.com:443", "example.com:8443"]);
    assert_eq!(validate("local:demo", &d), Ok(()));
    // D225: optional schemes (http/https/ws/wss) are accepted.
    d["hosts"] = json!(["https://example.com", "wss://ws.example.com:443"]);
    assert_eq!(validate("local:demo", &d), Ok(()));

    // Reserved router names: mcp_name or normalized tool name.
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["name"] = json!("Search_Tool");
    expect_conflict(&d, "search_tool");
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["name"] = json!("admin_plugins_list");
    expect_conflict(&d, "admin_plugins_list");

    // Remaining rule rows: non-object descriptor, missing price/rules, non-string
    // default, non-array tags, empty host, empty skill path, valid output schema.
    let errors = validate("local:demo", &json!([])).unwrap_err();
    assert_eq!(errors.kind(), Some(ErrorKind::InvalidDescriptor));
    let mut d = valid_descriptor();
    d["models"][0].as_object_mut().unwrap().remove("price");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["models"][0]["price"]
        .as_object_mut()
        .unwrap()
        .remove("rules");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["settings"][0]["default"] = json!(123);
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["tags"] = json!("echo");
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["hosts"] = json!([""]);
    expect_kind(&d, ErrorKind::InvalidDescriptor);
    let mut d = valid_descriptor();
    d["skills"][0]["files"][0]["path"] = json!("");
    expect_kind(&d, ErrorKind::InvalidSkill);
    let mut d = valid_descriptor();
    d["entries"][0]["manifest"]["output_schema"] = json!({"type": "object"});
    assert_eq!(validate("local:demo", &d), Ok(()));

    // Exact-boundary counts are accepted: 256/1024/64/64/16.
    let mut d = valid_descriptor();
    d["models"] = Value::Array(
        (0..256)
            .map(|index| {
                json!({
                    "declared_name": format!("m{index}"),
                    "surface": "chat",
                    "capabilities": [],
                    "price": {"currency": "USD", "rules": []}
                })
            })
            .collect(),
    );
    d["entries"] = Value::Array(
        (0..1024)
            .map(|index| {
                json!({
                    "kind": "tool",
                    "manifest": {
                        "name": format!("e{index}"),
                        "description": "e",
                        "input_schema": {"type": "object"},
                        "tags": [],
                        "price": {"currency": "USD", "rules": []}
                    }
                })
            })
            .collect(),
    );
    d["settings"] = Value::Array(
        (0..64)
            .map(|index| json!({"name": format!("s{index}"), "kind": "string", "required": false}))
            .collect(),
    );
    d["hosts"] = Value::Array(
        (0..64)
            .map(|index| Value::String(format!("h{index}.example")))
            .collect(),
    );
    d["skills"] = Value::Array(
        (0..16)
            .map(|index| {
                json!({
                    "name": format!("skill{index}"),
                    "description": "s",
                    "files": [{"path": "SKILL.md", "contents": "---\nname: s\ndescription: d\n---\n"}]
                })
            })
            .collect(),
    );
    assert_eq!(validate("local:demo", &d), Ok(()));
}

#[tokio::test]
async fn p1_install_fetch_failures_and_settings_validation() {
    let h = Harness::start();
    let missing = h.home.path().join("missing.wasm");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": missing.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");

    let garbage = h.home.path().join("garbage.wasm");
    std::fs::write(&garbage, b"not a wasm component").unwrap();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": garbage.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");

    let source = support::test_plugin_wasm_path()
        .to_string_lossy()
        .to_string();
    let base = support::base("settings_check");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "bogus_setting": "x" } }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "bogus_setting");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": "not a url" } }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "upstream_url");
    let (_, list) = admin_get(&h, "/plugins").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);

    // The settings map is written pre-hook and the hook sees it.
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(support::install_hits("settings_check"), 1);

    // `{}` is not a valid settings_set body (only a string or null clears/validates).
    let plugin_id = body["id"].as_str().unwrap();
    let (status, body) = admin_put(
        &h,
        &format!("/settings/{}/behavior", pid(plugin_id)),
        json!({}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "value");
}

#[tokio::test]
async fn p1_install_max_plugin_bytes_enforced() {
    // `max_plugin_bytes` smaller than the test plugin wasm rejects at the fetch stage.
    let h = Harness::start_with("[limits]\nmax_plugin_bytes = 100\n");
    let source = support::test_plugin_wasm_path()
        .to_string_lossy()
        .to_string();
    let (status, body) = admin_post(&h, "/plugins", json!({ "source": source })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert_eq!(body["error"]["details"]["field"], "source");
    let (_, list) = admin_get(&h, "/plugins").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn p1_install_slug_and_mcp_name_conflicts() {
    let dir = tempdir().unwrap();
    let wasm = support::test_plugin_wasm_bytes();
    let base = support::base("conflicts");

    // Two local stems that normalize to the same slug: `Foo` vs `foo`.
    let upper = dir.path().join("Foo.wasm");
    let lower = dir.path().join("foo.wasm");
    std::fs::write(&upper, &wasm).unwrap();
    std::fs::write(&lower, &wasm).unwrap();
    let h = Harness::start();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": upper.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["slug"], "local_foo");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": lower.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["slug"], "local_foo");

    // `a.b` and `a_b` have different slugs but the same normalized mcp_name.
    let dotted = dir.path().join("a.b.wasm");
    let underscored = dir.path().join("a_b.wasm");
    std::fs::write(&dotted, &wasm).unwrap();
    std::fs::write(&underscored, &wasm).unwrap();
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": dotted.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["slug"], "local_a.b");
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": underscored.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(body["error"]["details"]["mcp_name"], "local_a_b__echo");
}

#[tokio::test]
async fn p1_admin_plugins_refresh() {
    let base = support::base("refresh1");
    let h = Harness::start();
    let source = support::test_plugin_wasm_path()
        .to_string_lossy()
        .to_string();
    let (status, plugin) = admin_post(
        &h,
        "/plugins",
        json!({ "source": source, "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{plugin}");
    let plugin_id = plugin["id"].as_str().unwrap().to_string();
    let described_at = plugin["described_at"].as_i64().unwrap();

    // Successful refresh on an active plugin: 200, active, described_at advances.
    let (status, refreshed) = admin_post(
        &h,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        json!({}),
    )
    .await;
    assert_eq!(status, 200, "{refreshed}");
    assert_eq!(refreshed["status"], "active");
    assert_eq!(refreshed["id"], plugin_id);
    assert!(refreshed["described_at"].as_i64().unwrap() >= described_at);
    let db = harness::open_db(&h);
    assert_eq!(db.list_models().unwrap().len(), 6);
    assert_eq!(db.list_entries().unwrap().len(), 2);

    // Unknown plugin: 404 not_found with the accepted short-ref candidates (D242).
    let (status, body) = admin_post(&h, "/plugins/nope/refresh", json!({})).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
    assert!(
        body["error"]["details"]["candidates"].is_array(),
        "unknown refresh ref lists candidates: {body}"
    );

    // Short plugin references resolve on refresh too (D242): slug and short name.
    let slug = refreshed["slug"].as_str().unwrap().to_string();
    let (status, by_slug) = admin_post(&h, &format!("/plugins/{slug}/refresh"), json!({})).await;
    assert_eq!(status, 200, "{by_slug}");
    assert_eq!(by_slug["id"], plugin_id);

    // Refresh of an incompatible plugin returns the record unchanged (200, no describe).
    let dir = tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/conformance/fixtures/wasm/incompatible.wasm");
    let incompatible_path = dir.path().join("incompatible.wasm");
    std::fs::copy(&fixture, &incompatible_path).unwrap();
    let (status, incompatible) = admin_post(
        &h,
        "/plugins",
        json!({ "source": incompatible_path.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 200, "{incompatible}");
    assert_eq!(incompatible["status"], "incompatible");
    let (status, refreshed) =
        admin_post(&h, "/plugins/local%3Aincompatible/refresh", json!({})).await;
    assert_eq!(status, 200, "{refreshed}");
    assert_eq!(refreshed["status"], "incompatible");
    assert_eq!(refreshed["contract"], "atomic-router:provider@0.1.0");
}

#[tokio::test]
async fn p1_install_old_contract_wasm_is_incompatible_at_install_and_refresh() {
    let h = Harness::start();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/conformance/fixtures/wasm/old-contract.wasm");
    let old_bytes = std::fs::read(&fixture).expect("old-contract.wasm fixture");
    let old_path = h.home.path().join("old-contract.wasm");
    std::fs::write(&old_path, &old_bytes).unwrap();

    // Install: a wasm typed by the 0.2.0 WIT is classified incompatible (not 502
    // install_failed) with the actionable status_error.
    let (status, body) = admin_post(
        &h,
        "/plugins",
        json!({ "source": old_path.to_string_lossy() }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "incompatible", "{body}");
    assert_eq!(body["contract"], "", "{body}");
    let message = body["status_error"].as_str().unwrap_or_default();
    assert!(
        message.contains("older provider contract")
            && message.contains("atomic-router:provider@0.4.0")
            && message.contains("reinstall the plugin from a v0.5.0 release asset"),
        "actionable status_error: {body}"
    );

    // Refresh/describe path: an active plugin whose module is replaced by the old wasm
    // becomes incompatible on refresh with the same actionable message.
    let base = support::base("old_refresh");
    let source = support::test_plugin_wasm_bytes();
    let good_path = h.home.path().join("good-refresh.wasm");
    std::fs::write(&good_path, source).unwrap();
    let (status, installed) = admin_post(
        &h,
        "/plugins",
        json!({ "source": good_path.to_string_lossy(), "settings": { "upstream_url": base } }),
    )
    .await;
    assert_eq!(status, 200, "{installed}");
    assert_eq!(installed["status"], "active", "{installed}");
    let slug = installed["slug"].as_str().unwrap().to_string();
    let module = h
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("module.wasm");
    std::fs::write(&module, &old_bytes).unwrap();
    let (status, refreshed) = admin_post(
        &h,
        &format!(
            "/plugins/{}/refresh",
            installed["id"].as_str().unwrap().replace(':', "%3A")
        ),
        json!({}),
    )
    .await;
    assert_eq!(status, 200, "{refreshed}");
    assert_eq!(refreshed["status"], "incompatible", "{refreshed}");
    let message = refreshed["status_error"].as_str().unwrap_or_default();
    assert!(
        message.contains("older provider contract"),
        "refresh status_error: {refreshed}"
    );
}
