//! Ignored N=1000 scale benchmark (D267, D269): run via `scripts/bench-plugins.sh`
//! (`cargo test --release -p atomic-router --test scale_plugins -- --ignored --nocapture`).

mod harness;
mod support;

use std::path::Path;
use std::process::Command;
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

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn rss_mib(pid: u32) -> f64 {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let kib: f64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    kib / 1024.0
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn summarize(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    (
        percentile(&samples, 0.50),
        percentile(&samples, 0.95),
        percentile(&samples, 0.99),
    )
}

#[tokio::test]
#[ignore = "N=1000 scale benchmark; run scripts/bench-plugins.sh"]
async fn bench_plugins_scale() {
    let n = env_usize("BENCH_PLUGINS", 1000);
    let hot = env_usize("BENCH_HOT", 100).min(n);
    let pooling = std::env::var("ATOMIC_ROUTER_BENCH_POOLING")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let limits = format!(
        "\n[limits]\ncatalog_check_interval_s = 0\ndescriptor_sweep_interval_s = 0\nwasm_pooling = {pooling}\n"
    );

    // Single-plugin baseline: warm p50 target reference.
    let (baseline_h, baseline_plugins, _) = spawn_with_plugins(1, &limits);
    let (status, body) = chat(&baseline_h, &baseline_plugins[0].1).await;
    assert_eq!(status, 200, "baseline invoke failed: {body}");
    let mut baseline_samples = Vec::new();
    for _ in 0..50 {
        let started = Instant::now();
        let (status, _) = chat(&baseline_h, &baseline_plugins[0].1).await;
        assert_eq!(status, 200);
        baseline_samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let (baseline_p50, _, _) = summarize(baseline_samples);
    drop(baseline_h);

    let (h, plugins, boot) = spawn_with_plugins(n, &limits);
    let rss_ready = rss_mib(h.pid());
    let metrics_ready = metrics(&h).await;
    let compiles_ready =
        metric_value(&metrics_ready, "atomic_router_component_compiles_total").unwrap_or(-1.0);

    // Warm HOT plugins.
    let mut warm_samples = Vec::new();
    for plugin in plugins.iter().take(hot) {
        let (status, body) = chat(&h, &plugin.1).await;
        assert_eq!(status, 200, "warm-up invoke failed: {body}");
    }
    for _round in 0..5 {
        for plugin in plugins.iter().take(hot) {
            let started = Instant::now();
            let (status, body) = chat(&h, &plugin.1).await;
            assert_eq!(status, 200, "warm invoke failed: {body}");
            warm_samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let rss_hot = rss_mib(h.pid());
    let (warm_p50, warm_p95, warm_p99) = summarize(warm_samples);

    // Cold mount: first invoke of never-invoked plugins (bounded sample).
    let cold_count = 20.min(n.saturating_sub(hot));
    let mut cold_samples = Vec::new();
    for plugin in plugins.iter().skip(hot).take(cold_count) {
        let started = Instant::now();
        let (status, body) = chat(&h, &plugin.1).await;
        assert_eq!(status, 200, "cold invoke failed: {body}");
        cold_samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let (cold_p50, _, cold_p99) = summarize(cold_samples);

    // Cache churn: invoke every plugin once round-robin.
    let churn_started = Instant::now();
    for plugin in &plugins {
        let (status, body) = chat(&h, &plugin.1).await;
        assert_eq!(status, 200, "churn invoke failed: {body}");
    }
    let churn_ms = churn_started.elapsed().as_secs_f64() * 1000.0;
    let rss_churn = rss_mib(h.pid());
    let metrics_after = metrics(&h).await;
    let compiles =
        metric_value(&metrics_after, "atomic_router_component_compiles_total").unwrap_or(-1.0);
    let evictions =
        metric_value(&metrics_after, "atomic_router_component_evictions_total").unwrap_or(-1.0);
    let pre_hits =
        metric_value(&metrics_after, "atomic_router_precompiled_cache_hits_total").unwrap_or(-1.0);
    let pre_misses = metric_value(
        &metrics_after,
        "atomic_router_precompiled_cache_misses_total",
    )
    .unwrap_or(-1.0);
    let cache_entries =
        metric_value(&metrics_after, "atomic_router_component_cache_entries").unwrap_or(-1.0);

    println!("bench_n={n} bench_hot={hot} pooling={pooling}");
    println!("bench_boot_ms={:.1}", boot.as_secs_f64() * 1000.0);
    println!("bench_boot_compiles={compiles_ready}");
    println!("bench_rss_after_ready_mib={rss_ready:.1}");
    println!("bench_baseline_p50_ms={baseline_p50:.2}");
    println!("bench_rss_after_hot_mib={rss_hot:.1}");
    println!(
        "bench_warm_p50_ms={warm_p50:.2} bench_warm_p95_ms={warm_p95:.2} bench_warm_p99_ms={warm_p99:.2}"
    );
    println!("bench_cold_p50_ms={cold_p50:.2} bench_cold_p99_ms={cold_p99:.2}");
    println!(
        "bench_churn_ms={churn_ms:.1} bench_evictions={evictions} bench_compiles={compiles} bench_cache_entries={cache_entries}"
    );
    println!("bench_precompiled_hits={pre_hits} bench_precompiled_misses={pre_misses}");
    println!("bench_rss_after_churn_mib={rss_churn:.1}");
}
