//! P25 defaults and op inventory (D247, D248, D249, D251, D255): the embedded default
//! config ships one default plugin (aimlapi), the documented timeout/update/telemetry
//! defaults surface, 40 admin ops exist (25 base + 4 plugin updates + 6 registries +
//! 5 oauth; no telemetry ops), MCP `tools/list` lists exactly those 40 `admin_*` tools,
//! boot installs only the configured default plugin ids, and the database schema migrated
//! through 0011.

mod harness;
mod support;

use std::sync::OnceLock;

use harness::Harness;
use serde_json::{Value, json};

fn install_stub() {
    static STUB: OnceLock<()> = OnceLock::new();
    STUB.get_or_init(|| {
        let _ = support::spawn_install_stub("p25");
    });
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

async fn mcp_rpc(h: &Harness, method: &str, mut params: Value) -> Value {
    if let Some(map) = params.as_object_mut() {
        map.insert("_meta".to_string(), mcp_meta());
    }
    let response = reqwest::Client::new()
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
        }))
        .send()
        .await
        .expect("mcp request");
    assert_eq!(response.status().as_u16(), 200);
    parse_jsonrpc(&response.text().await.expect("mcp body"))
}

async fn admin_get(h: &Harness, path: &str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .get(h.admin_url(&format!("/api/v1/admin{path}")))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .expect("admin get");
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

#[test]
fn p25_default_config_has_one_aimlapi_default_and_v04_defaults() {
    let config =
        atomic_router_config::schema::parse_toml(atomic_router_config::schema::DEFAULT_CONFIG)
            .expect("embedded default config parses");
    let expected_id = format!(
        "github:aimlapi/atomic-router:v{}:atomic_router_provider_aimlapi.wasm",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(config.plugins.default, vec![expected_id]);

    assert!(config.update.enabled);
    assert_eq!(config.update.check_interval_s, 86400);
    assert_eq!(config.update.plugin_check_interval_s, 21600);
    assert_eq!(config.update.channel, "stable");
    assert_eq!(config.update.repo, "aimlapi/atomic-router");
    assert!(config.update.update_plugins);
    assert_eq!(config.update.drain_timeout_s, 10);
    assert_eq!(config.update.minisign_pubkey, "");

    assert_eq!(config.timeouts.keepalive_ms, 15000);
    assert_eq!(config.timeouts.first_event_ms, 2700000);
    assert_eq!(config.timeouts.idle_ms, 2700000);
    assert_eq!(config.timeouts.nonstream_ms, 1200000);
    assert_eq!(config.timeouts.total_ms, 0);
    assert_eq!(config.timeouts.connect_ms, 10000);
    assert!(!config.timeouts.allow_request_override);

    assert_eq!(config.telemetry.retention_days, 30);
    assert_eq!(config.telemetry.analytics_retention_days, 400);
}

#[test]
fn p25_admin_ops_are_25_with_update_and_analytics_and_no_telemetry() {
    let ops = atomic_router_control::Control::admin_ops();
    assert_eq!(
        ops.len(),
        40,
        "40 implemented admin ops: 25 base + 4 plugin updates + 6 registries + 5 oauth"
    );
    for expected in [
        "admin_plugins_updates",
        "admin_plugins_updates_check",
        "admin_plugins_update",
        "admin_plugins_update_all",
    ] {
        assert!(
            ops.iter().any(|meta| meta.mcp == expected),
            "missing plugin update op {expected}"
        );
    }
    let names: Vec<&str> = ops.iter().map(|meta| meta.mcp).collect();
    for expected in [
        "admin_update_info",
        "admin_update_check",
        "admin_update_apply",
        "admin_update_ignore",
        "admin_analytics_query",
        "admin_registries_list",
        "admin_registries_get",
        "admin_registries_add",
        "admin_registries_remove",
        "admin_registries_sync",
        "admin_registries_plugins",
        "admin_plugin_oauth_start",
        "admin_plugin_oauth_status",
        "admin_plugin_oauth_complete",
        "admin_plugin_oauth_disconnect",
        "admin_plugin_oauth_cancel",
    ] {
        assert!(names.contains(&expected), "missing admin op {expected}");
    }
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("admin_telemetry_")),
        "telemetry ops are planned only in v0.4.0: {names:?}"
    );
    let find = |mcp: &str| {
        ops.iter()
            .find(|meta| meta.mcp == mcp)
            .unwrap_or_else(|| panic!("missing {mcp}"))
    };
    let info = find("admin_update_info");
    assert_eq!((info.method, info.path), ("GET", "/api/v1/admin/update"));
    let check = find("admin_update_check");
    assert_eq!(
        (check.method, check.path),
        ("POST", "/api/v1/admin/update/check")
    );
    let apply = find("admin_update_apply");
    assert_eq!(
        (apply.method, apply.path),
        ("POST", "/api/v1/admin/update/apply")
    );
    let ignore = find("admin_update_ignore");
    assert_eq!(
        (ignore.method, ignore.path),
        ("POST", "/api/v1/admin/update/ignore")
    );
    let analytics = find("admin_analytics_query");
    assert_eq!(
        (analytics.method, analytics.path),
        ("GET", "/api/v1/admin/analytics")
    );
    let updates = find("admin_plugins_updates");
    assert_eq!(
        (updates.method, updates.path),
        ("GET", "/api/v1/admin/plugins/updates")
    );
    let updates_check = find("admin_plugins_updates_check");
    assert_eq!(
        (updates_check.method, updates_check.path),
        ("POST", "/api/v1/admin/plugins/updates/check")
    );
    let update = find("admin_plugins_update");
    assert_eq!(
        (update.method, update.path),
        ("POST", "/api/v1/admin/plugins/{plugin_id}/update")
    );
    let update_all = find("admin_plugins_update_all");
    assert_eq!(
        (update_all.method, update_all.path),
        ("POST", "/api/v1/admin/plugins/update-all")
    );
}

