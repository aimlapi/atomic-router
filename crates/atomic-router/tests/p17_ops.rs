//! P17 (D196–D199): bound-port discovery (`run.json` + `connect` + `service status`),
//! service robustness (labels, HOME, crash-loop status, failed-install restore), backup
//! self-heal (missing `module.wasm` re-fetch, list/GET status parity) and file permissions
//! (0700 dirs / 0600 files).

mod harness;
mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_atomic-router");

fn base_config(managed_dir: &Path, database_path: &Path, listen: &str) -> String {
    format!(
        "[listen]\n{listen}\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n",
        database_path.display(),
        managed_dir.display()
    )
}

fn write_config(home: &Path, listen: &str) -> (PathBuf, PathBuf, PathBuf) {
    let managed_dir = home.join("managed");
    let database_path = managed_dir.join("router.sqlite3");
    let config_path = home.join("config.toml");
    std::fs::write(
        &config_path,
        base_config(&managed_dir, &database_path, listen),
    )
    .expect("write config");
    (config_path, managed_dir, database_path)
}

fn parse_readiness(line: &str) -> Option<(String, String, String)> {
    let start = line.find("listening ")?;
    let rest = &line[start + "listening ".len()..];
    let mut data = None;
    let mut mcp = None;
    let mut admin = None;
    for token in rest.split_whitespace() {
        if let Some(value) = token.strip_prefix("data=") {
            data = Some(value.to_string());
        } else if let Some(value) = token.strip_prefix("mcp=") {
            mcp = Some(value.to_string());
        } else if let Some(value) = token.strip_prefix("admin=") {
            admin = Some(value.to_string());
        }
    }
    Some((data?, mcp?, admin?))
}

/// A router child on temp paths, killed on drop. Self-contained so tests can stop and
/// restart against the same HOME/config (backup-restore self-heal, stale run.json).
struct Router {
    child: Child,
    data: String,
    mcp: String,
    admin: String,
    token: String,
    stderr: Arc<Mutex<Vec<String>>>,
}

impl Router {
    fn spawn(
        home: &Path,
        config: &Path,
        managed_dir: &Path,
        envs: &[(&str, &str)],
        extra_args: &[&str],
    ) -> Self {
        let mut command = Command::new(BIN);
        command
            .arg("--config")
            .arg(config)
            .args(extra_args)
            .env("HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("spawn atomic-router");
        let stderr = child.stderr.take().expect("stderr piped");
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let shared = Arc::clone(&lines);
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                shared.lock().unwrap().push(line.clone());
                let _ = tx.send(line);
            }
        });
        let deadline = Instant::now() + harness::ready_timeout();
        let addresses = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for the readiness line; stderr:\n{}",
                lines.lock().unwrap().join("\n")
            );
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(line) => {
                    if let Some(addresses) = parse_readiness(&line) {
                        break addresses;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let status = child.try_wait().ok().flatten();
                    panic!(
                        "atomic-router exited before readiness ({status:?}); stderr:\n{}",
                        lines.lock().unwrap().join("\n")
                    );
                }
            }
        };
        let token = std::fs::read_to_string(managed_dir.join("admin.token"))
            .expect("admin.token exists after readiness")
            .trim()
            .to_string();
        let (data, mcp, admin) = addresses;
        Self {
            child,
            data,
            mcp,
            admin,
            token,
            stderr: lines,
        }
    }

    fn stderr_lines(&self) -> Vec<String> {
        self.stderr.lock().unwrap().clone()
    }

    /// Sends SIGTERM and waits for a clean exit (removes run.json via graceful shutdown).
    fn stop(&mut self) {
        let status = harness::terminate_child(&mut self.child, harness::ready_timeout());
        assert!(
            status.code().is_some(),
            "router did not exit cleanly on SIGTERM: {status:?}"
        );
    }

    /// Sends SIGTERM and waits for a clean exit (removes run.json via graceful shutdown).
    fn terminate(mut self) -> std::process::ExitStatus {
        let status = harness::terminate_child(&mut self.child, harness::ready_timeout());
        std::mem::forget(self);
        status
    }
}

impl Drop for Router {
    fn drop(&mut self) {
        harness::terminate_child(&mut self.child, Duration::from_secs(3));
    }
}

