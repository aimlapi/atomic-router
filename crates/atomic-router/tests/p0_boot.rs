//! P0 named tests (spec/implementation-plan.md "Test plan — named cases").

mod harness;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use atomic_router_shared::price::{Price, PriceRule};
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, EntryKind, PluginSource, PluginStatus, PriceSource, RequestKind,
    RequestStatus, SettingKind, Surface, WireFormat,
};
use atomic_router_store::Db;
use atomic_router_store::records::RecordFilter;
use atomic_router_store::rows::{
    AttemptRow, EntryRow, ModelRow, PluginRow, RequestRow, SettingDesc, SkillFile, SkillRow,
};
use harness::{Harness, base_config, run_config, without_plugins_table};
use serde_json::Value;
use tempfile::tempdir;

/// Minimal valid port-0 config with `extra` appended.
fn config_text(home: &Path, extra: &str) -> String {
    let base = base_config(&home.join("managed"), &home.join("router.sqlite3"));
    let mut text = if extra.contains("[plugins]") {
        without_plugins_table(&base)
    } else {
        base
    };
    text.push('\n');
    text.push_str(extra);
    text
}

#[tokio::test]
async fn p0_boot_first_run() {
    let h = Harness::start();

    // Readiness parsed by the harness: the three listeners are bound on real ports.
    for addr in [&h.data_addr, &h.mcp_addr, &h.admin_addr] {
        let parsed: std::net::SocketAddr = addr.parse().expect("readiness address is ip:port");
        assert_ne!(
            parsed.port(),
            0,
            "port 0 must resolve to the OS-assigned port"
        );
    }

    // First boot writes the embedded default config at the effective path when absent
    // (the spawned harness pre-writes a port-0 config, so this is checked at the config
    // library level without binding the default ports).
    assert!(h.config_path.is_file());
    let fresh_home = tempdir().unwrap();
    let absent = fresh_home.path().join("fresh/config.toml");
    let resolved = atomic_router_config::bootstrap::load(Some(&absent), fresh_home.path()).unwrap();
    assert!(
        absent.is_file(),
        "first boot writes config at the effective path"
    );
    assert_eq!(
        std::fs::read_to_string(&absent).unwrap(),
        atomic_router_config::schema::DEFAULT_CONFIG
    );
    assert_eq!(resolved.config_path, absent);

    // The database exists at the configured path with user_version 12 (0005 analytics,
    // 0006 timeout_ms, 0007 registries, 0008 plugin_updates, 0009 oauth,
    // 0010 descriptor_snapshot, 0011 fts_meta, 0012 plugin_source_tags asset;
    // D147/D148/D248/D251/D261/D265/D271/D268/D298/D344).
    assert!(h.database_path.is_file());
    let conn = rusqlite::Connection::open(&h.database_path).expect("open database");
    let version: u32 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, 12);
    drop(conn);

    // admin.token: 64 hex chars, mode 0600, matches what the harness read.
    let token_path = h.managed_dir.join("admin.token");
    let token = std::fs::read_to_string(&token_path).expect("admin.token");
    let token = token.trim();
    assert_eq!(token.len(), 64, "32 random bytes as hex");
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(h.admin_token, token);
    let mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "admin.token mode must be 0600");

    let client = reqwest::Client::new();

    // Data plane: unknown path 404 and wrong method 405 in the OpenAI envelope.
    let response = client.get(h.data_url("/nope")).send().await.unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(body["error"]["type"], "not_found");
    assert!(body["error"]["message"].is_string());
    assert!(body["error"]["param"].is_null());

    let response = client
        .get(h.data_url("/v1/chat/completions"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "method_not_allowed");
    assert_eq!(body["error"]["type"], "method_not_allowed");

    // Admin plane: admin envelope.
    let response = client
        .get(h.admin_url("/api/v1/admin/nope"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");
    assert!(body["error"]["message"].is_string());

    let response = client
        .delete(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "method_not_allowed");

    // MCP plane: JSON-RPC -32601 body.
    let response = client
        .post(h.mcp_url("/nope"))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["jsonrpc"], "2.0");
    assert!(body["id"].is_null());
    assert_eq!(body["error"]["code"], -32601);

    let response = client.get(h.mcp_url("/mcp")).send().await.unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], -32601);
}

#[test]
fn p0_config_unknown_key_rejected() {
    let home = tempdir().unwrap();
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        config_text(home.path(), "[refresh]\nrefresh_min_interval_ms = 5000\n"),
    )
    .unwrap();
    let output = run_config(home.path(), &config_path);
    assert!(
        !output.status.success(),
        "an unknown [refresh] section must fail boot"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refresh"),
        "stderr must name the unknown key `refresh`: {stderr}"
    );
}

