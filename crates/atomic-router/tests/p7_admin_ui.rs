//! P7: the admin UI SPA (`ui/dist`, committed and embedded by `crates/admin-ui`) served on
//! the admin listener next to `/api/v1/admin/*` (D131, D132).

mod harness;
mod support;

use std::path::{Path, PathBuf};

use harness::Harness;
use serde_json::Value;

fn ui_dist() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist")
}

fn disk_index() -> String {
    std::fs::read_to_string(ui_dist().join("index.html")).expect("committed ui/dist/index.html")
}

/// Asset URLs referenced from index.html: `/assets/<name>` (script src + stylesheet href).
fn asset_urls(index: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = index;
    while let Some(start) = rest.find("/assets/") {
        let tail = &rest[start..];
        let end = tail.find(['"', '\'', '>', ')']).unwrap_or(tail.len());
        out.push(tail[..end].to_string());
        rest = &tail[end..];
    }
    out
}

#[tokio::test]
async fn p7_admin_ui_serves_spa_without_auth() {
    let h = Harness::start();
    let client = reqwest::Client::new();
    let index = disk_index();

    // `/` — embedded index.html, no bearer needed.
    let response = client.get(h.admin_url("/")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/html; charset=utf-8"
    );
    assert_eq!(response.headers().get("cache-control").unwrap(), "no-cache");
    let body = response.text().await.unwrap();
    assert_eq!(
        body, index,
        "GET / must be the committed ui/dist/index.html"
    );
    assert!(
        body.contains("<div id=\"root\">"),
        "index.html mounts the SPA"
    );

    // Hashed assets referenced by index.html: served without auth, correct type, immutable cache.
    let urls = asset_urls(&index);
    assert!(
        urls.iter().any(|url| url.ends_with(".js")),
        "index.html references a JS bundle: {urls:?}"
    );
    assert!(
        urls.iter().any(|url| url.ends_with(".css")),
        "index.html references a CSS bundle: {urls:?}"
    );
    for url in &urls {
        let response = client.get(h.admin_url(url)).send().await.unwrap();
        assert_eq!(response.status(), 200, "GET {url}");
        let content_type = response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        if url.ends_with(".js") {
            assert_eq!(content_type, "text/javascript; charset=utf-8", "{url}");
        } else if url.ends_with(".css") {
            assert_eq!(content_type, "text/css; charset=utf-8", "{url}");
        }
        let cache = response
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cache.contains("max-age=31536000"), "{url}: {cache}");
        assert!(cache.contains("immutable"), "{url}: {cache}");
        assert_eq!(
            response.headers().get("x-content-type-options").unwrap(),
            "nosniff",
            "{url}"
        );
        let served = response.bytes().await.unwrap();
        let on_disk = std::fs::read(ui_dist().join(url.trim_start_matches('/'))).unwrap();
        assert_eq!(served.as_ref(), on_disk.as_slice(), "{url} matches ui/dist");
    }

    // Root static file (favicon).
    let response = client
        .get(h.admin_url("/favicon.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "image/svg+xml"
    );
    assert_eq!(
        response.headers().get("cache-control").unwrap(),
        "public, max-age=3600"
    );
    assert_eq!(
        response.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    let svg = response.bytes().await.unwrap();
    assert_eq!(
        svg.as_ref(),
        std::fs::read(ui_dist().join("favicon.svg"))
            .unwrap()
            .as_slice()
    );

    // Deep client routes fall back to index.html (no auth, no-cache).
    for route in [
        "/plugins/github%3Aorg%2Frepo%3Av1%3Aprovider.wasm",
        "/records/019a0000-0000-7000-8000-000000000000",
        "/settings",
        "/connect",
        "/some/unknown/client/route",
    ] {
        let response = client.get(h.admin_url(route)).send().await.unwrap();
        assert_eq!(response.status(), 200, "GET {route}");
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "text/html; charset=utf-8",
            "{route}"
        );
        assert_eq!(
            response.headers().get("cache-control").unwrap(),
            "no-cache",
            "{route}"
        );
        assert_eq!(
            response.text().await.unwrap(),
            index,
            "{route} serves index.html"
        );
    }

    // HEAD / works (axum GET handles HEAD).
    let response = client.head(h.admin_url("/")).send().await.unwrap();
    assert_eq!(response.status(), 200);

    // A missing hashed asset is a JSON 404, not index.html.
    let response = client
        .get(h.admin_url("/assets/missing-abc123.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");

    // Non-GET on a client route, `/` or a matched asset route is a JSON 405 envelope.
    for path in ["/plugins", "/", "/assets/missing-abc123.js"] {
        let response = client.post(h.admin_url(path)).send().await.unwrap();
        assert_eq!(response.status(), 405, "POST {path}");
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json",
            "POST {path}"
        );
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], "method_not_allowed", "POST {path}");
    }
}

