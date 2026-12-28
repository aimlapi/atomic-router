//! P11 (D147): contract 0.2.0 dynamic catalogs — install/refresh/background sync,
//! removed snapshot entries, sync failure keeps the catalog and sets `sync_error`,
//! keyless no-op sync, the merge cap, empty price rules in `/v1/models?include=pricing`,
//! GitHub token handling and migration 0004.

mod harness;
mod support;

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use harness::Harness;
use serde_json::{Value, json};

const CONTRACT: &str = "atomic-router:provider@0.4.0";

fn dynamic_wasm_bytes() -> Vec<u8> {
    static BUILT: OnceLock<Vec<u8>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_DYNAMIC_PLUGIN") {
                return std::fs::read(path).expect("read dynamic fixture");
            }
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let output = Command::new(cargo)
                .current_dir(&root)
                .args([
                    "build",
                    "--release",
                    "--target",
                    "wasm32-wasip2",
                    "-p",
                    "atomic-router-test-plugin",
                    "--features",
                    "dynamic",
                    "--target-dir",
                    "target/dynamic",
                ])
                .env_remove("RUSTC_WRAPPER")
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_LLVM_COV")
                .env_remove("CARGO_LLVM_COV_TARGET_DIR")
                .env_remove("CARGO_LLVM_COV_BUILD_DIR")
                .env_remove("LLVM_PROFILE_FILE")
                .output()
                .expect("build dynamic test-plugin");
            assert!(
                output.status.success(),
                "dynamic test-plugin build failed ({})\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            std::fs::read(
                root.join("target/dynamic/wasm32-wasip2/release/atomic_router_test_plugin.wasm"),
            )
            .expect("dynamic test-plugin wasm")
        })
        .clone()
}

fn write_dynamic_wasm(dir: &Path, name: &str) -> String {
    let path = dir.join(format!("{name}.wasm"));
    std::fs::write(&path, dynamic_wasm_bytes()).expect("write dynamic wasm");
    path.to_string_lossy().into_owned()
}

fn snapshot(entries: &[(&str, &str)]) -> String {
    json!({
        "schema_version": 1,
        "entries": entries
            .iter()
            .map(|(name, description)| json!({
                "name": name,
                "description": description,
                "tags": ["dynamic"],
                "price_calls": 0.0
            }))
            .collect::<Vec<_>>()
    })
    .to_string()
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

fn ensure_install_stub() {
    static STUB: OnceLock<()> = OnceLock::new();
    STUB.get_or_init(|| {
        support::spawn_install_stub("p11");
    });
}

async fn admin_request(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let client = reqwest::Client::new();
    let mut request = client
        .request(method, h.admin_url(&format!("/api/v1/admin{path}")))
        .bearer_auth(&h.admin_token)
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    if let Some(body) = body {
        request = request.json(&body);
    } else {
        request = request.body("{}");
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let value = response.json().await.unwrap_or(Value::Null);
    (status, value)
}

async fn install(h: &Harness, source: &str, settings: Value) -> (u16, Value) {
    admin_request(
        h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({ "source": source, "settings": settings })),
    )
    .await
}

async fn set_setting(h: &Harness, plugin_id: &str, name: &str, value: &str) -> (u16, Value) {
    admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/settings/{}/{name}", pid(plugin_id)),
        Some(json!({ "value": value })),
    )
    .await
}