#[tokio::test]
async fn p25_admin_ops_are_contiguous_in_table_order_and_match_routes_and_call_arms() {
    let expected = [
        "admin_plugins_list",
        "admin_plugins_get",
        "admin_plugins_install",
        "admin_plugins_remove",
        "admin_plugins_refresh",
        "admin_settings_list",
        "admin_settings_set",
        "admin_aliases_list",
        "admin_aliases_set",
        "admin_aliases_remove",
        "admin_models_list",
        "admin_models_set_price",
        "admin_models_reset_price",
        "admin_tools_list",
        "admin_tools_search",
        "admin_tools_set_price",
        "admin_tools_reset_price",
        "admin_records_list",
        "admin_records_get",
        "admin_connect_info",
        "admin_update_info",
        "admin_update_check",
        "admin_update_apply",
        "admin_update_ignore",
        "admin_analytics_query",
        "admin_plugins_updates",
        "admin_plugins_updates_check",
        "admin_plugins_update",
        "admin_plugins_update_all",
        "admin_registries_list",
        "admin_registries_get",
        "admin_registries_add",
        "admin_registries_remove",
        "admin_registries_sync",
        "admin_registries_plugins",
        "admin_plugin_oauth_start",
        "admin_plugin_oauth_status",
        "admin_plugin_oauth_complete",
        "admin_plugin_oauth_disconnect",
        "admin_plugin_oauth_cancel",
    ];
    let ops = atomic_router_control::Control::admin_ops();
    let names: Vec<&str> = ops.iter().map(|meta| meta.mcp).collect();
    assert_eq!(names, expected, "admin_ops() must stay in spec table order");
    let routes = atomic_router_control::router::admin_routes();
    assert_eq!(routes.len(), 40);
    for meta in &ops {
        assert!(
            routes.contains(&(meta.method, meta.path)),
            "op {} route {} {} missing from ROUTES",
            meta.mcp,
            meta.method,
            meta.path
        );
    }
    for (method, path) in routes {
        assert!(
            ops.iter()
                .any(|meta| meta.method == *method && meta.path == *path),
            "ROUTES entry {method} {path} has no admin op"
        );
    }
    let h = Harness::start();
    let db = std::sync::Arc::new(harness::open_db(&h));
    let settings_source: std::sync::Arc<dyn atomic_router_shared::settings::SettingsSource> =
        db.clone();
    let host = std::sync::Arc::new(
        atomic_router_provider_host::ProviderHost::new(
            atomic_router_provider_host::HostConfig {
                cpu_budget_ms: 5_000,
                memory_mib: 256,
                max_instances: 4,
                describe_ms: 5_000,
                install_ms: 30_000,
                sync_ms: 30_000,
                tool_run_ms: 10_000,
                media_ms: 10_000,
                decision_ms: 10_000,
                audio_ms: 10_000,
                embedding_ms: 10_000,
                total_ms: 0,
            },
            settings_source,
        )
        .expect("host"),
    );
    let control = std::sync::Arc::new(atomic_router_control::Control::new(
        db,
        host,
        h.managed_dir.clone(),
        "token".to_string(),
        64 * 1024 * 1024,
        10_000,
        1024 * 1024,
        0.0,
        "month".to_string(),
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    ));
    for name in expected {
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            control.call_admin_op(name, json!({})),
        )
        .await
        .ok()
        .flatten();
        assert!(result.is_some(), "{name} has no call_admin_op arm");
    }
}

