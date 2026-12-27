//! P23 update lifecycle (D247): admin update ops against a fake GitHub release
//! (`support`'s server serving the signed `crates/update` fixtures), `POST /update/apply`
//! 202 + foreground `execv` restart (same PID, original argv, run.json removed), service
//! mode exit 75, the boot guard rollback after three failed boots, and the post-update
//! default-plugin refresh triggered by `mark_ready`.

#![cfg(unix)]

mod harness;
mod support;

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::Harness;
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_atomic-router");

/// Serializes the update tests: each stages a freshly written `--version` script and
/// applies/execs it, and parallel builds/execs of new temp-dir scripts make the 5 s
/// `--version` check flaky on macOS (on-demand executable scanning).
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn update_section(extra: &str) -> String {
    let pubkey = support::TEST_UPDATE_PUBKEY.replace('\n', "\\n");
    format!(
        "[update]\nenabled = true\ncheck_interval_s = 0\nchannel = \"stable\"\nupdate_plugins = false\nminisign_pubkey = \"{pubkey}\"\n{extra}"
    )
}

async fn admin_request(
    base: &str,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{base}/api/v1/admin{path}"))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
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

async fn mcp_call(mcp_url: &str, name: &str, arguments: Value) -> Value {
    let response = reqwest::Client::new()
        .post(mcp_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments,
                "_meta": mcp_meta(),
            },
        }))
        .send()
        .await
        .expect("mcp request");
    assert_eq!(response.status().as_u16(), 200);
    parse_jsonrpc(&response.text().await.expect("mcp body"))
}

fn mcp_result_json(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("content text");
    serde_json::from_str(text).expect("tool result JSON")
}