#[tokio::test]
async fn p7_admin_ui_keeps_admin_api_and_json_404() {
    let h = Harness::start();
    let client = reqwest::Client::new();

    // Known admin route: bearer required, then JSON.
    let response = client
        .get(h.admin_url("/api/v1/admin/plugins"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    let response = client
        .get(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["items"], serde_json::json!([]));

    // Unknown admin path: JSON 404 with the admin envelope (and still bearer-gated).
    let response = client
        .get(h.admin_url("/api/v1/admin/nope"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");
    assert!(body["error"]["message"].is_string());

    let response = client
        .get(h.admin_url("/api/v1/admin/nope"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    // Wrong method on a known admin route: JSON 405 envelope (not the SPA).
    let response = client
        .delete(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "method_not_allowed");

    // Unknown op on an existing admin pattern: JSON 404.
    let response = client
        .get(h.admin_url("/api/v1/admin/plugins/does-not-exist"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");

    // Unknown non-admin `/api/...` paths stay JSON 404, never the SPA fallback.
    for path in ["/api", "/api/unknown", "/api/v2/whatever"] {
        let response = client.get(h.admin_url(path)).send().await.unwrap();
        assert_eq!(response.status(), 404, "GET {path}");
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json",
            "{path}"
        );
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], "not_found", "{path}");
    }
    let response = client
        .post(h.admin_url("/api/unknown"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "method_not_allowed");
}

#[tokio::test]
async fn p7_admin_ui_embedded_dist_matches_disk() {
    let h = Harness::start();
    let client = reqwest::Client::new();

    // Every file committed under ui/dist is reachable and byte-identical to disk.
    let mut files = Vec::new();
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(relative);
            }
        }
    }
    walk(&ui_dist(), &ui_dist(), &mut files);
    files.sort();
    assert!(
        files.iter().any(|file| file == "index.html"),
        "ui/dist/index.html is committed"
    );
    assert!(
        files.iter().any(|file| file.starts_with("assets/")),
        "ui/dist/assets is committed: {files:?}"
    );

    for file in &files {
        let url = if file == "index.html" {
            "/".to_string()
        } else {
            format!("/{file}")
        };
        let response = client.get(h.admin_url(&url)).send().await.unwrap();
        assert_eq!(response.status(), 200, "GET {url}");
        let served = response.bytes().await.unwrap();
        let on_disk = std::fs::read(ui_dist().join(file)).unwrap();
        assert_eq!(
            served.as_ref(),
            on_disk.as_slice(),
            "{url} matches ui/dist/{file}"
        );
    }

    // The embedded index is the committed one and every asset it references exists on disk.
    let response = client.get(h.admin_url("/")).send().await.unwrap();
    let embedded_index = response.text().await.unwrap();
    assert_eq!(embedded_index, disk_index());
    for url in asset_urls(&embedded_index) {
        assert!(
            ui_dist().join(url.trim_start_matches('/')).is_file(),
            "index references {url} which exists in ui/dist"
        );
    }
}

#[test]
fn p7_admin_ui_bundle_covers_dependency_and_sync_views() {
    // D147/D148 admin views: plugin dependency badges, dynamic-catalog metadata and the
    // remove dialog's dependents + force option are compiled into the committed bundle.
    let index = disk_index();
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist/assets");
    let mut bundles = Vec::new();
    for entry in std::fs::read_dir(&assets).expect("read ui/dist/assets") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "js") {
            bundles.push(path);
        }
    }
    let js = bundles
        .iter()
        .map(|path| {
            let url = format!("/assets/{}", path.file_name().unwrap().to_string_lossy());
            assert!(index.contains(&url), "index.html references {url}");
            std::fs::read_to_string(path).expect("read bundle")
        })
        .collect::<Vec<_>>()
        .join("\n");
    for needle in [
        "missing_dependencies",
        ".dependencies",
        "catalog_ttl_s",
        "synced_at",
        "sync_error",
        "Installed plugins depend on this one",
        "Force remove",
        "dynamic catalog, TTL",
        // D191: the Connect page and first-run Overview guidance are in the bundle.
        "atomic-router-local",
        "data_tokens",
        "Client API key",
        "Get started",
        "Connect a client",
        "missing_settings",
        "models_count",
        "entries_count",
        "set the key to sync the full catalog",
        "Open settings",
        "Sync now",
        "Syncing catalog",
        "catalog sync started",
        // D209: Connect Freehand commands, MCP = admin warning and required-mode placeholder.
        "freehand mcp add atomic-router",
        "--provider openai-chat",
        "--api-key-env ATOMIC_ROUTER_API_KEY",
        "api_key_env",
        "mcp_servers",
        "MCP is admin",
        "exposes all admin_* tools",
        "[mcp] require_token is on",
        "admin_settings_set",
        "your data_token",
        "data token",
        "skill://router/atomic-router-security/SKILL.md",
        // D210: plugin help map, key helper, records entry column and first-run checklist.
        "AI/ML API",
        "OpenRouter",
        "Hirebase",
        "Monid",
        "Atomic Mail",
        "Jev (TypeSafe)",
        "https://aimlapi.com/app/keys",
        "https://openrouter.ai/keys",
        "https://fal.ai/dashboard/keys",
        "https://monid.ai",
        "https://app.hirebase.org/user/settings?section=api",
        "What it does",
        "Price / free limits",
        "What leaves the machine",
        "Where to get the key",
        "How to set the key",
        "Get the key:",
        "what it costs, where the key comes from",
        "Model / entry",
        "Start &amp; connect an agent",
        "Set a provider key",
        "Try a tool or model",
        "Read the admin token on this machine",
        "No plugins installed",
        "No settings declared",
        // D231/D233: separate plane key badges and the configured-plugin chat model sample.
        "Data plane:",
        "MCP:",
        "MCP plane stays any-key",
        "<chat-model>",
        "No chat model from a plugin with all settings configured yet",
        // D251/D252 (v0.4): Analytics page, update banner/About UX and the UI kit chart.
        "Analytics",
        "Restart & update",
        "Skip this version",
        "Check now",
        "--chart-1",
        "Export CSV",
        "Group by",
        "Latency",
    ] {
        assert!(
            js.contains(needle),
            "committed UI bundle contains {needle:?}; rebuild ui/dist after changing ui/src"
        );
    }
}

#[tokio::test]
async fn p7_admin_ui_plugin_json_carries_dependency_and_sync_fields() {
    let h = Harness::start();
    let client = reqwest::Client::new();
    let wasm = support::test_plugin_wasm_bytes();
    let path = h.home.path().join("p7_ui.wasm");
    std::fs::write(&path, wasm).expect("write test plugin wasm");
    let upstream = support::base("p7_ui");
    let response = client
        .post(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .json(&serde_json::json!({
            "source": path.to_string_lossy(),
            "settings": { "upstream_url": upstream },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let plugin: Value = response.json().await.unwrap();
    assert_eq!(plugin["status"], "active", "{plugin}");

    // The fields the admin UI plugin views read (D147, D148).
    let body = &plugin;
    assert_eq!(body["dependencies"], serde_json::json!([]), "{body}");
    assert_eq!(
        body["missing_dependencies"],
        serde_json::json!([]),
        "{body}"
    );
    assert_eq!(body["catalog_ttl_s"], 0, "{body}");
    assert_eq!(body["synced_at"], 0, "{body}");
    assert_eq!(body["sync_error"], Value::Null, "{body}");
    // D184/D186: required setting unset is reported; catalog counts are the static rows.
    assert_eq!(
        body["missing_settings"],
        serde_json::json!(["api_key"]),
        "{body}"
    );
    assert_eq!(body["models_count"], 6, "{body}");
    assert_eq!(body["entries_count"], 2, "{body}");
    let list: Value = client
        .get(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let item = &list["items"][0];
    assert_eq!(item["dependencies"], serde_json::json!([]), "{list}");
    assert_eq!(
        item["missing_dependencies"],
        serde_json::json!([]),
        "{list}"
    );
    assert_eq!(item["catalog_ttl_s"], 0, "{list}");
    assert_eq!(item["synced_at"], 0, "{list}");
    assert_eq!(item["sync_error"], Value::Null, "{list}");
    assert_eq!(
        item["missing_settings"],
        serde_json::json!(["api_key"]),
        "{list}"
    );
    assert_eq!(item["models_count"], 6, "{list}");
    assert_eq!(item["entries_count"], 2, "{list}");
    let detail: Value = client
        .get(h.admin_url(&format!(
            "/api/v1/admin/plugins/{}",
            plugin["id"].as_str().unwrap()
        )))
        .bearer_auth(&h.admin_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        detail["plugin"]["dependencies"],
        serde_json::json!([]),
        "{detail}"
    );
    assert_eq!(
        detail["plugin"]["missing_dependencies"],
        serde_json::json!([]),
        "{detail}"
    );
    assert_eq!(detail["plugin"]["catalog_ttl_s"], 0, "{detail}");
    assert_eq!(detail["plugin"]["synced_at"], 0, "{detail}");
    assert_eq!(detail["plugin"]["sync_error"], Value::Null, "{detail}");
    assert_eq!(
        detail["plugin"]["missing_settings"],
        serde_json::json!(["api_key"]),
        "{detail}"
    );
    assert_eq!(detail["plugin"]["models_count"], 6, "{detail}");
    assert_eq!(detail["plugin"]["entries_count"], 2, "{detail}");
}