fn run_cli(home: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .stdin(Stdio::null())
        .output()
        .expect("run atomic-router")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Raw HTTP request helper (keeps tests on plain std I/O).
fn http_request(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("connect router");
    let body = body.unwrap_or("");
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(token) = token {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if !body.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    stream.write_all(request.as_bytes()).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    let status = response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let response_body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, response_body)
}

/// Calls one `tools/call` on the MCP plane (stateless Streamable HTTP) and returns the
/// tool result's text payload.
fn mcp_tool_call(mcp_addr: &str, name: &str, arguments: &str) -> String {
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments},"_meta":{{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{{}}}}}}}}"#
    );
    let mut stream = TcpStream::connect(mcp_addr).expect("connect mcp");
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {mcp_addr}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: {name}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .expect("write mcp request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("read mcp response");
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or_default();
    let json_text = body
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(body.trim());
    let response_json: serde_json::Value = serde_json::from_str(json_text)
        .unwrap_or_else(|error| panic!("MCP JSON ({error}): {body}"));
    assert_eq!(
        response_json["result"]["isError"], false,
        "MCP tool error: {response_json}"
    );
    response_json["result"]["content"][0]["text"]
        .as_str()
        .expect("MCP text payload")
        .to_string()
}

fn urlencode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .unwrap_or_else(|error| panic!("stat {}: {error}", path.display()))
        .permissions()
        .mode()
        & 0o777
}

fn read_run_json(managed_dir: &Path) -> serde_json::Value {
    let path = managed_dir.join("run.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).expect("run.json is JSON")
}

#[test]
fn p17_run_json_live_addresses_connect_and_clean_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let (config, managed, _db) = write_config(
        home.path(),
        "data = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"",
    );
    let router = Router::spawn(home.path(), &config, &managed, &[], &[]);
    let run = read_run_json(&managed);
    assert_eq!(run["pid"].as_u64(), Some(router.child.id() as u64), "{run}");
    assert!(
        run["started_at"]
            .as_str()
            .is_some_and(|value| value.ends_with('Z')),
        "{run}"
    );
    assert_eq!(run["data"], router.data.as_str(), "{run}");
    assert_eq!(run["mcp"], router.mcp.as_str(), "{run}");
    assert_eq!(run["admin"], router.admin.as_str(), "{run}");
    assert_eq!(run["version"], env!("CARGO_PKG_VERSION"), "{run}");
    #[cfg(unix)]
    assert_eq!(mode_of(&managed.join("run.json")), 0o600);

    // `connect` reads run.json / the live admin API: actual addresses, no false note.
    let output = run_cli(
        home.path(),
        &["--config", config.to_str().unwrap(), "connect"],
    );
    assert!(
        output.status.success(),
        "connect failed: {}",
        stderr_text(&output)
    );
    let out = stdout_text(&output);
    for needle in [
        format!("http://{}", router.data),
        format!("http://{}/mcp", router.mcp),
        format!("http://{}/api/v1/admin", router.admin),
        format!("http://{}/", router.admin),
        "Catalog:".to_string(),
    ] {
        assert!(out.contains(&needle), "connect missing {needle:?}:\n{out}");
    }
    assert!(!out.contains("not answering"), "{out}");
    assert!(!out.contains("configured addresses"), "{out}");
    assert!(!out.contains("is stale"), "{out}");

    // Clean shutdown (SIGTERM) removes run.json.
    let status = router.terminate();
    assert!(
        status.success(),
        "graceful shutdown exit status: {status:?}"
    );
    assert!(
        !managed.join("run.json").exists(),
        "run.json removed on clean shutdown"
    );
}

