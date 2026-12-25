//! P16: client connection UX (D190–D192) — `admin_connect_info` over REST and MCP, the
//! any-key vs `[auth] data_tokens` modes, bound-listener URLs and snippets, no secret
//! leakage, and the `atomic-router connect` CLI summary.

mod harness;
mod support;

use std::process::Command;

use harness::{BIN, Harness};
use serde_json::{Value, json};

async fn admin_connect(h: &Harness, token: Option<&str>) -> (u16, Value, String) {
    let mut request = reqwest::Client::new().get(h.admin_url("/api/v1/admin/connect"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.expect("admin connect request");
    let status = response.status().as_u16();
    let text = response.text().await.expect("admin connect body");
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    (status, body, text)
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

async fn mcp_connect(h: &Harness) -> (Value, String) {
    let params = json!({
        "name": "admin_connect_info",
        "arguments": {},
        "_meta": mcp_meta(),
    });
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "admin_connect_info")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": params,
        }))
        .send()
        .await
        .expect("mcp connect request");
    assert_eq!(response.status(), 200);
    let text = response.text().await.expect("mcp connect body");
    let body = parse_jsonrpc(&text);
    let result = &body["result"];
    assert_eq!(result["isError"], json!(false), "{body}");
    let payload = result["content"][0]["text"]
        .as_str()
        .expect("MCP text content");
    (
        serde_json::from_str(payload).expect("connect payload JSON"),
        text,
    )
}

/// Asserts every URL and snippet uses the harness's actual bound ports (never port 0).
/// `data_sample` is the data-plane API key shown in data-plane snippets; `mcp_sample` is the
/// key the MCP `Authorization` header carries (the same value only when
/// `[mcp] require_token = true`, else the any-key sample — D231).
fn assert_bound_urls(h: &Harness, info: &Value, data_sample: &str, mcp_sample: &str) {
    let data = format!("http://{}", h.data_addr);
    let mcp = format!("http://{}/mcp", h.mcp_addr);
    let admin = format!("http://{}/api/v1/admin", h.admin_addr);
    let ui = format!("http://{}/", h.admin_addr);
    assert_eq!(info["data_url"], data.as_str(), "{info}");
    assert_eq!(info["mcp_url"], mcp.as_str(), "{info}");
    assert_eq!(info["admin_url"], admin.as_str(), "{info}");
    assert_eq!(info["ui_url"], ui.as_str(), "{info}");
    assert_eq!(
        info["admin_token_path"],
        h.managed_dir
            .join("admin.token")
            .display()
            .to_string()
            .as_str(),
        "{info}"
    );
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["skills_uri"], "skill://router/atomic-router/SKILL.md");

    let openai_base = format!("{data}/v1");
    let snippets = &info["snippets"];
    let freehand = &snippets["freehand"];
    assert_eq!(freehand["api_base"], openai_base.as_str(), "{freehand}");
    assert_eq!(freehand["api_key"], data_sample, "{freehand}");
    assert_eq!(freehand["mcp_url"], mcp.as_str(), "{freehand}");

    let claude = &snippets["claude_code"];
    assert_eq!(
        claude["env"]["ANTHROPIC_BASE_URL"],
        data.as_str(),
        "{claude}"
    );
    assert_eq!(
        claude["env"]["ANTHROPIC_AUTH_TOKEN"], data_sample,
        "{claude}"
    );
    assert!(
        claude["shell"]
            .as_str()
            .unwrap()
            .contains(&format!("ANTHROPIC_BASE_URL={data}")),
        "{claude}"
    );

    let cursor = &snippets["cursor"];
    assert_eq!(cursor["base_url"], openai_base.as_str(), "{cursor}");
    assert_eq!(cursor["api_key"], data_sample, "{cursor}");
    assert_eq!(cursor["mcp"]["url"], mcp.as_str(), "{cursor}");
    assert_eq!(
        cursor["mcp"]["headers"]["Authorization"],
        format!("Bearer {mcp_sample}"),
        "{cursor}"
    );

    let sdk = &snippets["openai_sdk"];
    assert_eq!(sdk["base_url"], openai_base.as_str(), "{sdk}");
    assert_eq!(sdk["api_key"], data_sample, "{sdk}");
    assert!(
        sdk["python"].as_str().unwrap().contains(&openai_base),
        "{sdk}"
    );
    assert!(
        sdk["node"].as_str().unwrap().contains(&openai_base),
        "{sdk}"
    );

    let generic = &snippets["mcp"];
    assert_eq!(
        generic["config"]["mcpServers"]["atomic-router"]["url"],
        mcp.as_str(),
        "{generic}"
    );
    assert_eq!(
        generic["config"]["mcpServers"]["atomic-router"]["headers"]["Authorization"],
        format!("Bearer {mcp_sample}"),
        "{generic}"
    );
    assert!(
        generic["json"].as_str().unwrap().contains(&mcp),
        "{generic}"
    );
    // Every URL carries a real OS-assigned / configured port, never `:0`.
    for url in [&data, &mcp, &admin, &ui, &openai_base] {
        assert!(!url.ends_with(":0"), "{url}");
    }
}