async fn wait_plugin_version(
    admin_base: &str,
    token: &str,
    plugin_key: &str,
    version: &str,
) -> Value {
    let deadline = Instant::now() + harness::ready_timeout();
    loop {
        let (status, plugins) =
            admin_request(admin_base, token, reqwest::Method::GET, "/plugins", None).await;
        assert_eq!(status, 200, "{plugins}");
        if let Some(plugin) = plugins["items"]
            .as_array()
            .and_then(|items| items.iter().find(|p| p["plugin_key"] == plugin_key))
            && plugin["version"] == version
        {
            return plugins;
        }
        assert!(
            Instant::now() < deadline,
            "plugin {plugin_key} never reached version {version}: {plugins}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn p23_update_info_check_ignore_apply_lifecycle() {
    let _serial = SERIAL.lock().await;
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())];
    let h = Harness::start_with_env(&update_section(""), &envs);
    let admin_base = format!("http://{}", h.admin_addr);
    let token = h.admin_token.clone();

    // GET /update: reads local state only (enabled/idle, no latest, no staged).
    let (status, info) =
        admin_request(&admin_base, &token, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["current_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["enabled"], true);
    assert_eq!(info["channel"], "stable");
    assert_eq!(info["status"], "idle");
    assert_eq!(info["staged"], false);
    assert_eq!(info["applying"], false);
    assert_eq!(info["rolled_back"], false);
    assert_eq!(info["restart_required"], false);
    assert!(info["latest"].is_null(), "{info}");
    assert!(info["checked_at"].is_null(), "{info}");
    assert!(info["last_success_at"].is_null(), "{info}");
    assert!(info["download"].is_null(), "{info}");
    assert!(info["ignored_version"].is_null(), "{info}");
    assert!(info["last_error"].is_null(), "{info}");
    assert!(info["plugin_error"].is_null(), "{info}");

    // Apply with nothing staged → 409 conflict details.reason = update_not_staged.
    let (status, body) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/apply",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict", "{body}");
    assert_eq!(body["error"]["details"]["reason"], "update_not_staged");

    // POST /update/check: checks and stages the signed 9.9.9 fixture.
    let (status, checked) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/check",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["status"], "staged", "{checked}");
    assert_eq!(checked["latest"]["version"], "9.9.9", "{checked}");
    assert_eq!(checked["latest"]["tag"], "v9.9.9", "{checked}");
    assert_eq!(
        checked["latest"]["release_url"],
        format!("{base}/aimlapi/atomic-router/releases/tag/v9.9.9")
    );
    assert_eq!(
        checked["latest"]["asset"],
        support::update_asset(),
        "{checked}"
    );
    assert_eq!(checked["latest"]["signature_verified"], true);
    assert_eq!(checked["staged"], true);
    assert_eq!(checked["restart_required"], true);
    assert_eq!(checked["applying"], false);
    assert!(checked["last_error"].is_null(), "{checked}");
    // `staged` is a bool in the response (the state object never leaks, D247).
    assert!(checked["staged"].is_boolean(), "{checked}");

    // GET /update reports the same staged state; MCP admin_update_info has parity.
    let (status, info) =
        admin_request(&admin_base, &token, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200);
    assert_eq!(info["status"], "staged");
    assert_eq!(info["staged"], true);
    let mcp_url = format!("http://{}/mcp", h.mcp_addr);
    let via_mcp = mcp_call(&mcp_url, "admin_update_info", json!({})).await;
    assert_eq!(via_mcp["result"]["isError"], false, "{via_mcp}");
    let mcp_info = mcp_result_json(&via_mcp);
    assert_eq!(mcp_info["current_version"], info["current_version"]);
    assert_eq!(mcp_info["status"], info["status"]);
    assert_eq!(mcp_info["staged"], info["staged"]);
    assert_eq!(mcp_info["latest"], info["latest"]);

    // POST /update/ignore: sets ignored_version, clears latest/stage, status idle.
    let (status, ignored) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/ignore",
        Some(json!({ "version": "9.9.9" })),
    )
    .await;
    assert_eq!(status, 200, "{ignored}");
    assert_eq!(ignored["ignored_version"], "9.9.9", "{ignored}");
    assert_eq!(ignored["status"], "idle", "{ignored}");
    assert!(ignored["latest"].is_null(), "{ignored}");
    assert_eq!(ignored["staged"], false);
    assert_eq!(ignored["restart_required"], false);
    assert!(
        !h.managed_dir.join("updates").join("9.9.9").exists(),
        "the ignored stage directory is removed"
    );

    // {"version": null} clears ignored_version and returns UpdateInfo.
    let (status, cleared) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/ignore",
        Some(json!({ "version": null })),
    )
    .await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["ignored_version"].is_null(), "{cleared}");
    assert_eq!(cleared["current_version"], env!("CARGO_PKG_VERSION"));
    // Re-ignore 9.9.9 so the rest of the lifecycle below still sees it ignored.
    let (status, ignored_again) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/ignore",
        Some(json!({ "version": "9.9.9" })),
    )
    .await;
    assert_eq!(status, 200, "{ignored_again}");
    assert_eq!(ignored_again["ignored_version"], "9.9.9");

    // Bad / missing version → 400 invalid_request details.field = "version".
    for body in [json!({"version": "not-a-version"}), json!({})] {
        let (status, error) = admin_request(
            &admin_base,
            &token,
            reqwest::Method::POST,
            "/update/ignore",
            Some(body),
        )
        .await;
        assert_eq!(status, 400, "{error}");
        assert_eq!(error["error"]["code"], "invalid_request", "{error}");
        assert_eq!(error["error"]["details"]["field"], "version", "{error}");
    }

    // The ignored version is not offered again on the next check (no stage).
    let (status, checked) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/check",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["status"], "idle", "{checked}");
    assert!(checked["latest"].is_null(), "{checked}");
    assert_eq!(checked["ignored_version"], "9.9.9");
    assert_eq!(checked["staged"], false);

    // Without auth the update ops are 401.
    let response = reqwest::Client::new()
        .get(format!("{admin_base}/api/v1/admin/update"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 401);
}

/// A child process spawned against a temp HOME/config; stderr lines and stdout are drained
/// in background threads so the test can wait for readiness or the exit status.
struct Spawned {
    child: Child,
    stderr: Arc<Mutex<Vec<String>>>,
    stdout_path: PathBuf,
    ready_rx: std::sync::mpsc::Receiver<String>,
}