#[test]
fn p17_connect_reports_busy_port_fallback_and_listen_overrides() {
    // Busy data port: run.json carries the OS-assigned bound port and connect prints it.
    let occupied = TcpListener::bind("127.0.0.1:0").expect("occupy port");
    let busy = occupied.local_addr().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (config, managed, _db) = write_config(
        home.path(),
        &format!("data = \"{busy}\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\""),
    );
    let router = Router::spawn(home.path(), &config, &managed, &[], &[]);
    assert_ne!(router.data, busy.to_string());
    let run = read_run_json(&managed);
    assert_eq!(run["data"], router.data.as_str(), "{run}");
    let output = run_cli(
        home.path(),
        &["--config", config.to_str().unwrap(), "connect"],
    );
    assert!(output.status.success());
    let out = stdout_text(&output);
    assert!(
        out.contains(&format!("http://{}", router.data)),
        "connect must print the bound fallback port:\n{out}"
    );
    assert!(
        !out.contains(&format!("http://{busy}")),
        "connect must not print the busy configured address:\n{out}"
    );
    assert!(!out.contains("not answering"), "{out}");
    drop(router);

    // `--*-addr` overrides: run.json and connect follow the actual override-bound ports,
    // even when `connect` itself is given the same overrides.
    let occupied = TcpListener::bind("127.0.0.1:0").expect("occupy port");
    let busy = occupied.local_addr().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (config, managed, _db) = write_config(
        home.path(),
        &format!("data = \"{busy}\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\""),
    );
    let router = Router::spawn(
        home.path(),
        &config,
        &managed,
        &[],
        &[
            "--data-addr",
            "127.0.0.1:0",
            "--mcp-addr",
            "127.0.0.1:0",
            "--admin-addr",
            "127.0.0.1:0",
        ],
    );
    assert!(
        !router
            .stderr_lines()
            .iter()
            .any(|line| line.contains("fell back")),
        "override avoids the busy port:\n{}",
        router.stderr_lines().join("\n")
    );
    let run = read_run_json(&managed);
    assert_eq!(run["data"], router.data.as_str(), "{run}");
    let output = run_cli(
        home.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "--data-addr",
            "127.0.0.1:0",
            "--mcp-addr",
            "127.0.0.1:0",
            "--admin-addr",
            "127.0.0.1:0",
            "connect",
        ],
    );
    assert!(output.status.success());
    let out = stdout_text(&output);
    assert!(out.contains(&format!("http://{}", router.data)), "{out}");
    assert!(!out.contains(&format!("http://{busy}")), "{out}");
    assert!(!out.contains("not answering"), "{out}");
    drop(router);

    // No run.json: connect honours --*-addr overrides in the fallback output and names the
    // log/readiness line accurately.
    let home = tempfile::tempdir().unwrap();
    let (config, managed, _db) = write_config(
        home.path(),
        "data = \"127.0.0.1:39987\"\nmcp = \"127.0.0.1:39988\"\nadmin = \"127.0.0.1:39989\"",
    );
    let output = run_cli(
        home.path(),
        &[
            "--config",
            config.to_str().unwrap(),
            "--data-addr",
            "127.0.0.1:39991",
            "--mcp-addr",
            "127.0.0.1:39992",
            "--admin-addr",
            "127.0.0.1:39993",
            "connect",
        ],
    );
    assert!(output.status.success(), "{}", stderr_text(&output));
    let out = stdout_text(&output);
    assert!(out.contains("http://127.0.0.1:39991"), "{out}");
    assert!(out.contains("http://127.0.0.1:39992/mcp"), "{out}");
    assert!(out.contains("http://127.0.0.1:39993/api/v1/admin"), "{out}");
    assert!(out.contains("run.json"), "{out}");
    assert!(out.contains("readiness line"), "{out}");
    assert!(out.contains("Connect page"), "{out}");
    assert!(
        !out.contains("not answering on the configured admin listener"),
        "{out}"
    );

    // A stale run.json (dead pid + dead admin socket) falls back with a stale note.
    std::fs::write(
        managed.join("run.json"),
        r#"{"pid":4000000000,"started_at":"2026-12-25T00:00:00Z","data":"127.0.0.1:39987","mcp":"127.0.0.1:39988","admin":"127.0.0.1:39989","version":"0.3.0"}"#,
    )
    .unwrap();
    let output = run_cli(
        home.path(),
        &["--config", config.to_str().unwrap(), "connect"],
    );
    assert!(output.status.success());
    let out = stdout_text(&output);
    assert!(out.contains("http://127.0.0.1:39987"), "{out}");
    assert!(out.contains("is stale"), "stale note:\n{out}");
    assert!(out.contains("readiness line"), "{out}");
}

#[cfg(target_os = "macos")]
fn write_exec(path: &Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, contents).expect("write shim");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod shim");
}

/// A loopback listener that answers `GET /healthz` with 200 only while `state` exists
/// (simulating a live router process for service-status tests).
#[cfg(target_os = "macos")]
fn health_listener(state: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind health listener");
    let addr = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buffer = [0u8; 512];
            let _ = stream.read(&mut buffer);
            let response = if state.exists() {
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\n\r\n{\"status\":\"ok\"}"
            } else {
                "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n"
            };
            let _ = stream.write_all(response.as_bytes());
        }
    });
    addr
}

#[cfg(target_os = "macos")]
fn live_run_json(admin: &str) -> String {
    serde_json::json!({
        "pid": std::process::id(),
        "started_at": "2026-12-25T00:00:00Z",
        "data": "127.0.0.1:1",
        "mcp": "127.0.0.1:2",
        "admin": admin,
        "version": "0.3.0",
    })
    .to_string()
}