#[tokio::test]
async fn p25_tools_list_has_every_admin_tool_and_search_tool_on_fresh_boot() {
    let h = Harness::start();
    let list = mcp_rpc(&h, "tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 41, "{names:?}");
    assert_eq!(names[0], "search_tool");
    let admin: Vec<&&str> = names
        .iter()
        .filter(|name| name.starts_with("admin_"))
        .collect();
    assert_eq!(admin.len(), 40, "{names:?}");
    for expected in [
        "admin_update_info",
        "admin_update_check",
        "admin_update_apply",
        "admin_update_ignore",
        "admin_analytics_query",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    let mut sorted = admin.iter().map(|name| **name).collect::<Vec<_>>();
    sorted.sort_unstable();
    let admin_in_order: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| name.starts_with("admin_"))
        .collect();
    assert_eq!(admin_in_order, sorted, "admin tools sorted by name");
}

#[tokio::test]
async fn p25_boot_installs_only_the_configured_default_plugin() {
    install_stub();
    let wasm = support::test_plugin_wasm_bytes();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("custom_default.wasm");
    std::fs::write(&path, &wasm).expect("write wasm copy");
    let extra = format!("[plugins]\ndefault = [\"{}\"]\n", path.to_string_lossy());
    let h = Harness::start_with(&extra);
    let (status, plugins) = admin_get(&h, "/plugins").await;
    assert_eq!(status, 200, "{plugins}");
    let items = plugins["items"].as_array().expect("plugins items");
    assert_eq!(
        items.len(),
        1,
        "only the configured default id installs: {plugins}"
    );
    let id = items[0]["id"].as_str().unwrap();
    assert_eq!(id, "local:custom_default", "{plugins}");
    assert_eq!(items[0]["plugin_key"], "local:custom_default");
}

#[tokio::test]
async fn p25_update_info_reflects_config_and_store_schema_is_6() {
    // Default harness: `[update] enabled = false` → info reports disabled idle.
    let h = Harness::start();
    let (status, info) = admin_get(&h, "/update").await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["enabled"], false, "{info}");
    assert_eq!(info["status"], "idle", "{info}");
    assert_eq!(info["channel"], "stable", "{info}");
    assert_eq!(info["current_version"], env!("CARGO_PKG_VERSION"), "{info}");
    assert!(info["latest"].is_null(), "{info}");
    assert_eq!(info["staged"], false);

    // Schema: user_version 11 (0005 analytics + 0006 timeout_ms + 0007 registries
    // + 0008 plugin_updates + 0009 oauth + 0010 descriptor_snapshot + 0011 fts_meta).
    let db = harness::open_db(&h);
    assert_eq!(db.user_version().unwrap(), 11);
    drop(db);
    let conn = rusqlite::Connection::open(&h.database_path).expect("open db");
    let model_timeout: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('models') WHERE name = 'timeout_ms'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(model_timeout, 1);
    let entry_timeout: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('entries') WHERE name = 'timeout_ms'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(entry_timeout, 1);
    let rollups: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('analytics_requests_hourly', 'analytics_attempts_hourly')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rollups, 2);
    let update_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('plugin_updates', 'plugin_update_meta', 'plugin_source_tags')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(update_tables, 3);

    // Explicit `[update] enabled = true, check_interval_s = 0` (manual only, no network).
    let h = Harness::start_with("[update]\nenabled = true\ncheck_interval_s = 0\n");
    let (status, info) = admin_get(&h, "/update").await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["enabled"], true, "{info}");
    assert_eq!(info["channel"], "stable", "{info}");
    assert_eq!(info["status"], "idle", "{info}");
    assert_eq!(info["current_version"], env!("CARGO_PKG_VERSION"));
}