impl Spawned {
    fn spawn(home: &Path, config: &Path, bin: &Path, envs: &[(&str, &str)]) -> Self {
        // Stdout goes to a file (not a pipe): the foreground restart `execv`s the fixture
        // script with the same fds, and a file keeps its output without a reader race.
        let stdout_path = home.join(format!(
            "stdout-{}-{}.log",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let stdout_file = std::fs::File::create(&stdout_path).expect("create stdout file");
        let mut command = Command::new(bin);
        command
            .arg("--config")
            .arg(config)
            .env("HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout_file))
            .stderr(Stdio::piped());
        for key in ["XPC_SERVICE_NAME", "INVOCATION_ID", "JOURNAL_STREAM"] {
            command.env_remove(key);
        }
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("spawn atomic-router");
        let stderr = child.stderr.take().expect("stderr piped");
        let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let shared_err = Arc::clone(&stderr_lines);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                shared_err.lock().unwrap().push(line.clone());
                let _ = tx.send(line);
            }
        });
        Self {
            child,
            stderr: stderr_lines,
            stdout_path,
            ready_rx: rx,
        }
    }

    fn wait_ready(&mut self) -> (String, String, String) {
        let deadline = Instant::now() + harness::ready_timeout();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for readiness; stderr:\n{}",
                self.stderr_lines()
            );
            match self
                .ready_rx
                .recv_timeout(remaining.min(Duration::from_millis(100)))
            {
                Ok(line) => {
                    if let Some(addresses) = harness::parse_readiness(&line) {
                        return addresses;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        panic!(
                            "atomic-router exited before readiness ({status}); stderr:\n{}",
                            self.stderr_lines()
                        );
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let status = self.child.try_wait().ok().flatten();
                    panic!(
                        "atomic-router exited before readiness ({status:?}); stderr:\n{}",
                        self.stderr_lines()
                    );
                }
            }
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "process did not exit within {timeout:?}; stderr:\n{}",
                self.stderr_lines()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn stderr_lines(&self) -> String {
        self.stderr.lock().unwrap().join("\n")
    }

    fn stdout_text(&self) -> String {
        std::fs::read_to_string(&self.stdout_path).unwrap_or_default()
    }

    fn stop(&mut self) {
        harness::terminate_child(&mut self.child, Duration::from_secs(5));
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn copy_binary(home: &Path) -> PathBuf {
    let dir = home.join("bin");
    std::fs::create_dir_all(&dir).expect("create bin dir");
    let dst = dir.join("atomic-router");
    std::fs::copy(BIN, &dst).expect("copy binary");
    std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755)).expect("chmod binary");
    dst
}

fn write_config(home: &Path, update: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let managed_dir = home.join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let config_path = home.join("config.toml");
    let text = format!(
        "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n\n{update}\n",
        database_path.display(),
        managed_dir.display()
    );
    std::fs::write(&config_path, text).expect("write config");
    (
        config_path,
        managed_dir.clone(),
        database_path,
        managed_dir.join("admin.token"),
    )
}

fn fixture_binary() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../update/tests/fixtures/atomic-router"),
    )
    .expect("update fixture binary")
}