#[cfg(target_os = "macos")]
fn current_uid() -> String {
    let output = Command::new("id").arg("-u").output().expect("run id -u");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[cfg(target_os = "macos")]
fn run_service(
    home: &Path,
    path: &str,
    config: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Output {
    let mut command = Command::new(BIN);
    command
        .args(["--config", config.to_str().expect("config path")])
        .args(args)
        .env("HOME", home)
        .env("PATH", path)
        .stdin(Stdio::null());
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("run atomic-router service")
}

#[cfg(target_os = "macos")]
#[test]
fn p17_service_status_uses_run_json_warns_foreign_job_and_shows_crash_loop_log() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("launchctl.log");
    let state = home.path().join("launchctl.state");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"${{1:-}}\" in\n  print) if [ -f '{state}' ]; then printf 'path = %s\\n' \"$(cat '{state}')\"; exit 0; else exit 1; fi ;;\n  bootstrap) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  load) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  bootout|unload) rm -f '{state}'; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
        log = log.display(),
        state = state.display(),
    );
    write_exec(&shim.path().join("launchctl"), &script);
    let path = format!(
        "{}:{}",
        shim.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let config = home.path().join(".atomic-router/config.toml");
    let uid = current_uid();

    let out = run_service(home.path(), &path, &config, &["service", "install"], &[]);
    assert!(
        out.status.success(),
        "install failed: {}",
        stderr_text(&out)
    );
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let label = atomic_router::service::service_label(&config_abs);
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    assert!(plist.is_file(), "plist at {}", plist.display());
    let content = std::fs::read_to_string(&plist).unwrap();
    assert!(
        content.contains("<key>EnvironmentVariables</key>"),
        "{content}"
    );
    assert!(
        content.contains(&format!(
            "<key>HOME</key>\n    <string>{}</string>",
            home.path().display()
        )),
        "{content}"
    );
    assert!(content.contains("<key>PATH</key>"), "{content}");
    assert!(
        content.contains("<key>Umask</key>\n  <integer>63</integer>"),
        "{content}"
    );
    assert!(
        content.contains(&format!("<string>{label}</string>")),
        "{content}"
    );
    // Service logs are private (0700 dir, 0600 files).
    assert_eq!(mode_of(&home.path().join(".atomic-router/logs")), 0o700);
    assert_eq!(
        mode_of(
            &home
                .path()
                .join(".atomic-router/logs/atomic-router.err.log")
        ),
        0o600
    );

    // Crash loop: the job is loaded but no live run.json/healthz → running: no, log tail.
    let err_log = home
        .path()
        .join(".atomic-router/logs/atomic-router.err.log");
    std::fs::write(
        &err_log,
        "error: config key `listen.data`: port must be 0..=65535, got \"127.0.0.1:99999\"\n",
    )
    .unwrap();
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    assert!(status.status.success());
    let out = stdout_text(&status);
    assert!(out.contains("installed: yes"), "{out}");
    assert!(out.contains("loaded: yes"), "{out}");
    assert!(out.contains("running: no"), "{out}");
    assert!(out.contains("crash-looping"), "{out}");
    assert!(out.contains("last log lines:"), "{out}");
    assert!(out.contains("port must be 0..=65535"), "{out}");
    assert!(out.contains(&err_log.display().to_string()), "{out}");

    // The loaded job points to another install's plist → warning.
    let foreign = home.path().join("other-install.plist");
    std::fs::write(&state, foreign.display().to_string()).unwrap();
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    let out = stdout_text(&status);
    assert!(out.contains("not this install's unit"), "{out}");
    assert!(out.contains(&foreign.display().to_string()), "{out}");

    // A live run.json (pid alive + /healthz 200) reports running: yes with addresses; the
    // simulated health endpoint follows the launchctl loaded state.
    let admin = health_listener(state.clone());
    std::fs::write(
        home.path().join(".atomic-router/run.json"),
        live_run_json(&admin),
    )
    .unwrap();
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    let out = stdout_text(&status);
    assert!(out.contains("running: yes"), "{out}");
    assert!(out.contains(&format!("admin={admin}")), "{out}");
    assert!(out.contains("admin_ui: http://"), "{out}");
    assert!(!out.contains("crash-looping"), "{out}");

    // Stop: the shim bootout removes the loaded state, the probe fails → running: no.
    let stop = run_service(home.path(), &path, &config, &["service", "stop"], &[]);
    assert!(stop.status.success(), "{}", stderr_text(&stop));
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    let out = stdout_text(&status);
    assert!(out.contains("installed: yes"), "{out}");
    assert!(out.contains("loaded: no"), "{out}");
    assert!(out.contains("running: no"), "{out}");

    // Uninstall removes our label's plist.
    let uninstall = run_service(home.path(), &path, &config, &["service", "uninstall"], &[]);
    assert!(uninstall.status.success(), "{}", stderr_text(&uninstall));
    assert!(!plist.exists());
    let calls = std::fs::read_to_string(&log).expect("launchctl log");
    assert!(
        calls.contains(&format!("bootstrap gui/{uid} {}", plist.display())),
        "{calls}"
    );
    assert!(
        calls.contains(&format!("kickstart -k gui/{uid}/{label}")),
        "{calls}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn p17_service_status_and_install_tolerate_an_invalid_config() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("launchctl.log");
    let state = home.path().join("launchctl.state");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"${{1:-}}\" in\n  print) if [ -f '{state}' ]; then printf 'path = %s\\n' \"$(cat '{state}')\"; exit 0; else exit 1; fi ;;\n  bootstrap) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  load) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  bootout|unload) rm -f '{state}'; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
        log = log.display(),
        state = state.display(),
    );
    write_exec(&shim.path().join("launchctl"), &script);
    let path = format!(
        "{}:{}",
        shim.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let managed = home.path().join(".atomic-router");
    let config = managed.join("config.toml");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(&config, "[listen]\ndata = \"not-an-address\"\n").unwrap();

    // D242: status warns about the config error and still reports installed/loaded/running
    // + the log tail, using the default `$HOME/.atomic-router` managed dir.
    let err_log = managed.join("logs/atomic-router.err.log");
    std::fs::create_dir_all(managed.join("logs")).unwrap();
    std::fs::write(
        &err_log,
        "error: config key `listen.data`: must be host:port, got \"not-an-address\"\n",
    )
    .unwrap();
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    assert!(status.status.success(), "{}", stderr_text(&status));
    let out = stdout_text(&status);
    let err = stderr_text(&status);
    assert!(err.contains("warning: config error"), "{err}");
    assert!(err.contains("must be host:port"), "{err}");
    assert!(err.contains(&managed.display().to_string()), "{err}");
    assert!(out.contains("installed: no"), "{out}");
    assert!(out.contains("loaded: no"), "{out}");
    assert!(out.contains("running: no"), "{out}");
    assert!(
        out.contains(&managed.join("logs").display().to_string()),
        "{out}"
    );

    // install with the same invalid config still writes the unit (warns, exits 0), so the
    // service can start and report the config error in its log.
    let install = run_service(home.path(), &path, &config, &["service", "install"], &[]);
    assert!(install.status.success(), "{}", stderr_text(&install));
    let err = stderr_text(&install);
    assert!(err.contains("warning: config error"), "{err}");
    assert!(err.contains("must be host:port"), "{err}");
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let label = atomic_router::service::service_label(&config_abs);
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    assert!(plist.is_file(), "plist at {}", plist.display());

    // With the job loaded but not answering, status reports the crash-loop note and tail.
    let status = run_service(home.path(), &path, &config, &["service", "status"], &[]);
    assert!(status.status.success(), "{}", stderr_text(&status));
    let out = stdout_text(&status);
    assert!(out.contains("installed: yes"), "{out}");
    assert!(out.contains("loaded: yes"), "{out}");
    assert!(out.contains("running: no"), "{out}");
    assert!(out.contains("crash-looping"), "{out}");
    assert!(out.contains("last log lines:"), "{out}");
    assert!(out.contains("must be host:port"), "{out}");
}

#[cfg(target_os = "macos")]
#[test]
fn p17_macos_install_failure_restores_previous_service_and_returns_nonzero() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("launchctl.log");
    let state = home.path().join("launchctl.state");
    let kicks = home.path().join("kick.starts");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"${{1:-}}\" in\n  print) if [ -f '{state}' ]; then printf 'path = %s\\n' \"$(cat '{state}')\"; exit 0; else exit 1; fi ;;\n  bootstrap|load) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  bootout|unload) rm -f '{state}'; exit 0 ;;\n  kickstart) if [ \"${{FAKE_KICKSTART_FAIL_UNTIL:-}}\" != \"\" ]; then n=0; [ -f '{kicks}' ] && n=$(cat '{kicks}'); n=$((n + 1)); printf '%s' \"$n\" > '{kicks}'; if [ \"$n\" -le \"${{FAKE_KICKSTART_FAIL_UNTIL}}\" ]; then printf 'kickstart failed\\n' >&2; exit 113; fi; fi; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
        log = log.display(),
        state = state.display(),
        kicks = kicks.display(),
    );
    write_exec(&shim.path().join("launchctl"), &script);
    let path = format!(
        "{}:{}",
        shim.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let config = home.path().join(".atomic-router/config.toml");

    let first = run_service(home.path(), &path, &config, &["service", "install"], &[]);
    assert!(
        first.status.success(),
        "first install: {}",
        stderr_text(&first)
    );
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let label = atomic_router::service::service_label(&config_abs);
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    let original = std::fs::read(&plist).expect("read plist");
    assert!(state.is_file(), "job loaded after first install");

    // Reinstall where every kickstart attempt fails: install returns nonzero, restores
    // the previous plist and boots it again (the 6th kickstart succeeds).
    let failed = run_service(
        home.path(),
        &path,
        &config,
        &["service", "install"],
        &[("FAKE_KICKSTART_FAIL_UNTIL", "5")],
    );
    assert!(
        !failed.status.success(),
        "failed reinstall must exit nonzero: {}",
        stdout_text(&failed)
    );
    let err = stderr_text(&failed);
    assert!(err.contains("service install failed"), "{err}");
    assert!(err.contains("restored the previous service state"), "{err}");
    assert_eq!(
        std::fs::read(&plist).expect("plist restored"),
        original,
        "previous plist is restored"
    );
    assert!(state.is_file(), "previous job is loaded again");
    let kick_count: u32 = std::fs::read_to_string(&kicks).unwrap().parse().unwrap();
    assert_eq!(kick_count, 6, "5 failed attempts + 1 restored kickstart");
}

#[cfg(target_os = "macos")]
#[test]
fn p17_macos_install_migrates_and_restores_legacy_label() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("launchctl.log");
    let states = home.path().join("launchctl.states");
    std::fs::create_dir_all(&states).unwrap();
    let kicks = home.path().join("kick.starts");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"${{1:-}}\" in\n  print) label=\"${{2##*/}}\"; if [ -f '{states}/'\"$label\" ]; then printf 'path = %s\\n' \"$(cat '{states}/'\"$label\")\" ; exit 0; else exit 1; fi ;;\n  bootstrap) label=\"${{3##*/}}\"; label=\"${{label%.plist}}\"; printf '%s' \"$3\" > '{states}/'\"$label\"; exit 0 ;;\n  load) label=\"${{3##*/}}\"; label=\"${{label%.plist}}\"; printf '%s' \"$3\" > '{states}/'\"$label\"; exit 0 ;;\n  bootout) label=\"${{2##*/}}\"; rm -f '{states}/'\"$label\"; exit 0 ;;\n  unload) label=\"${{3##*/}}\"; label=\"${{label%.plist}}\"; rm -f '{states}/'\"$label\"; exit 0 ;;\n  kickstart) if [ \"${{FAKE_KICKSTART_FAIL_UNTIL:-}}\" != \"\" ]; then n=0; [ -f '{kicks}' ] && n=$(cat '{kicks}'); n=$((n + 1)); printf '%s' \"$n\" > '{kicks}'; if [ \"$n\" -le \"${{FAKE_KICKSTART_FAIL_UNTIL}}\" ]; then printf 'kickstart failed\\n' >&2; exit 113; fi; fi; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
        log = log.display(),
        states = states.display(),
        kicks = kicks.display(),
    );
    write_exec(&shim.path().join("launchctl"), &script);
    let path = format!(
        "{}:{}",
        shim.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let config = home.path().join(".atomic-router/config.toml");
    let legacy_label = "com.aimlapi.atomic-router";
    let legacy_plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{legacy_label}.plist"));
    std::fs::create_dir_all(legacy_plist.parent().unwrap()).unwrap();
    std::fs::write(&legacy_plist, "<plist>old legacy unit</plist>").unwrap();
    std::fs::write(
        states.join(legacy_label),
        legacy_plist.display().to_string(),
    )
    .unwrap();

    // Install boots the legacy fixed-label job out, removes its plist and starts the new
    // per-config label.
    let out = run_service(home.path(), &path, &config, &["service", "install"], &[]);
    assert!(
        out.status.success(),
        "install failed: {}",
        stderr_text(&out)
    );
    let stdout = stdout_text(&out);
    assert!(stdout.contains("migrated legacy launchd unit"), "{stdout}");
    assert!(!legacy_plist.exists(), "legacy plist removed");
    assert!(!states.join(legacy_label).exists(), "legacy job unloaded");
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let label = atomic_router::service::service_label(&config_abs);
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    assert!(plist.is_file());
    assert!(states.join(&label).exists(), "new label loaded");
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.contains(&format!("bootout gui/{}/{legacy_label}", current_uid())),
        "{calls}"
    );

    // A failed reinstall restores both the new plist and the legacy job it migrated.
    std::fs::write(&legacy_plist, "<plist>old legacy unit</plist>").unwrap();
    std::fs::write(
        states.join(legacy_label),
        legacy_plist.display().to_string(),
    )
    .unwrap();
    let failed = run_service(
        home.path(),
        &path,
        &config,
        &["service", "install"],
        &[("FAKE_KICKSTART_FAIL_UNTIL", "5")],
    );
    assert!(!failed.status.success());
    let err = stderr_text(&failed);
    assert!(err.contains("restored the previous service state"), "{err}");
    assert_eq!(
        std::fs::read_to_string(&legacy_plist).unwrap(),
        "<plist>old legacy unit</plist>",
        "legacy plist restored"
    );
    assert!(
        states.join(legacy_label).exists(),
        "legacy job loaded again"
    );
    assert!(states.join(&label).exists(), "new label loaded again");
}