async fn tool_local_names(h: &Harness) -> Vec<String> {
    let (status, body) = admin_request(h, reqwest::Method::GET, "/tools", None).await;
    assert_eq!(status, 200, "{body}");
    let mut names: Vec<String> = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["local_name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

async fn wait_for_tools<F>(h: &Harness, predicate: F) -> Vec<String>
where
    F: Fn(&[String]) -> bool,
{
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let names = tool_local_names(h).await;
        if predicate(&names) {
            return names;
        }
        if Instant::now() >= deadline {
            panic!("tools never matched; last: {names:?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn p11_dynamic_install_sync_refresh_and_removed_entries() {
    support::set_install_status("dyn1", 200);
    let base = support::base("dyn1");
    let dir = tempfile::tempdir().unwrap();
    let source = write_dynamic_wasm(dir.path(), "dynplug");
    let h = Harness::start();
    let first = snapshot(&[("dyn_alpha", "Alpha"), ("dyn_beta", "Beta")]);
    let (status, body) = install(
        &h,
        &source,
        json!({
            "upstream_url": base,
            "api_key": "k",
            "catalog_json": first,
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["contract"], CONTRACT);
    assert_eq!(body["catalog_ttl_s"], 3600);
    assert_eq!(body["sync_error"], Value::Null);
    // M-5 (D216): install returns after describe+hook and marks the dynamic plugin due
    // (`synced_at = 0`); the background catalog loop syncs and ingests the snapshot.
    assert_eq!(body["synced_at"], 0, "{body}");
    let plugin_id = body["id"].as_str().unwrap().to_string();
    assert_eq!(plugin_id, "local:dynplug");
    let tools = wait_for_tools(&h, |names| {
        names == ["dyn_alpha", "dyn_beta", "echo", "image"]
    })
    .await;
    assert_eq!(
        tools,
        vec!["dyn_alpha", "dyn_beta", "echo", "image"],
        "{tools:?}"
    );
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        &format!("/plugins/{}", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["plugin"]["synced_at"].as_i64().unwrap() > 0, "{body}");

    // A snapshot change removes entries no longer in the descriptor (replacement semantics).
    let second = snapshot(&[("dyn_gamma", "Gamma")]);
    let (status, body) = set_setting(&h, &plugin_id, "catalog_json", &second).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["sync_error"], Value::Null);
    let tools = tool_local_names(&h).await;
    assert_eq!(tools, vec!["dyn_gamma", "echo", "image"], "{tools:?}");
}

#[tokio::test]
async fn p11_dynamic_keyless_noop_then_background_ttl_sync() {
    support::set_install_status("dyn2", 200);
    let base = support::base("dyn2");
    let dir = tempfile::tempdir().unwrap();
    let source = write_dynamic_wasm(dir.path(), "dynbg");
    let h = Harness::start_with("[limits]\ncatalog_check_interval_s = 1\n");
    let first = snapshot(&[("dyn_alpha", "Alpha")]);
    // No api_key: with a required setting unset sync() returns ok without network and
    // leaves the snapshot unchanged (here: absent), so the catalog is the static one.
    let (status, body) = install(
        &h,
        &source,
        json!({
            "upstream_url": base,
            "catalog_json": first,
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["sync_error"], Value::Null);
    // D184: the keyless no-op sync does not advance synced_at, so the plugin stays due.
    assert_eq!(body["synced_at"], 0, "{body}");
    assert_eq!(body["missing_settings"], json!(["api_key"]), "{body}");
    let plugin_id = body["id"].as_str().unwrap().to_string();
    assert_eq!(tool_local_names(&h).await, vec!["echo", "image"]);

    // Setting the key marks the catalog due, wakes the loop and the background sync fills
    // the catalog within one tick (the person's paste-key → full-catalog flow, no refresh).
    let (status, body) = set_setting(&h, &plugin_id, "api_key", "k").await;
    assert_eq!(status, 200, "{body}");
    let tools = wait_for_tools(&h, |names| names.contains(&"dyn_alpha".to_string())).await;
    assert_eq!(tools, vec!["dyn_alpha", "echo", "image"], "{tools:?}");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        &format!("/plugins/{}", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["plugin"]["missing_settings"], json!([]), "{body}");
    assert_eq!(body["plugin"]["sync_error"], Value::Null, "{body}");
    assert!(body["plugin"]["synced_at"].as_i64().unwrap() > 0, "{body}");

    // A later snapshot change replaces the dynamic entries on the next tick.
    let second = snapshot(&[("dyn_beta", "Beta")]);
    let (status, body) = set_setting(&h, &plugin_id, "catalog_json", &second).await;
    assert_eq!(status, 200, "{body}");
    let tools = wait_for_tools(&h, |names| {
        names.contains(&"dyn_beta".to_string()) && !names.contains(&"dyn_alpha".to_string())
    })
    .await;
    assert_eq!(tools, vec!["dyn_beta", "echo", "image"], "{tools:?}");
}

#[tokio::test]
async fn p11_dynamic_setting_change_wakes_sync_and_refresh_still_works() {
    support::set_install_status("dyn4", 200);
    let base = support::base("dyn4");
    let dir = tempfile::tempdir().unwrap();
    let source = write_dynamic_wasm(dir.path(), "dynwake");
    // The tick interval is far above the test timeout, so entries can only appear if the
    // setting change wakes the background loop immediately (D185).
    let h = Harness::start_with("[limits]\ncatalog_check_interval_s = 3600\n");
    let first = snapshot(&[("dyn_alpha", "Alpha")]);
    let (status, body) = install(
        &h,
        &source,
        json!({
            "upstream_url": base,
            "catalog_json": first,
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["synced_at"], 0, "{body}");
    assert_eq!(body["sync_error"], Value::Null, "{body}");
    assert_eq!(body["missing_settings"], json!(["api_key"]), "{body}");
    let plugin_id = body["id"].as_str().unwrap().to_string();
    assert_eq!(tool_local_names(&h).await, vec!["echo", "image"]);

    // Refresh with the key still missing is a 200 no-op: still due, no sync_error.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["synced_at"], 0, "{body}");
    assert_eq!(body["sync_error"], Value::Null, "{body}");
    assert_eq!(body["missing_settings"], json!(["api_key"]), "{body}");
    assert_eq!(tool_local_names(&h).await, vec!["echo", "image"]);

    // Setting the key wakes the loop immediately: full catalog without refresh, long
    // before the 3600 s tick.
    let started = Instant::now();
    let (status, body) = set_setting(&h, &plugin_id, "api_key", "k").await;
    assert_eq!(status, 200, "{body}");
    let tools = wait_for_tools(&h, |names| names.contains(&"dyn_alpha".to_string())).await;
    assert_eq!(tools, vec!["dyn_alpha", "echo", "image"], "{tools:?}");
    let wake = started.elapsed();
    assert!(
        wake < harness::ready_timeout(),
        "setting change wake took {wake:?}"
    );
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        &format!("/plugins/{}", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["plugin"]["missing_settings"], json!([]), "{body}");
    assert_eq!(body["plugin"]["entries_count"], 3, "{body}");
    assert!(body["plugin"]["synced_at"].as_i64().unwrap() > 0, "{body}");

    // `admin_plugins_refresh` remains the explicit "Sync now" path for every dynamic plugin.
    let second = snapshot(&[("dyn_beta", "Beta")]);
    let (status, body) = set_setting(&h, &plugin_id, "catalog_json", &second).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["sync_error"], Value::Null, "{body}");
    assert!(body["synced_at"].as_i64().unwrap() > 0, "{body}");
    let tools = tool_local_names(&h).await;
    assert_eq!(tools, vec!["dyn_beta", "echo", "image"], "{tools:?}");
}

#[tokio::test]
async fn p11_dynamic_sync_failure_keeps_snapshot_and_sets_sync_error() {
    support::set_install_status("dyn3", 200);
    let base = support::base("dyn3");
    let dir = tempfile::tempdir().unwrap();
    let source = write_dynamic_wasm(dir.path(), "dynfail");
    let h = Harness::start();
    let first = snapshot(&[("dyn_alpha", "Alpha")]);
    // Install sync fails: the plugin stays active with its pre-sync (static) catalog and
    // sync_error set; install still succeeds.
    let (status, body) = install(
        &h,
        &source,
        json!({
            "upstream_url": base,
            "api_key": "k",
            "catalog_json": first,
            "sync_behavior": "error",
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    let plugin_id = body["id"].as_str().unwrap().to_string();
    // M-5: install returns before `sync()`; the background loop runs it, fails and sets
    // `sync_error` while keeping the static pre-sync catalog.
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let (status, detail) = admin_request(
            &h,
            reqwest::Method::GET,
            &format!("/plugins/{}", pid(&plugin_id)),
            None,
        )
        .await;
        assert_eq!(status, 200, "{detail}");
        if detail["plugin"]["sync_error"]
            .as_str()
            .unwrap_or_default()
            .contains("sync failed")
        {
            assert_eq!(detail["plugin"]["status"], "active", "{detail}");
            break;
        }
        assert!(Instant::now() < deadline, "sync_error never set: {detail}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(tool_local_names(&h).await, vec!["echo", "image"]);

    // A successful refresh syncs, ingests the snapshot and clears sync_error.
    let (status, body) = set_setting(&h, &plugin_id, "sync_behavior", "ok").await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["sync_error"], Value::Null);
    assert!(body["synced_at"].as_i64().unwrap() > 0);
    let tools = tool_local_names(&h).await;
    assert_eq!(tools, vec!["dyn_alpha", "echo", "image"], "{tools:?}");

    // A failed refresh keeps the snapshot entries, stays active and records sync_error.
    let (status, body) = set_setting(&h, &plugin_id, "sync_behavior", "error").await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        &format!("/plugins/{}/refresh", pid(&plugin_id)),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert!(
        body["sync_error"]
            .as_str()
            .unwrap_or_default()
            .contains("sync failed"),
        "{body}"
    );
    let tools = tool_local_names(&h).await;
    assert_eq!(tools, vec!["dyn_alpha", "echo", "image"], "{tools:?}");
}

#[tokio::test]
async fn p11_github_token_only_to_base_origin_and_errors_hint_env() {
    support::set_install_status("gh1", 200);
    let github_base = support::base_url();
    let upstream = support::base("gh1");

    // With the token: sent to the loopback GitHub stub as a bearer token.
    support::clear_github_requests();
    support::set_github_status(0);
    let h = Harness::start_with_env(
        "",
        &[
            ("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str()),
            ("ATOMIC_ROUTER_GITHUB_TOKEN", "sekret-token"),
        ],
    );
    let (status, body) = install(
        &h,
        "github:org/repo:v1:test-plugin.wasm",
        json!({ "upstream_url": upstream }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(
        support::github_auth_headers(),
        vec![Some("Bearer sekret-token".to_string())]
    );

    // Without the token: no Authorization header is sent.
    support::clear_github_requests();
    let h = Harness::start_with_env(
        "",
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str())],
    );
    let (status, body) = install(
        &h,
        "github:org/other:v1:test-plugin.wasm",
        json!({ "upstream_url": upstream }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(support::github_auth_headers(), vec![None]);

    // 404: the install_failed fetch message keeps URL and status and names the env var.
    support::clear_github_requests();
    support::set_github_status(404);
    let (status, body) = install(
        &h,
        "github:org/private:v1:test-plugin.wasm",
        json!({ "upstream_url": upstream }),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "install_failed");
    assert_eq!(body["error"]["details"]["stage"], "fetch");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("404"), "{message}");
    assert!(
        message.contains("no release asset at tag \"v1\""),
        "{message}"
    );
    assert!(
        message.contains("/org/private/releases/download/"),
        "{message}"
    );
    let hint = body["error"]["details"]["hint"].as_str().unwrap();
    assert!(hint.contains("ATOMIC_ROUTER_GITHUB_TOKEN"), "{hint}");
    assert!(hint.contains("check the tag and asset name"), "{hint}");
    assert_eq!(body["error"]["details"]["status"], 404);
    assert_eq!(body["error"]["details"]["tag"], "v1");
    assert_eq!(body["error"]["details"]["asset"], "test-plugin.wasm");
    support::set_github_status(0);

    // Boot default fetch uses the same token helper.
    ensure_install_stub();
    support::clear_github_requests();
    let h = Harness::start_with_env(
        "[plugins]\ndefault = [\"github:org/repo:v1:test-plugin.wasm\"]\n",
        &[
            ("ATOMIC_ROUTER_GITHUB_BASE_URL", github_base.as_str()),
            ("ATOMIC_ROUTER_GITHUB_TOKEN", "sekret-token"),
        ],
    );
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(
        support::github_auth_headers(),
        vec![Some("Bearer sekret-token".to_string())]
    );

    // The `/releases/latest` redirect helper reads the tag and sends the token.
    support::clear_github_requests();
    support::set_github_latest_tag("v9.9.9");
    let base_url = support::base_url();
    // Serialize process-env mutation and keep the window minimal (F10).
    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let tag = {
        let _guard = ENV_LOCK.lock().await;
        // SAFETY: the lock serializes the only env mutation in this test binary.
        unsafe {
            std::env::set_var("ATOMIC_ROUTER_GITHUB_BASE_URL", &base_url);
            std::env::set_var("ATOMIC_ROUTER_GITHUB_TOKEN", "sekret-token");
        }
        let tag = atomic_router_control::plugins::github_latest_tag(
            "org",
            "repo",
            "atomic_router_provider_openrouter.wasm",
            Duration::from_secs(5),
        )
        .await
        .expect("latest tag");
        unsafe {
            std::env::remove_var("ATOMIC_ROUTER_GITHUB_BASE_URL");
            std::env::remove_var("ATOMIC_ROUTER_GITHUB_TOKEN");
        }
        tag
    };
    assert_eq!(tag, "v9.9.9");
    assert_eq!(
        support::github_auth_headers(),
        vec![Some("Bearer sekret-token".to_string())]
    );
    support::set_github_latest_tag("v1");
}

#[tokio::test]
async fn p11_empty_price_rules_null_models_pricing() {
    support::set_install_status("price1", 200);
    let base = support::base("price1");
    let h = Harness::start();
    let (status, body) = install(
        &h,
        &support::test_plugin_wasm_path().to_string_lossy(),
        json!({ "upstream_url": base, "api_key": "k" }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let plugin_id = body["id"].as_str().unwrap().to_string();
    let (status, body) = admin_request(
        &h,
        reqwest::Method::PUT,
        &format!("/models/{}/chat/test-chat/price", pid(&plugin_id)),
        Some(json!({"price": {"currency": "USD", "rules": []}})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let response = reqwest::Client::new()
        .get(h.data_url("/v1/models?include=pricing"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let entry = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "test-chat")
        .expect("test-chat model");
    assert_eq!(entry["pricing"]["currency"], "USD");
    assert_eq!(entry["pricing"]["input_per_million"], Value::Null);
    assert_eq!(entry["pricing"]["output_per_million"], Value::Null);
    assert_eq!(entry["pricing"]["cached_input_per_million"], Value::Null);
    assert_eq!(entry["pricing"]["rules"], json!([]));
    assert_eq!(entry["pricing"]["source"], "operator");
}

#[tokio::test]
async fn p11_merge_default_matching_and_merge_max_cap() {
    support::set_install_status("merge1", 200);
    let base = support::base("merge1");
    let h = Harness::start_with("[limits]\nrefresh_min_interval_ms = 0\n");
    let dir = tempfile::tempdir().unwrap();
    let merge1 = dir.path().join("merge1.wasm");
    std::fs::write(&merge1, support::test_plugin_wasm_bytes()).unwrap();
    let (status, body) = install(
        &h,
        &merge1.to_string_lossy(),
        json!({ "upstream_url": base, "api_key": "k" }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let client = reqwest::Client::new();
    for (message, expected) in [
        ("hi", vec![]),
        ("please echo this", vec!["local_merge1__echo"]),
        ("make images", vec!["local_merge1__image"]),
    ] {
        let response = client
            .post(h.data_url("/v1/chat/completions"))
            .json(&json!({
                "model": "test-chat",
                "messages": [{"role": "user", "content": message}],
                "stream": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let _ = response.text().await.unwrap();
        let payloads = support::recorded_payloads("merge1", "chat");
        let last = payloads.last().expect("recorded payload");
        let names: Vec<&str> = last["tools"]
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| tool["name"].as_str().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(names, expected, "message {message:?}: {last}");
    }

    // merge_max caps the matched set in mcp_name ascending order.
    let capped =
        Harness::start_with("[tools]\nmerge_max = 1\n[limits]\nrefresh_min_interval_ms = 0\n");
    let base = support::base("merge2");
    support::set_install_status("merge2", 200);
    let merge2 = dir.path().join("merge2.wasm");
    std::fs::write(&merge2, support::test_plugin_wasm_bytes()).unwrap();
    let (status, body) = install(
        &capped,
        &merge2.to_string_lossy(),
        json!({ "upstream_url": base, "api_key": "k" }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let response = client
        .post(capped.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "echo image"}],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.text().await.unwrap();
    let payloads = support::recorded_payloads("merge2", "chat");
    let names: Vec<&str> = payloads.last().unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["local_merge2__echo"]);
}

#[tokio::test]
async fn p11_migration_0004_migrates_a_0003_database() {
    const M1: &str = include_str!("../../store/migrations/0001_init.sql");
    const M2: &str = include_str!("../../store/migrations/0002_prompt_breakdown.sql");
    const M3: &str = include_str!("../../store/migrations/0003_media_output.sql");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("router.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(M1).unwrap();
        conn.execute_batch(M2).unwrap();
        conn.execute_batch(M3).unwrap();
        conn.pragma_update(None, "user_version", 3).unwrap();
        conn.execute(
            "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at)
             VALUES ('local:old', 'local:old', 'local_old', 'local', '/tmp/old.wasm', NULL, 'ab', 'active', NULL, '', '[]', 1, 1, 1)",
            [],
        )
        .unwrap();
    }
    let db = atomic_router_store::Db::open(&path).expect("open 0003 database");
    assert_eq!(db.user_version().unwrap(), 12);
    let plugin = db.get_plugin("local:old").unwrap().expect("old plugin");
    assert!(plugin.dependencies.is_empty());
    assert_eq!(plugin.catalog_ttl_s, 0);
    assert_eq!(plugin.synced_at, 0);
    assert_eq!(plugin.sync_error, None);
    // Fresh databases also land on 11.
    let fresh = atomic_router_store::Db::open(&dir.path().join("fresh.sqlite3")).unwrap();
    assert_eq!(fresh.user_version().unwrap(), 12);
}

#[tokio::test]
async fn p11_search_tool_boosts_name_tags_and_exact_short_tokens() {
    support::set_install_status("dynsearch", 200);
    let base = support::base("dynsearch");
    let dir = tempfile::tempdir().unwrap();
    let source = write_dynamic_wasm(dir.path(), "dynsearch");
    let h = Harness::start();
    // `catalog_search`/`category` must not match the short token `cat`; `image_generate`
    // carries `image` in its name and tags; `image_notes` mentions image in description only.
    let entries = json!({
        "schema_version": 1,
        "entries": [
            {"name": "catalog_search", "description": "Browse the category catalog", "tags": ["catalog"], "price_calls": 0.0},
            {"name": "image_notes", "description": "Generate an image from notes", "tags": ["notes"], "price_calls": 0.0},
            {"name": "image_generate", "description": "Generate an image", "tags": ["image", "media"], "price_calls": 0.0}
        ]
    })
    .to_string();
    let (status, body) = install(
        &h,
        &source,
        json!({
            "upstream_url": base,
            "api_key": "k",
            "catalog_json": entries,
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    wait_for_tools(&h, |names| names.contains(&"image_generate".to_string())).await;

    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/tools/search?q=generate%20an%20image%20of%20a%20cat&limit=10",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    let names: Vec<&str> = items
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names[0], "local_dynsearch__image_generate", "{body}");
    assert!(names.contains(&"local_dynsearch__image_notes"), "{body}");
    assert!(
        !names.iter().any(|name| name.contains("catalog_search")),
        "short token `cat` must not prefix-match catalog: {body}"
    );

    // Query `cat` alone matches only entries with the exact token.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/tools/search?q=cat&limit=10",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 0, "{body}");
}