/// Checks + applies against the fake GitHub and waits for the process to restart.
async fn check_and_apply(admin_base: &str, token: &str) -> Value {
    let client = reqwest::Client::new();
    let checked = client
        .post(format!("{admin_base}/api/v1/admin/update/check"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .expect("check");
    assert_eq!(checked.status().as_u16(), 200);
    let checked: Value = checked.json().await.unwrap();
    assert_eq!(checked["status"], "staged", "{checked}");
    let response = client
        .post(format!("{admin_base}/api/v1/admin/update/apply"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .expect("apply");
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, 202, "{body}");
    body
}

#[tokio::test]
async fn p23_update_apply_foreground_execv_restarts() {
    let _serial = SERIAL.lock().await;
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, _db, token_path) =
        write_config(home.path(), &update_section(""));
    let bin = copy_binary(home.path());
    let original_bin = std::fs::read(&bin).expect("read copied binary");
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())];
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (data, mcp, admin) = child.wait_ready();
    assert!(!data.is_empty() && !mcp.is_empty() && !admin.is_empty());
    let token = std::fs::read_to_string(&token_path)
        .expect("admin token")
        .trim()
        .to_string();
    assert!(managed_dir.join("run.json").is_file());

    // Check via REST, apply via MCP (admin_update_apply 202 ack content parity, M1).
    let admin_base = format!("http://{admin}");
    let checked: Value = reqwest::Client::new()
        .post(format!("{admin_base}/api/v1/admin/update/check"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .expect("check")
        .json()
        .await
        .unwrap();
    assert_eq!(checked["status"], "staged", "{checked}");
    let mcp_url = format!("http://{mcp}/mcp");
    let applied = mcp_call(&mcp_url, "admin_update_apply", json!({})).await;
    assert_eq!(applied["result"]["isError"], false, "{applied}");
    let ack = mcp_result_json(&applied);
    assert_eq!(ack["status"], "applying", "{ack}");
    assert_eq!(ack["from_version"], env!("CARGO_PKG_VERSION"), "{ack}");
    assert_eq!(ack["to_version"], "9.9.9", "{ack}");
    assert_eq!(ack["restart"], "foreground", "{ack}");
    assert_eq!(ack["restart_in_ms"], 300, "{ack}");

    // The foreground restart execv's the replaced binary with the original argv: the
    // fixture script runs (printing its version) and exits 0 under the same PID.
    let status = child.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(0), "stderr:\n{}", child.stderr_lines());
    assert!(
        child.stdout_text().contains("atomic-router 9.9.9"),
        "stdout: {:?}",
        child.stdout_text()
    );
    assert_eq!(
        std::fs::read(&bin).expect("read replaced binary"),
        fixture_binary(),
        "install path holds the staged binary"
    );
    assert!(
        !managed_dir.join("run.json").exists(),
        "run.json is removed before the restart"
    );
    let backup = managed_dir
        .join("updates")
        .join("previous")
        .join(format!("atomic-router-{}", env!("CARGO_PKG_VERSION")));
    assert_eq!(
        std::fs::read(&backup).expect("backup binary"),
        original_bin,
        "the previous binary is backed up"
    );
    let state: Value = serde_json::from_str(
        &std::fs::read_to_string(managed_dir.join("updates/state.json")).expect("state"),
    )
    .expect("state json");
    assert_eq!(state["status"], "applying", "{state}");
    assert_eq!(state["pending"]["to_version"], "9.9.9", "{state}");
    assert_eq!(state["pending"]["from_version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn p23_update_apply_service_mode_exits_75() {
    let _serial = SERIAL.lock().await;
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, _db, token_path) =
        write_config(home.path(), &update_section(""));
    let bin = copy_binary(home.path());
    let envs = [
        ("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str()),
        ("XPC_SERVICE_NAME", "com.aimlapi.atomic-router.test"),
    ];
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (_data, _mcp, admin) = child.wait_ready();
    let token = std::fs::read_to_string(&token_path)
        .expect("admin token")
        .trim()
        .to_string();
    let ack = check_and_apply(&format!("http://{admin}"), &token).await;
    assert_eq!(ack["restart"], "service", "{ack}");
    let status = child.wait_exit(Duration::from_secs(20));
    assert_eq!(
        status.code(),
        Some(75),
        "status {status:?}; stderr:\n{}",
        child.stderr_lines()
    );
    assert_eq!(
        std::fs::read(&bin).expect("read replaced binary"),
        fixture_binary()
    );
    assert!(!managed_dir.join("run.json").exists());
}

#[tokio::test]
async fn p23_update_boot_guard_rolls_back_after_failed_boots() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, db_path, _token) =
        write_config(home.path(), "[update]\nenabled = false\n");
    let bin = copy_binary(home.path());
    let backup = home.path().join("previous-atomic-router");
    std::fs::write(&backup, b"#!/bin/sh\nprintf 'atomic-router 0.3.0\\n'\n").unwrap();
    std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o755)).unwrap();
    let updates = managed_dir.join("updates");
    std::fs::create_dir_all(&updates).unwrap();
    let state = json!({
        "schema": 1,
        "status": "applying",
        "pending": {
            "from_version": "0.3.0",
            "to_version": env!("CARGO_PKG_VERSION"),
            "boots": 2,
            "backup_path": backup.to_string_lossy(),
            "started_at": "2026-12-26T00:00:00.000Z",
        },
        "rolled_back": false,
    });
    std::fs::write(updates.join("state.json"), state.to_string()).unwrap();

    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &[]);
    let status = child.wait_exit(Duration::from_secs(20));
    assert_eq!(
        status.code(),
        Some(75),
        "status {status:?}; stderr:\n{}",
        child.stderr_lines()
    );
    assert_eq!(
        std::fs::read(&bin).expect("restored binary"),
        b"#!/bin/sh\nprintf 'atomic-router 0.3.0\\n'\n",
        "the previous binary is restored over the install path"
    );
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(updates.join("state.json")).unwrap())
            .unwrap();
    assert!(state["pending"].is_null(), "{state}");
    assert_eq!(state["rolled_back"], true, "{state}");
    assert_eq!(state["failed_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(state["status"], "error", "{state}");
    assert!(state["staged"].is_null(), "{state}");
    assert!(state["latest"].is_null(), "{state}");
    assert!(
        child.stderr_lines().contains("rolled back"),
        "stderr:\n{}",
        child.stderr_lines()
    );
    // L4 (tests): the boot guard runs before the database opens; the rollback boot must
    // not create or touch the database file.
    assert!(
        !db_path.exists(),
        "boot guard rollback exits before opening the database"
    );
}

#[tokio::test]
async fn p23_update_mark_ready_refreshes_default_plugins() {
    let _serial = SERIAL.lock().await;
    let _ = support::spawn_install_stub("p23");
    let base = support::base_url();
    let envs = [("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())];
    let home = tempfile::tempdir().expect("temp home");
    let update = "[update]\nenabled = false\ncheck_interval_s = 0\nupdate_plugins = true\n";
    let (config_path, managed_dir, _db, token_path) = write_config(home.path(), update);
    let bin = PathBuf::from(BIN);
    let source = "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_aimlapi.wasm";

    // Phase 1: install the default provider pinned to the old release tag (v0.3.0).
    let mut first = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (_data, _mcp, admin) = first.wait_ready();
    let token = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_string();
    let admin_base = format!("http://{admin}");
    let (status, plugin) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({ "source": source })),
    )
    .await;
    assert_eq!(status, 200, "{plugin}");
    assert_eq!(plugin["id"], source, "{plugin}");
    assert_eq!(plugin["version"], "v0.3.0", "{plugin}");
    let plugin_key = plugin["plugin_key"].as_str().unwrap().to_string();
    first.stop();

    // Phase 2: a pending update to the running version boots up, `mark_ready` clears it
    // and reinstalls the plugin from the new tag (the running version).
    let updates = managed_dir.join("updates");
    std::fs::create_dir_all(&updates).unwrap();
    let state = json!({
        "schema": 1,
        "status": "applying",
        "pending": {
            "from_version": "0.3.0",
            "to_version": env!("CARGO_PKG_VERSION"),
            "boots": 0,
            "backup_path": home.path().join("unused-backup").to_string_lossy(),
            "started_at": "2026-12-26T00:00:00.000Z",
        },
        "rolled_back": false,
    });
    std::fs::write(updates.join("state.json"), state.to_string()).unwrap();
    let mut second = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (_data, _mcp, admin) = second.wait_ready();
    let admin_base = format!("http://{admin}");
    // mark_ready runs after the serve futures are first polled (L6), so wait for refresh.
    let plugins = wait_plugin_version(
        &admin_base,
        &token,
        &plugin_key,
        &format!("v{}", env!("CARGO_PKG_VERSION")),
    )
    .await;
    let items = plugins["items"].as_array().expect("plugins items");
    assert_eq!(items.len(), 1, "{plugins}");
    let plugin = &items[0];
    assert_eq!(plugin["plugin_key"], plugin_key.as_str(), "{plugin}");
    assert_eq!(
        plugin["id"],
        format!(
            "github:aimlapi/atomic-router:v{}:atomic_router_provider_aimlapi.wasm",
            env!("CARGO_PKG_VERSION")
        ),
        "{plugin}"
    );
    let (status, info) =
        admin_request(&admin_base, &token, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["status"], "idle", "{info}");
    assert!(info["plugin_error"].is_null(), "{info}");
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(updates.join("state.json")).unwrap())
            .unwrap();
    assert!(state["pending"].is_null(), "{state}");
    assert!(state["plugin_error"].is_null(), "{state}");
    second.stop();
}