#[test]
fn p17_missing_module_self_heals_from_recorded_source() {
    let base = support::base_url();
    let home = tempfile::tempdir().unwrap();
    let (config, managed, db) = write_config(
        home.path(),
        "data = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"",
    );
    let mut router = Router::spawn(
        home.path(),
        &config,
        &managed,
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &base)],
        &[],
    );
    let source = "github:org/repo:v1:test-plugin.wasm";
    let (status, body) = http_request(
        &router.admin,
        "POST",
        "/api/v1/admin/plugins",
        Some(&router.token),
        Some(
            &serde_json::json!({
                "source": source,
                "settings": { "upstream_url": support::base("p17heal") },
            })
            .to_string(),
        ),
    );
    assert_eq!(status, 200, "install failed: {body}");
    let installed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(installed["status"], "active", "{installed}");
    let slug = installed["slug"].as_str().expect("slug").to_string();
    let id = installed["id"].as_str().expect("id").to_string();
    let module = managed.join("plugins").join(&slug).join("module.wasm");
    assert!(module.is_file());
    router.stop();

    // Simulate a restore without plugins/: drop the module and the plugin data dir.
    std::fs::remove_dir_all(managed.join("plugins")).unwrap();
    assert!(!module.exists());

    let router = Router::spawn(
        home.path(),
        &config,
        &managed,
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &base)],
        &[],
    );
    let lines = router.stderr_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("boot restored missing plugin module")),
        "expected self-heal log:\n{}",
        lines.join("\n")
    );
    let (status, body) = http_request(
        &router.admin,
        "GET",
        &format!("/api/v1/admin/plugins/{}", urlencode(&id)),
        Some(&router.token),
        None,
    );
    assert_eq!(status, 200, "{body}");
    let detail: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(detail["plugin"]["status"], "active", "{detail}");
    assert!(module.is_file(), "module restored on disk");
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&module), 0o600);
        assert_eq!(mode_of(&managed.join("plugins").join(&slug)), 0o700);
        assert_eq!(
            mode_of(&managed.join("plugins").join(&slug).join("data")),
            0o700
        );
    }
    // The restored plugin is usable.
    let (status, _) = http_request(&router.data, "GET", "/v1/models", None, None);
    assert_eq!(status, 200);
    drop(db);
}

