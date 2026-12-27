//! P30 (D267, D268, D269): runtime scale — 64 local plugins boot from the persisted
//! descriptor snapshot with zero compiles, bounded component/wasm LRU eviction and
//! re-mount, unload/update invalidation, `/metrics` cache bounds, and 32 concurrent cold
//! requests compiling the component exactly once.

mod harness;
mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_shared::naming;
use atomic_router_shared::surface::PluginSource;
use atomic_router_store::Db;
use atomic_router_store::rows::PluginRow;
use harness::Harness;
use serde_json::{Value, json};

const CONTRACT: &str = "atomic-router:provider@0.4.0";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn descriptor(index: usize) -> Value {
    let price =
        json!({"currency": "USD", "rules": [{"measure": "calls", "rate": 0.01, "per": 1.0}]});
    json!({
        "contract": CONTRACT,
        "models": [{
            "declared_name": format!("scale-chat-{index:04}"),
            "surface": "chat",
            "capabilities": [],
            "price": price,
        }],
        "entries": [{
            "kind": "tool",
            "manifest": {
                "name": "echo",
                "description": "Echo the arguments back",
                "input_schema": {"type": "object"},
                "output_schema": null,
                "tags": ["echo", "test"],
                "price": price,
            }
        }],
        "skills": [],
        "settings": [
            {"name": "upstream_url", "kind": "url", "required": false, "default": "http://127.0.0.1:18080", "description": "Fake upstream"},
            {"name": "api_key", "kind": "secret", "required": true, "default": null, "description": "API key"}
        ],
        "hosts": ["127.0.0.1"],
        "dependencies": [],
        "catalog_ttl_s": 0
    })
}

/// Seeds one active plugin with a persisted descriptor snapshot and a `module.wasm` copy.
fn seed_plugin(
    db: &Db,
    managed_dir: &Path,
    wasm_dir: &Path,
    index: usize,
    wasm: &[u8],
    sha: &str,
) -> (String, String) {
    let key = format!("local:scale_{index:04}");
    let slug = naming::slug(&key);
    let dir = managed_dir.join("plugins").join(&slug);
    std::fs::create_dir_all(dir.join("data")).expect("plugin data dir");
    std::fs::write(dir.join("module.wasm"), wasm).expect("write module.wasm");
    let wasm_path = wasm_dir.join(format!("scale_{index:04}.wasm"));
    std::fs::write(&wasm_path, wasm).expect("write source wasm copy");
    let model = format!("scale-chat-{index:04}");
    let now = now_ms();
    let plugin = PluginRow {
        id: key.clone(),
        plugin_key: key.clone(),
        slug,
        source: PluginSource::Local,
        source_ref: wasm_path.to_string_lossy().into_owned(),
        version: None,
        sha256: sha.to_string(),
        status: atomic_router_shared::surface::PluginStatus::Active,
        status_error: None,
        contract: CONTRACT.to_string(),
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
    };
    let desc = descriptor(index);
    atomic_router_catalog::apply_descriptor(db, &plugin, &desc, sha, now, 0, None)
        .expect("seed descriptor");
    db.set_setting_value(&key, "upstream_url", Some(&support::base("scale")), now)
        .expect("set upstream_url");
    db.set_setting_value(&key, "api_key", Some("test-key"), now)
        .expect("set api_key");
    (key, model)
}

fn scale_config(managed_dir: &Path, database_path: &Path, limits: &str) -> String {
    let mut text = harness::base_config(managed_dir, database_path);
    text.push_str(limits);
    text
}