#[test]
fn p0_config_invalid_value_rejected() {
    let cases: [(&str, &str); 2] = [
        ("[timeouts]\ntotal_ms = -1\n", "total_ms"),
        (
            "[limits]\nmax_instances = 4\nmax_realtime_sessions = 8\n",
            "max_realtime_sessions",
        ),
    ];
    for (extra, key) in cases {
        let home = tempdir().unwrap();
        let config_path = home.path().join("config.toml");
        std::fs::write(&config_path, config_text(home.path(), extra)).unwrap();
        let output = run_config(home.path(), &config_path);
        assert!(
            !output.status.success(),
            "invalid value must fail boot ({key})"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(key),
            "stderr must name the key `{key}`: {stderr}"
        );
    }

    // A mistyped value (multi-line array, no key in the toml snippet) names the key too.
    let home = tempdir().unwrap();
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        config_text(home.path(), "[plugins]\ndefault = [\n  1,\n]\n"),
    )
    .unwrap();
    let output = run_config(home.path(), &config_path);
    assert!(!output.status.success(), "bad type must fail boot");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("plugins.default"),
        "stderr must name the key `plugins.default`: {stderr}"
    );

    // A malformed [listen] value fails boot naming `listen.data`.
    let home = tempdir().unwrap();
    let config_path = home.path().join("config.toml");
    let text = format!(
        "[listen]\ndata = \"nope\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n",
        home.path().join("router.sqlite3").display(),
        home.path().join("managed").display()
    );
    std::fs::write(&config_path, text).unwrap();
    let output = run_config(home.path(), &config_path);
    assert!(!output.status.success(), "bad listen value must fail boot");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("listen.data"),
        "stderr must name the key `listen.data`: {stderr}"
    );
}

#[test]
fn p0_config_paths_bootstrap() {
    // Absent --config: the embedded default is written at the effective path (parents
    // created); `~` paths resolve against HOME and managed_dir is created.
    let home = tempdir().unwrap();
    let absent = home.path().join("nested/cfg/config.toml");
    let resolved =
        atomic_router_config::bootstrap::load(Some(&absent), home.path()).expect("first boot");
    assert!(
        absent.is_file(),
        "default config written at the effective path"
    );
    assert_eq!(
        std::fs::read_to_string(&absent).unwrap(),
        atomic_router_config::schema::DEFAULT_CONFIG
    );
    assert_eq!(resolved.config_path, absent);
    assert_eq!(resolved.managed_dir, home.path().join(".atomic-router"));
    assert_eq!(
        resolved.database_path,
        home.path().join(".atomic-router/router.sqlite3")
    );
    assert!(resolved.managed_dir.join("plugins").is_dir());
    assert!(resolved.managed_dir.join("models").is_dir());

    // Spawned binary: `~` expansion, relative database path resolved against managed_dir,
    // and port 0 binds an OS-assigned port.
    let home = tempdir().unwrap();
    let managed_dir = home.path().join("ar-managed");
    let database_path = managed_dir.join("data/router.sqlite3");
    let config_path = home.path().join("custom.toml");
    std::fs::write(
        &config_path,
        "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"data/router.sqlite3\"\n\n[paths]\nmanaged_dir = \"~/ar-managed\"\n",
    )
    .unwrap();
    let h = Harness::spawn(
        home,
        managed_dir.clone(),
        database_path.clone(),
        config_path,
    );
    assert!(
        h.home.path().join("ar-managed").is_dir(),
        "~ expands to $HOME"
    );
    assert!(
        database_path.is_file(),
        "relative database path resolves against managed_dir"
    );
    assert!(managed_dir.join("plugins").is_dir());
    assert!(managed_dir.join("models").is_dir());
    for addr in [&h.data_addr, &h.mcp_addr, &h.admin_addr] {
        assert!(!addr.ends_with(":0"), "port 0 binds OS-assigned: {addr}");
    }
    let conn = rusqlite::Connection::open(&database_path).unwrap();
    let version: u32 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 12);
    // The existing --config file is not overwritten with the default.
    assert!(
        std::fs::read_to_string(&h.config_path)
            .unwrap()
            .contains("~/ar-managed")
    );
}