#[test]
fn p17_missing_module_failed_refetch_marks_error_and_list_get_parity() {
    let base = support::base_url();
    let home = tempfile::tempdir().unwrap();
    let (config, managed, _db) = write_config(
        home.path(),
        "data = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"",
    );
    let mut router = Router::spawn(
        home.path(),
        &config,
        &managed,
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", &base)],
        &[],
    );
    let (status, body) = http_request(
        &router.admin,
        "POST",
        "/api/v1/admin/plugins",
        Some(&router.token),
        Some(
            &serde_json::json!({
                "source": "github:org/repo:v1:test-plugin.wasm",
                "settings": { "upstream_url": support::base("p17fail") },
            })
            .to_string(),
        ),
    );
    assert_eq!(status, 200, "{body}");
    let installed: serde_json::Value = serde_json::from_str(&body).unwrap();
    let slug = installed["slug"].as_str().unwrap().to_string();
    let id = installed["id"].as_str().unwrap().to_string();
    router.stop();

    // Delete the module; next boot cannot reach the record's GitHub base URL.
    std::fs::remove_file(managed.join("plugins").join(&slug).join("module.wasm")).unwrap();
    let router = Router::spawn(
        home.path(),
        &config,
        &managed,
        &[("ATOMIC_ROUTER_GITHUB_BASE_URL", "http://127.0.0.1:9")],
        &[],
    );
    let lines = router.stderr_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("WARN") && line.contains("marked plugin error")),
        "expected a WARN about the failed self-heal:\n{}",
        lines.join("\n")
    );
    let (status, list_body) = http_request(
        &router.admin,
        "GET",
        "/api/v1/admin/plugins",
        Some(&router.token),
        None,
    );
    assert_eq!(status, 200, "{list_body}");
    let list: serde_json::Value = serde_json::from_str(&list_body).unwrap();
    let item = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id.as_str())
        .expect("plugin listed");
    let (status, single_body) = http_request(
        &router.admin,
        "GET",
        &format!("/api/v1/admin/plugins/{}", urlencode(&id)),
        Some(&router.token),
        None,
    );
    assert_eq!(status, 200, "{single_body}");
    let single: serde_json::Value = serde_json::from_str(&single_body).unwrap();
    assert_eq!(item["status"], "error", "{item}");
    assert_eq!(
        item["status"], single["plugin"]["status"],
        "list/GET status parity"
    );
    assert_eq!(
        item["status_error"], single["plugin"]["status_error"],
        "list/GET status_error parity"
    );
    let message = item["status_error"].as_str().unwrap_or_default();
    assert!(
        message.contains("reinstalling from github:org/repo:v1:test-plugin.wasm failed"),
        "{message}"
    );
    assert_ne!(item["status"], "active");
    // Over MCP too: admin_plugins_list reports the same error state.
    let payload = mcp_tool_call(&router.mcp, "admin_plugins_list", "{}");
    let mcp_list: serde_json::Value = serde_json::from_str(&payload).expect("MCP list JSON");
    let mcp_item = mcp_list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id.as_str())
        .expect("plugin listed over MCP");
    assert_eq!(mcp_item["status"], "error", "{mcp_item}");
    assert_eq!(mcp_item["status_error"], item["status_error"], "{mcp_item}");
}