#[tokio::test]
async fn p23_foreground_with_xpc_service_name_zero_execs() {
    // M1: macOS launchd sets XPC_SERVICE_NAME=0 for non-XPC processes; that is foreground.
    let _serial = SERIAL.lock().await;
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, _managed_dir, _db, token_path) =
        write_config(home.path(), &update_section(""));
    let bin = copy_binary(home.path());
    let envs = [
        ("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str()),
        ("XPC_SERVICE_NAME", "0"),
    ];
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (_data, _mcp, admin) = child.wait_ready();
    let token = std::fs::read_to_string(&token_path)
        .expect("admin token")
        .trim()
        .to_string();
    let ack = check_and_apply(&format!("http://{admin}"), &token).await;
    assert_eq!(ack["restart"], "foreground", "{ack}");
    let status = child.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(0), "stderr:\n{}", child.stderr_lines());
    assert!(child.stdout_text().contains("atomic-router 9.9.9"));
}

#[tokio::test]
async fn p23_update_disabled_apply_conflict_and_restart_required_false() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, _db, token_path) =
        write_config(home.path(), "[update]\nenabled = false\n");
    let updates = managed_dir.join("updates");
    std::fs::create_dir_all(&updates).unwrap();
    let staged_path = updates.join("9.9.9").join("atomic-router");
    std::fs::create_dir_all(staged_path.parent().unwrap()).unwrap();
    std::fs::write(&staged_path, fixture_binary()).unwrap();
    let state = json!({
        "schema": 1,
        "status": "staged",
        "latest": {
            "version": "9.9.9",
            "tag": "v9.9.9",
            "release_url": "https://example.test/releases/tag/v9.9.9",
            "asset": support::update_asset(),
            "signature_verified": true,
        },
        "staged": {
            "version": "9.9.9",
            "tag": "v9.9.9",
            "path": staged_path.to_string_lossy(),
            "sha256": "aa".repeat(32),
            "size": 1,
            "signature_verified": true,
            "verified_at": "2026-12-26T00:00:00.000Z",
        },
    });
    std::fs::write(updates.join("state.json"), state.to_string()).unwrap();
    let bin = copy_binary(home.path());
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &[]);
    let (_data, _mcp, admin) = child.wait_ready();
    let token = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_string();
    let admin_base = format!("http://{admin}");
    let (status, info) =
        admin_request(&admin_base, &token, reqwest::Method::GET, "/update", None).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["enabled"], false, "{info}");
    assert_eq!(info["status"], "idle", "{info}");
    assert_eq!(info["restart_required"], false, "{info}");
    let (status, body) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/update/apply",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "conflict", "{body}");
    assert_eq!(
        body["error"]["details"]["reason"], "update_disabled",
        "{body}"
    );
    assert!(
        !updates.join("state.json").exists() || {
            let state: Value =
                serde_json::from_str(&std::fs::read_to_string(updates.join("state.json")).unwrap())
                    .unwrap();
            state["pending"].is_null()
        }
    );
    child.stop();
}