#[test]
fn p0_store_migration_0003_adds_media_output_preserving_rows() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("router.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../../store/migrations/0001_init.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../../store/migrations/0002_prompt_breakdown.sql"
        ))
        .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        conn.execute(
            "INSERT INTO requests (id, started_at, finished_at, kind, wire_format, status, latency_ms)
             VALUES ('old', 1, 2, 'chat', 'openai_chat', 'ok', 1)",
            [],
        )
        .unwrap();
    }
    let db = Db::open(&path).expect("open");
    assert_eq!(db.user_version().unwrap(), 12);
    let old = db.get_record("old").unwrap().expect("pre-0003 row kept");
    assert_eq!(old.media_output, None);
    assert_eq!(old.prompt_tokens_router, None);
}

#[test]
fn p0_store_migration_from_0006_preserves_rows_and_accepts_newer_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("router.sqlite3");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../../store/migrations/0001_init.sql"),
            include_str!("../../store/migrations/0002_prompt_breakdown.sql"),
            include_str!("../../store/migrations/0003_media_output.sql"),
            include_str!("../../store/migrations/0004_dynamic_catalogs_dependencies.sql"),
            include_str!("../../store/migrations/0005_analytics.sql"),
            include_str!("../../store/migrations/0006_timeout_ms.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 6).unwrap();
        conn.execute(
            "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at)
             VALUES ('local:old', 'local:old', 'local_old', 'local', '/tmp/old.wasm', NULL, 'ab', 'active', NULL, 'atomic-router:provider@0.4.0', '[]', 1, 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings (plugin_key, name, kind, required, default_value, description, value, updated_at)
             VALUES ('local:old', 'api_key', 'secret', 1, NULL, NULL, 'kept', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO requests (id, started_at, finished_at, kind, wire_format, status, latency_ms)
             VALUES ('old6', 1, 2, 'chat', 'openai_chat', 'ok', 1)",
            [],
        )
        .unwrap();
    }
    let db = Db::open(&path).expect("open");
    assert_eq!(db.user_version().unwrap(), 12);
    assert_eq!(
        db.get_plugin("local:old")
            .unwrap()
            .expect("plugin kept")
            .sha256,
        "ab"
    );
    assert_eq!(
        db.get_setting("local:old", "api_key")
            .unwrap()
            .expect("setting kept")
            .value
            .as_deref(),
        Some("kept")
    );
    assert!(db.get_record("old6").unwrap().is_some());
    drop(db);

    // A database from a newer router (user_version > 12) opens + migrates untouched.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 13).unwrap();
    drop(conn);
    let db = Db::open(&path).expect("reopen newer");
    assert_eq!(db.user_version().unwrap(), 13);
    assert_eq!(db.migrate().unwrap(), 13);
    assert!(db.get_plugin("local:old").unwrap().is_some());
}

#[test]
fn p0_store_migrations_cascade() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("router.sqlite3");

    let db = Db::open(&path).expect("open");
    assert_eq!(db.user_version().unwrap(), 12);
    drop(db);
    // Migrations are idempotent.
    let db = Db::open(&path).expect("reopen");
    assert_eq!(db.user_version().unwrap(), 12);
    assert_eq!(db.migrate().unwrap(), 12);
    assert_eq!(db.user_version().unwrap(), 12);

    let demo = PluginRow {
        id: "local:demo".to_string(),
        plugin_key: "local:demo".to_string(),
        slug: "local_demo".to_string(),
        source: PluginSource::Local,
        source_ref: "/tmp/demo.wasm".to_string(),
        version: None,
        sha256: "ab".to_string(),
        status: PluginStatus::Active,
        status_error: None,
        contract: "atomic-router:provider@0.4.0".to_string(),
        hosts: vec!["127.0.0.1".to_string()],
        installed_at: 1,
        updated_at: 1,
        described_at: 1,
        dependencies: vec![],
        catalog_ttl_s: 0,
        synced_at: 0,
        sync_error: None,
        descriptor_hash: String::new(),
        descriptor_json: None,
    };
    let other = PluginRow {
        id: "local:other".to_string(),
        plugin_key: "local:other".to_string(),
        slug: "local_other".to_string(),
        ..demo.clone()
    };
    db.insert_plugin(&demo).unwrap();
    db.insert_plugin(&other).unwrap();

    db.replace_setting_descriptors(
        "local:demo",
        &[SettingDesc {
            name: "api_key".to_string(),
            kind: SettingKind::Secret,
            required: true,
            default: None,
            description: None,
        }],
    )
    .unwrap();
    assert!(
        db.set_setting_value("local:demo", "api_key", Some("value"), 2)
            .unwrap()
    );

    let price = Price {
        currency: "USD".to_string(),
        rules: vec![PriceRule {
            measure: "input_tokens".to_string(),
            rate: 1.0,
            per: 1000.0,
        }],
    };
    let model = ModelRow {
        plugin_key: "local:demo".to_string(),
        surface: Surface::Chat,
        declared_name: "demo".to_string(),
        name: "demo".to_string(),
        capabilities: vec!["streaming".to_string()],
        plugin_price: price.clone(),
        price: price.clone(),
        price_source: PriceSource::Plugin,
        sort_price: 0.001,
        refreshed_at: 1,
    };
    let entry = EntryRow {
        plugin_key: "local:demo".to_string(),
        kind: EntryKind::Tool,
        local_name: "echo".to_string(),
        mcp_name: "local_demo__echo".to_string(),
        description: "echo".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
        output_schema: None,
        tags: vec!["echo".to_string()],
        plugin_price: price.clone(),
        price: price.clone(),
        price_source: PriceSource::Plugin,
        sort_price: 1.0,
        refreshed_at: 1,
    };
    let skill = SkillRow {
        plugin_key: "local:demo".to_string(),
        name: "test-skill".to_string(),
        description: "skill".to_string(),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            contents: "---\nname: test-skill\ndescription: s\n---\n".to_string(),
        }],
    };
    db.replace_plugin_catalog("local:demo", &[model], &[entry], &[skill])
        .unwrap();
    assert_eq!(db.search_entries_fts("echo", 10).unwrap().len(), 1);
    let fts_rows = |path: &Path| -> i64 {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.query_row("SELECT count(*) FROM entries_fts", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(fts_rows(&path), 1, "entries and FTS are written together");
    db.set_alias("alias-demo", "demo", 3).unwrap();
    assert!(db.get_alias("alias-demo").unwrap().is_some());

    let request = RequestRow {
        id: "req-1".to_string(),
        started_at: 10,
        finished_at: 20,
        kind: RequestKind::Chat,
        wire_format: WireFormat::OpenaiChat,
        model: Some("demo".to_string()),
        status: RequestStatus::Ok,
        http_status: Some(200),
        latency_ms: 10,
        tokens_in: 1,
        tokens_out: 2,
        cached_tokens_in: 0,
        cost_usd: 0.0,
        error_code: None,
        error_message: None,
        attempts: 1,
        tool_rounds: 0,
        prompt_tokens_router: None,
        prompt_tokens_merged_tools: None,
        prompt_tokens_client: None,
        media_output: None,
    };
    let attempt = AttemptRow {
        id: "att-1".to_string(),
        request_id: "req-1".to_string(),
        attempt_index: 0,
        kind: AttemptKind::Model,
        plugin_id: Some("local:demo".to_string()),
        provider_model: Some("demo".to_string()),
        entry: None,
        status: AttemptStatus::Ok,
        http_status: None,
        latency_ms: 10,
        tokens_in: 1,
        tokens_out: 2,
        cached_tokens_in: 0,
        cost_usd: 0.0,
        usage: None,
        error_code: None,
        error_message: None,
        started_at: 10,
    };
    db.insert_request(&request, &[attempt]).unwrap();

    // Deleting the plugin cascades its children on plugin_key; other rows survive.
    assert!(db.delete_plugin("local:demo").unwrap());
    assert_eq!(db.list_plugins().unwrap().len(), 1);
    assert_eq!(db.list_plugins().unwrap()[0].plugin_key, "local:other");
    assert!(
        db.list_setting_descriptors("local:demo")
            .unwrap()
            .is_empty()
    );
    assert!(db.list_settings(None).unwrap().is_empty());
    assert!(db.list_models().unwrap().is_empty());
    assert!(db.list_entries().unwrap().is_empty());
    assert!(db.list_skills().unwrap().is_empty());
    assert!(
        db.search_entries_fts("echo", 10).unwrap().is_empty(),
        "the FTS index is resynced on plugin delete"
    );
    assert_eq!(fts_rows(&path), 0, "stale entries_fts rows are gone");
    assert!(db.get_alias("alias-demo").unwrap().is_some());
    assert_eq!(db.list_records(&RecordFilter::default()).unwrap().len(), 1);
    assert_eq!(db.list_attempts("req-1").unwrap().len(), 1);

    // request_attempts cascade on request delete.
    assert!(db.delete_request("req-1").unwrap());
    assert!(db.list_attempts("req-1").unwrap().is_empty());
    assert!(db.get_record("req-1").unwrap().is_none());
}