#[test]
fn p17_permissions_tightened_to_0700_and_0600() {
    #[cfg(unix)]
    {
        let home = tempfile::tempdir().unwrap();
        let managed = home.path().join("managed");
        let db = managed.join("router.sqlite3");
        let config = home.path().join("config.toml");
        std::fs::write(
            &config,
            base_config(
                &managed,
                &db,
                "data = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"",
            ),
        )
        .unwrap();
        let plugin_dir = managed.join("plugins/github_example__plugin.wasm");
        let data_dir = plugin_dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(plugin_dir.join("module.wasm"), b"wasm").unwrap();
        std::fs::write(data_dir.join("profile.json"), b"{\"name\":\"x\"}").unwrap();
        std::fs::write(data_dir.join("resume.md"), b"resume").unwrap();
        std::fs::create_dir_all(managed.join("logs")).unwrap();
        std::fs::write(managed.join("logs/atomic-router.err.log"), b"log").unwrap();
        std::fs::write(managed.join("admin.token"), "a".repeat(64)).unwrap();
        std::fs::create_dir_all(managed.join("models")).unwrap();
        // Widen everything as an older install would have left it.
        set_mode(&managed, 0o755);
        set_mode(&managed.join("plugins"), 0o755);
        set_mode(&plugin_dir, 0o755);
        set_mode(&data_dir, 0o755);
        set_mode(&managed.join("models"), 0o755);
        set_mode(&managed.join("logs"), 0o755);
        set_mode(&config, 0o644);
        set_mode(&managed.join("admin.token"), 0o644);
        set_mode(&plugin_dir.join("module.wasm"), 0o644);
        set_mode(&data_dir.join("profile.json"), 0o644);
        set_mode(&data_dir.join("resume.md"), 0o644);
        set_mode(&managed.join("logs/atomic-router.err.log"), 0o644);
        // Pre-create a world-readable database file.
        std::fs::write(&db, b"").unwrap();
        set_mode(&db, 0o644);

        let router = Router::spawn(home.path(), &config, &managed, &[], &[]);
        for (path, expected) in [
            (managed.clone(), 0o700),
            (managed.join("plugins"), 0o700),
            (managed.join("models"), 0o700),
            (managed.join("logs"), 0o700),
            (plugin_dir.clone(), 0o700),
            (data_dir.clone(), 0o700),
            (config.clone(), 0o600),
            (managed.join("admin.token"), 0o600),
            (db.clone(), 0o600),
            (managed.join("run.json"), 0o600),
            (plugin_dir.join("module.wasm"), 0o600),
            (data_dir.join("profile.json"), 0o600),
            (data_dir.join("resume.md"), 0o600),
            (managed.join("logs/atomic-router.err.log"), 0o600),
        ] {
            assert_eq!(
                mode_of(&path),
                expected,
                "{} should be {:o}",
                path.display(),
                expected
            );
        }

        // Installing a plugin creates 0700 dirs and a 0600 module.
        let wasm = home.path().join("test-plugin.wasm");
        std::fs::write(&wasm, support::test_plugin_wasm_bytes()).unwrap();
        let (status, body) = http_request(
            &router.admin,
            "POST",
            "/api/v1/admin/plugins",
            Some(&router.token),
            Some(
                &serde_json::json!({
                    "source": wasm.to_string_lossy(),
                    "settings": { "upstream_url": support::base("perms") },
                })
                .to_string(),
            ),
        );
        assert_eq!(status, 200, "{body}");
        let installed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let slug = installed["slug"].as_str().unwrap();
        let plugin_dir = managed.join("plugins").join(slug);
        assert_eq!(mode_of(&managed.join("plugins")), 0o700);
        assert_eq!(mode_of(&plugin_dir), 0o700);
        assert_eq!(mode_of(&plugin_dir.join("data")), 0o700);
        assert_eq!(mode_of(&plugin_dir.join("module.wasm")), 0o600);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}