fn spawn_with_plugins(count: usize, limits: &str) -> (Harness, Vec<(String, String)>, Duration) {
    let wasm = support::test_plugin_wasm_bytes();
    let sha = naming::sha256_hex(&wasm);
    let home = tempfile::tempdir().expect("temp home");
    let managed_dir = home.path().join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let wasm_dir = home.path().join("wasm-src");
    std::fs::create_dir_all(&wasm_dir).expect("wasm dir");
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        scale_config(&managed_dir, &database_path, limits),
    )
    .expect("write config");
    let db = Db::open(&database_path).expect("open seed db");
    let mut plugins = Vec::new();
    for index in 0..count {
        plugins.push(seed_plugin(
            &db,
            &managed_dir,
            &wasm_dir,
            index,
            &wasm,
            &sha,
        ));
    }
    drop(db);
    let started = Instant::now();
    let h = Harness::spawn(home, managed_dir, database_path, config_path);
    let boot = started.elapsed();
    (h, plugins, boot)
}

async fn metrics(h: &Harness) -> String {
    reqwest::get(h.admin_url("/metrics"))
        .await
        .expect("metrics request")
        .text()
        .await
        .expect("metrics body")
}

fn metric_value(metrics: &str, name: &str) -> Option<f64> {
    metrics.lines().find_map(|line| {
        let rest = line.strip_prefix(name)?;
        let value = rest.trim_start();
        if value.is_empty() || !value.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
            return None;
        }
        value.split_whitespace().next()?.parse::<f64>().ok()
    })
}

async fn chat(h: &Harness, model: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": model,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false,
        }))
        .send()
        .await
        .expect("chat request");
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (status, text)
}

const LIMITS_EVICT: &str = "\n[limits]\ncomponent_cache_max = 1\nwasm_bytes_cache_mib = 1\ncomponent_cache_bytes_mib = 0\ncatalog_check_interval_s = 0\ndescriptor_sweep_interval_s = 0\nprecompiled_cache = false\n";