#[tokio::test]
async fn p16_connect_rest_and_mcp_any_key_mode() {
    let h = Harness::start();

    // The op counts as an admin op: REST needs the bearer token.
    let (status, _, _) = admin_connect(&h, None).await;
    assert_eq!(status, 401);
    let (status, rest, _) = admin_connect(&h, Some("wrong-token")).await;
    assert_eq!(status, 401);
    assert_eq!(rest["error"]["code"], "unauthorized");

    let (status, rest, rest_text) = admin_connect(&h, Some(&h.admin_token)).await;
    assert_eq!(status, 200, "{rest}");
    assert_bound_urls(&h, &rest, "atomic-router-local", "atomic-router-local");
    assert_eq!(
        rest["client_key"],
        json!({
            "mode": "any",
            "sample": "atomic-router-local",
            "note": rest["client_key"]["note"],
            "required_keys_count": 0,
        }),
        "{rest}"
    );
    assert!(
        rest["client_key"]["note"]
            .as_str()
            .unwrap()
            .contains("[auth] data_tokens"),
        "{rest}"
    );
    for surface in [
        "chat",
        "realtime",
        "decision",
        "audio_tts",
        "audio_stt",
        "embedding",
    ] {
        assert_eq!(
            rest["models"][surface], 0,
            "fresh install {surface}: {rest}"
        );
    }
    assert_eq!(rest["mcp_requires_token"], json!(false), "{rest}");
    assert_eq!(rest["counts"], json!({"plugins": 0, "tools": 0}));
    assert!(
        !rest_text.contains(&h.admin_token),
        "REST connect response never contains the admin token value"
    );

    // The same op over MCP returns the same JSON (any-key MCP plane) and no secrets.
    let (mcp, mcp_text) = mcp_connect(&h).await;
    assert_eq!(mcp, rest, "REST/MCP connect parity");
    assert!(
        !mcp_text.contains(&h.admin_token),
        "MCP connect response never contains the admin token value"
    );
    assert!(
        !mcp_text.contains(&format!("{:?}", h.admin_token)),
        "MCP connect response never contains the escaped admin token"
    );

    // Wrong method on `/connect` is the admin 405 envelope, not 404/SPA.
    let response = reqwest::Client::new()
        .post(h.admin_url("/api/v1/admin/connect"))
        .bearer_auth(&h.admin_token)
        .header("Content-Type", "application/json")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "method_not_allowed");

    // Catalog counts reflect the installed plugin (6 models across the 6 surfaces, 2
    // entries; the test plugin's `test-chat` is the only chat model).
    let wasm = support::test_plugin_wasm_bytes();
    let path = h.home.path().join("connect.wasm");
    std::fs::write(&path, wasm).unwrap();
    let response = reqwest::Client::new()
        .post(h.admin_url("/api/v1/admin/plugins"))
        .bearer_auth(&h.admin_token)
        .json(&json!({
            "source": path.to_string_lossy(),
            "settings": { "upstream_url": support::base("connect_any") },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let (status, rest, _) = admin_connect(&h, Some(&h.admin_token)).await;
    assert_eq!(status, 200);
    assert_eq!(rest["counts"], json!({"plugins": 1, "tools": 2}), "{rest}");
    assert_eq!(
        rest["models"],
        json!({
            "chat": 1,
            "realtime": 1,
            "decision": 1,
            "audio_tts": 1,
            "audio_stt": 1,
            "embedding": 1,
        }),
        "{rest}"
    );
    let (mcp, _) = mcp_connect(&h).await;
    assert_eq!(mcp, rest);
}

#[tokio::test]
async fn p16_connect_required_data_tokens_mode() {
    let h = Harness::start_with("[auth]\ndata_tokens = [\"secret-token-1\", \"secret-token-2\"]\n");
    let (status, rest, rest_text) = admin_connect(&h, Some(&h.admin_token)).await;
    assert_eq!(status, 200, "{rest}");
    // `[mcp] require_token` is false here: the data plane needs a data token, the MCP plane
    // stays any-key, so the MCP snippets carry the any-key sample (D231).
    assert_eq!(rest["mcp_requires_token"], json!(false), "{rest}");
    assert_bound_urls(&h, &rest, "<your data_token>", "atomic-router-local");
    assert_eq!(rest["client_key"]["mode"], "required", "{rest}");
    assert_eq!(rest["client_key"]["required_keys_count"], 2, "{rest}");
    // Required mode: data-plane snippets carry a placeholder instead of the any-key sample (D203).
    assert_eq!(rest["client_key"]["sample"], "<your data_token>", "{rest}");
    let note = rest["client_key"]["note"].as_str().unwrap();
    assert!(note.contains("data_tokens"), "{rest}");
    assert!(note.contains("2 configured tokens"), "{rest}");
    assert!(note.contains("data plane requires"), "{rest}");
    assert!(note.contains("MCP plane stays any-key"), "{rest}");
    assert!(note.contains("[mcp] require_token = true"), "{rest}");
    assert_eq!(rest["snippets"]["freehand"]["api_key"], "<your data_token>");
    assert_eq!(
        rest["snippets"]["claude_code"]["env"]["ANTHROPIC_AUTH_TOKEN"],
        "<your data_token>"
    );
    assert_eq!(
        rest["snippets"]["mcp"]["config"]["mcpServers"]["atomic-router"]["headers"]["Authorization"],
        "Bearer atomic-router-local"
    );
    // Configured data tokens never leak — only their count does.
    for secret in ["secret-token-1", "secret-token-2"] {
        assert!(!rest_text.contains(secret), "REST leaked {secret}");
    }
    assert!(!rest_text.contains(&h.admin_token));

    let (mcp, mcp_text) = mcp_connect(&h).await;
    assert_eq!(mcp, rest);
    assert_eq!(mcp["client_key"]["mode"], "required");
    assert_eq!(mcp["client_key"]["required_keys_count"], 2);
    for secret in ["secret-token-1", "secret-token-2", h.admin_token.as_str()] {
        assert!(!mcp_text.contains(secret), "MCP leaked {secret}");
    }
}

#[tokio::test]
async fn p16_connect_mcp_requires_token_flag() {
    let h = Harness::start_with(
        "[mcp]\nrequire_token = true\n\n[auth]\ndata_tokens = [\"secret-token-1\"]\n",
    );
    let (status, rest, _) = admin_connect(&h, Some(&h.admin_token)).await;
    assert_eq!(status, 200, "{rest}");
    assert_eq!(rest["mcp_requires_token"], json!(true), "{rest}");
    assert_eq!(rest["client_key"]["mode"], "required", "{rest}");
    assert_eq!(rest["client_key"]["required_keys_count"], 1, "{rest}");
    // require_token = true: both planes require the data token, so the MCP snippets carry
    // the placeholder too (D231).
    assert_bound_urls(&h, &rest, "<your data_token>", "<your data_token>");
    let note = rest["client_key"]["note"].as_str().unwrap();
    assert!(note.contains("data and MCP planes require"), "{rest}");
    assert_eq!(
        rest["snippets"]["mcp"]["config"]["mcpServers"]["atomic-router"]["headers"]["Authorization"],
        "Bearer <your data_token>"
    );

    // Over MCP with require_token on, the connect op needs the configured data token.
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "admin_connect_info")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "admin_connect_info", "arguments": {}, "_meta": mcp_meta()},
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "admin_connect_info")
        .bearer_auth("secret-token-1")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "admin_connect_info", "arguments": {}, "_meta": mcp_meta()},
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = parse_jsonrpc(&response.text().await.unwrap());
    let payload: Value =
        serde_json::from_str(body["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload, rest, "REST/MCP connect parity");
    assert_eq!(payload["mcp_requires_token"], json!(true));
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn free_ports() -> (u16, u16, u16) {
    (free_port(), free_port(), free_port())
}

#[tokio::test]
async fn p16_connect_cli_summary_live_and_fallback() {
    // `--help` lists the connect subcommand.
    let help = Command::new(BIN)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("connect"), "{help_text}");
    assert!(help_text.contains("rotate-admin-token"), "{help_text}");
    // L11: --help states the client-key rule for both planes and the separate admin token.
    for needle in [
        "CLIENT KEY",
        "atomic-router-local",
        "[auth] data_tokens",
        "[mcp] require_token = true",
        "admin.token",
    ] {
        assert!(
            help_text.contains(needle),
            "--help missing {needle:?}:\n{help_text}"
        );
    }

    // Live router: the CLI reads GET /connect and prints real bound URLs + count line.
    let (data_port, mcp_port, admin_port) = free_ports();
    let h = Harness::start_with_config_text(|managed_dir, database_path| {
        format!(
            "[listen]\ndata = \"127.0.0.1:{data_port}\"\nmcp = \"127.0.0.1:{mcp_port}\"\nadmin = \"127.0.0.1:{admin_port}\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n",
            database_path.display(),
            managed_dir.display()
        )
    });
    assert_eq!(h.data_addr, format!("127.0.0.1:{data_port}"));
    let output = Command::new(BIN)
        .arg("--config")
        .arg(&h.config_path)
        .arg("connect")
        .env("HOME", h.home.path())
        .output()
        .expect("run connect");
    assert!(output.status.success(), "connect failed: {output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let data_url = format!("http://{}", h.data_addr);
    let mcp_url = format!("http://{}/mcp", h.mcp_addr);
    let admin_url = format!("http://{}/api/v1/admin", h.admin_addr);
    let ui_url = format!("http://{}/", h.admin_addr);
    for needle in [
        "atomic-router v",
        data_url.as_str(),
        &format!("{data_url}/v1"),
        mcp_url.as_str(),
        admin_url.as_str(),
        ui_url.as_str(),
        &h.managed_dir.join("admin.token").display().to_string(),
        "skill://router/atomic-router/SKILL.md",
        "atomic-router-local",
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_AUTH_TOKEN",
        "Freehand",
        "Claude Code",
        "Cursor",
        "OpenAI SDK",
        "Generic MCP",
        "Bearer atomic-router-local",
        "Catalog:",
    ] {
        assert!(
            stdout.contains(needle),
            "connect output missing {needle:?}:\n{stdout}"
        );
    }
    assert!(
        !stdout.contains(&h.admin_token),
        "connect CLI output never prints the admin token value"
    );

    // No running router: the CLI falls back to config-derived URLs and notes the gap.
    let home = tempfile::tempdir().unwrap();
    let managed = home.path().join("managed");
    let config_path = home.path().join("config.toml");
    let (data_port, mcp_port, admin_port) = free_ports();
    std::fs::write(
        &config_path,
        format!(
            "[listen]\ndata = \"127.0.0.1:{data_port}\"\nmcp = \"127.0.0.1:{mcp_port}\"\nadmin = \"127.0.0.1:{admin_port}\"\n\n[database]\npath = \"{}/router.sqlite3\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[auth]\ndata_tokens = [\"secret-token-1\"]\n",
            managed.display(),
            managed.display()
        ),
    )
    .unwrap();
    let output = Command::new(BIN)
        .arg("--config")
        .arg(&config_path)
        .arg("connect")
        .env("HOME", home.path())
        .output()
        .expect("run connect fallback");
    assert!(
        output.status.success(),
        "connect fallback failed: {output:?}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("http://127.0.0.1:{data_port}")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("http://127.0.0.1:{mcp_port}/mcp")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("http://127.0.0.1:{admin_port}/api/v1/admin")),
        "{stdout}"
    );
    assert!(
        stdout.contains("Client API key (required mode)"),
        "{stdout}"
    );
    assert!(stdout.contains("<your data_token>"), "{stdout}");
    assert!(stdout.contains("1 configured token"), "{stdout}");
    // Data plane required, MCP any-key (require_token is false): the summary says so and
    // the Generic MCP snippet keeps the any-key sample.
    assert!(stdout.contains("MCP auth: any key"), "{stdout}");
    assert!(stdout.contains("Bearer atomic-router-local"), "{stdout}");
    // Accurate fallback note: names run.json, the readiness line and the Connect page; no
    // false "not answering on the configured admin listener" claim.
    assert!(stdout.contains("configured addresses"), "{stdout}");
    assert!(stdout.contains("run.json"), "{stdout}");
    assert!(stdout.contains("readiness line"), "{stdout}");
    assert!(stdout.contains("Connect page"), "{stdout}");
    assert!(
        !stdout.contains("not answering on the configured admin listener"),
        "{stdout}"
    );
    assert!(!stdout.contains("secret-token-1"), "{stdout}");
}

/// M1: with no live run.json, `connect --admin-addr <override>` must probe the override
/// BEFORE the configured [listen].admin listener, so a different router on the configured
/// port cannot shadow the one the caller asked for.
#[tokio::test]
async fn p16_connect_cli_prefers_admin_addr_override_before_configured() {
    // Router A: answers on the configured admin address, token T.
    let a = Harness::start();
    // Router B: shares A's admin token so either configured or override address would
    // authenticate; only the probe order decides which router's URLs are printed.
    let token = a.admin_token.clone();
    let shared_token = token.clone();
    let b = Harness::start_with_config_text(move |managed_dir, database_path| {
        std::fs::create_dir_all(managed_dir).unwrap();
        std::fs::write(managed_dir.join("admin.token"), &shared_token).unwrap();
        format!(
            "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n",
            database_path.display(),
            managed_dir.display()
        )
    });
    assert_eq!(b.admin_token, token);
    assert_ne!(a.admin_addr, b.admin_addr);

    // The CLI's config names A's admin address; run.json is absent; override points at B.
    let home = tempfile::tempdir().unwrap();
    let managed = home.path().join("managed");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("admin.token"), &token).unwrap();
    let data_port = free_port();
    let mcp_port = free_port();
    let config_path = home.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[listen]\ndata = \"127.0.0.1:{data_port}\"\nmcp = \"127.0.0.1:{mcp_port}\"\nadmin = \"{}\"\n\n[database]\npath = \"{}/router.sqlite3\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n",
            a.admin_addr,
            managed.display(),
            managed.display()
        ),
    )
    .unwrap();
    let output = Command::new(BIN)
        .arg("--config")
        .arg(&config_path)
        .arg("--admin-addr")
        .arg(&b.admin_addr)
        .arg("connect")
        .env("HOME", home.path())
        .output()
        .expect("run connect with override");
    assert!(
        output.status.success(),
        "connect failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("http://{}/v1", b.data_addr)),
        "expected the --admin-addr router (B) URLs, got:\n{stdout}"
    );
    assert!(
        !stdout.contains(&a.data_addr),
        "configured admin listener (A) shadowed the override:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("http://{}/api/v1/admin", b.admin_addr)),
        "{stdout}"
    );
}