#[tokio::test]
async fn p23_sigterm_with_pending_update_is_an_update_restart() {
    // L3: SIGTERM in the apply->restart window with a pending update (to != current) must
    // exit 75 in service mode instead of clean exit 0.
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, _db, _token) =
        write_config(home.path(), "[update]\nenabled = false\n");
    let updates = managed_dir.join("updates");
    std::fs::create_dir_all(&updates).unwrap();
    let state = json!({
        "schema": 1,
        "status": "applying",
        "pending": {
            "from_version": env!("CARGO_PKG_VERSION"),
            "to_version": "9.9.9",
            "boots": 0,
            "backup_path": "/nonexistent/backup",
            "started_at": "2026-12-26T00:00:00.000Z",
        },
    });
    std::fs::write(updates.join("state.json"), state.to_string()).unwrap();
    let bin = copy_binary(home.path());
    let envs = [("XPC_SERVICE_NAME", "com.aimlapi.atomic-router.test")];
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (_data, _mcp, _admin) = child.wait_ready();
    let pid = child.child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let status = child.wait_exit(Duration::from_secs(10));
    assert_eq!(
        status.code(),
        Some(75),
        "status {status:?}; stderr:\n{}",
        child.stderr_lines()
    );
}

#[tokio::test]
async fn p23_sigterm_with_pending_update_foreground_execs_install_path() {
    // L3 foreground path: the replaced binary at the boot-time install path is execv'd.
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().expect("temp home");
    let (config_path, managed_dir, _db, _token) =
        write_config(home.path(), "[update]\nenabled = false\n");
    let updates = managed_dir.join("updates");
    std::fs::create_dir_all(&updates).unwrap();
    let state = json!({
        "schema": 1,
        "status": "applying",
        "pending": {
            "from_version": env!("CARGO_PKG_VERSION"),
            "to_version": "9.9.9",
            "boots": 0,
            "backup_path": "/nonexistent/backup",
            "started_at": "2026-12-26T00:00:00.000Z",
        },
    });
    std::fs::write(updates.join("state.json"), state.to_string()).unwrap();
    let bin = copy_binary(home.path());
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &[]);
    let (_data, _mcp, _admin) = child.wait_ready();
    // Atomically replace the install path with the fixture script that prints its version.
    let tmp = home.path().join("bin/atomic-router.new");
    std::fs::write(&tmp, fixture_binary()).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&tmp, &bin).unwrap();
    let pid = child.child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let status = child.wait_exit(Duration::from_secs(10));
    assert_eq!(status.code(), Some(0), "stderr:\n{}", child.stderr_lines());
    assert!(
        child.stdout_text().contains("atomic-router 9.9.9"),
        "stdout: {:?}",
        child.stdout_text()
    );
}