#[tokio::test]
async fn p30_plugin_scale_snapshot_boot_eviction_and_metrics() {
    let (h, plugins, boot) = spawn_with_plugins(64, LIMITS_EVICT);
    assert!(
        boot < Duration::from_secs(60),
        "64-plugin boot took {boot:?}"
    );

    // Boot used the persisted descriptor snapshot: readiness compiled nothing.
    let boot_metrics = metrics(&h).await;
    assert_eq!(
        metric_value(&boot_metrics, "atomic_router_component_compiles_total"),
        Some(0.0),
        "boot must not compile: {boot_metrics}"
    );
    assert_eq!(
        metric_value(&boot_metrics, "atomic_router_component_cache_entries"),
        Some(0.0)
    );
    for series in [
        "atomic_router_wasm_cache_bytes",
        "atomic_router_wasm_cache_entries",
        "atomic_router_component_cache_bytes",
        "atomic_router_component_cache_entries",
        "atomic_router_component_evictions_total",
        "atomic_router_component_compiles_total",
        "atomic_router_precompiled_cache_hits_total",
        "atomic_router_precompiled_cache_misses_total",
        "atomic_router_pool_instances_live",
    ] {
        assert!(
            boot_metrics.contains(series),
            "missing metrics series {series}: {boot_metrics}"
        );
    }

    // First invoke compiles once; a second plugin evicts it (count cap 1).
    let (status, body) = chat(&h, &plugins[2].1).await;
    assert_eq!(status, 200, "invoke plugin 2 failed: {body}");
    let m1 = metrics(&h).await;
    assert_eq!(
        metric_value(&m1, "atomic_router_component_compiles_total"),
        Some(1.0)
    );
    assert_eq!(
        metric_value(&m1, "atomic_router_component_cache_entries"),
        Some(1.0)
    );

    let (status, body) = chat(&h, &plugins[3].1).await;
    assert_eq!(status, 200, "invoke plugin 3 failed: {body}");
    let m2 = metrics(&h).await;
    assert_eq!(
        metric_value(&m2, "atomic_router_component_compiles_total"),
        Some(2.0)
    );
    assert_eq!(
        metric_value(&m2, "atomic_router_component_cache_entries"),
        Some(1.0),
        "component_cache_entries <= component_cache_max"
    );
    assert_eq!(
        metric_value(&m2, "atomic_router_component_evictions_total"),
        Some(1.0)
    );
    assert!(
        metric_value(&m2, "atomic_router_wasm_cache_bytes").unwrap_or(0.0) <= (1024 * 1024) as f64,
        "wasm cache bytes must stay within wasm_bytes_cache_mib: {m2}"
    );

    // The evicted plugin re-mounts and succeeds.
    let (status, body) = chat(&h, &plugins[2].1).await;
    assert_eq!(status, 200, "evicted plugin re-mount failed: {body}");
    let m3 = metrics(&h).await;
    assert_eq!(
        metric_value(&m3, "atomic_router_component_compiles_total"),
        Some(3.0)
    );
    assert_eq!(
        metric_value(&m3, "atomic_router_component_evictions_total"),
        Some(2.0)
    );

    // Unload/update invalidation: removing the plugin drops its cache entry; reinstalling
    // from the same local file compiles again and invoking succeeds.
    let key = &plugins[4].0;
    let id = key.replace(':', "%3A");
    let delete = reqwest::Client::new()
        .delete(h.admin_url(&format!("/api/v1/admin/plugins/{id}")))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .expect("delete plugin");
    assert_eq!(delete.status().as_u16(), 200);
    let compile_before = metric_value(&m3, "atomic_router_component_compiles_total").unwrap_or(0.0);
    let source = h
        .home
        .path()
        .join("wasm-src")
        .join("scale_0004.wasm")
        .to_string_lossy()
        .into_owned();
    let install = reqwest::Client::new()
        .post(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .json(&json!({
            "source": source,
            "settings": {
                "upstream_url": support::base("scale"),
                "api_key": "test-key"
            }
        }))
        .send()
        .await
        .expect("reinstall plugin");
    let install_status = install.status().as_u16();
    let install_body = install.text().await.unwrap_or_default();
    assert_eq!(install_status, 200, "reinstall failed: {install_body}");
    // The reinstalled file is the stock test-plugin (model `test-chat`).
    let (status, body) = chat(&h, "test-chat").await;
    assert_eq!(status, 200, "invoke reinstalled plugin failed: {body}");
    let m4 = metrics(&h).await;
    assert!(
        metric_value(&m4, "atomic_router_component_compiles_total").unwrap_or(0.0) > compile_before,
        "reinstall/invoke must compile again: {m4}"
    );
}

#[tokio::test]
async fn p30_plugin_scale_32_concurrent_cold_compiles_once() {
    let limits = "\n[limits]\ncomponent_cache_max = 8\nwasm_bytes_cache_mib = 16\ncatalog_check_interval_s = 0\ndescriptor_sweep_interval_s = 0\nprecompiled_cache = false\n";
    let (h, plugins, _boot) = spawn_with_plugins(4, limits);
    let before = metrics(&h).await;
    assert_eq!(
        metric_value(&before, "atomic_router_component_compiles_total"),
        Some(0.0)
    );
    let model = plugins[3].1.clone();
    let client = reqwest::Client::new();
    let mut tasks = Vec::new();
    for _ in 0..32 {
        let client = client.clone();
        let url = h.data_url("/v1/chat/completions");
        let model = model.clone();
        tasks.push(tokio::spawn(async move {
            let response = client
                .post(url)
                .json(&json!({
                    "model": model,
                    "messages": [{"role": "user", "content": "hi"}],
                    "stream": false,
                }))
                .send()
                .await
                .expect("concurrent chat");
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            (status, body)
        }));
    }
    for task in tasks {
        let (status, body) = task.await.expect("join");
        assert_eq!(status, 200, "concurrent invoke failed: {body}");
    }
    let after = metrics(&h).await;
    assert_eq!(
        metric_value(&after, "atomic_router_component_compiles_total"),
        Some(1.0),
        "32 concurrent cold requests must compile the component once: {after}"
    );
    assert_eq!(
        metric_value(&after, "atomic_router_component_cache_entries"),
        Some(1.0)
    );
}

/// Unused path helper kept for symmetry with other tests.
#[allow(dead_code)]
fn _wasm_dir(h: &Harness) -> PathBuf {
    h.home.path().join("wasm-src")
}