#[tokio::test]
async fn p23_restart_drain_waits_then_cuts_at_drain_timeout() {
    // M5: an in-flight stream holds the restart until drain_timeout_s, then the router
    // warns and restarts anyway (service mode exit 75).
    let _serial = SERIAL.lock().await;
    support::set_github_latest_tag(support::UPDATE_FIXTURE_TAG);
    let base = support::base_url();
    let home = tempfile::tempdir().expect("temp home");
    let update = format!(
        "[update]\nenabled = true\ncheck_interval_s = 0\nchannel = \"stable\"\nupdate_plugins = false\ndrain_timeout_s = 1\nminisign_pubkey = \"{}\"\n",
        support::TEST_UPDATE_PUBKEY.replace('\n', "\\n")
    );
    let (config_path, _managed_dir, _db, token_path) = write_config(home.path(), &update);
    let bin = copy_binary(home.path());
    let envs = [
        ("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str()),
        ("XPC_SERVICE_NAME", "com.aimlapi.atomic-router.test"),
    ];
    let mut child = Spawned::spawn(home.path(), &config_path, &bin, &envs);
    let (data, _mcp, admin) = child.wait_ready();
    let token = std::fs::read_to_string(&token_path)
        .unwrap()
        .trim()
        .to_string();
    let admin_base = format!("http://{admin}");
    // Install the test plugin with a long stream gap so the request stays in flight.
    let wasm_path = home.path().join("drain.wasm");
    std::fs::write(&wasm_path, support::test_plugin_wasm_bytes()).unwrap();
    let upstream = support::base("p23drain");
    let (status, plugin) = admin_request(
        &admin_base,
        &token,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({
            "source": wasm_path.to_string_lossy(),
            "settings": { "upstream_url": upstream },
        })),
    )
    .await;
    assert_eq!(status, 200, "{plugin}");
    let plugin_id = plugin["id"].as_str().unwrap().replace(':', "%3A");
    for (name, value) in [
        ("api_key", json!("k")),
        ("behavior", json!("stream_gap_10000")),
    ] {
        let (status, body) = admin_request(
            &admin_base,
            &token,
            reqwest::Method::PUT,
            &format!("/settings/{plugin_id}/{name}"),
            Some(json!({ "value": value })),
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }
    // Open the stream (headers arrive immediately).
    let mut stream = reqwest::Client::new()
        .post(format!("http://{data}/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": true,
        }))
        .send()
        .await
        .expect("stream");
    assert_eq!(stream.status().as_u16(), 200);
    let _first = stream.chunk().await.expect("chunk");
    // Apply while the stream is open.
    let ack = check_and_apply(&admin_base, &token).await;
    assert_eq!(ack["restart"], "service", "{ack}");
    let started = Instant::now();
    let status = child.wait_exit(Duration::from_secs(15));
    let elapsed = started.elapsed();
    assert_eq!(status.code(), Some(75), "stderr:\n{}", child.stderr_lines());
    assert!(
        elapsed < Duration::from_secs(5),
        "drain timeout cut the restart in {elapsed:?}"
    );
    assert!(
        child.stderr_lines().contains("drain deadline reached"),
        "stderr:\n{}",
        child.stderr_lines()
    );
    let _ = stream.chunk().await;
}
