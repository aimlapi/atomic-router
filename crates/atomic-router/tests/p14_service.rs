//! P14 (D180–D183): CLI listener overrides and busy-port fallback, `--help` documentation,
//! service mode unit generation and the `service` subcommands (with launchctl/systemctl
//! shims on PATH so no real login service is ever touched).

mod harness;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atomic_router::service::{
    launch_agent_plist, service_label, systemd_unit, systemd_unit_name, systemd_unit_path,
};
use atomic_router_config::schema::DEFAULT_CONFIG;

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

/// A running router child, killed on drop.
struct Running {
    child: Child,
    data: String,
    mcp: String,
    admin: String,
    stderr_lines: Arc<Mutex<Vec<String>>>,
}

impl Running {
    fn stderr_lines(&self) -> Vec<String> {
        self.stderr_lines.lock().unwrap().clone()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        harness::terminate_child(&mut self.child, Duration::from_secs(3));
    }
}

fn spawn_router(home: &Path, args: &[&str]) -> Running {
    let mut child = Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn atomic-router");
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
    let (data, mcp, admin) = addresses;
    Running {
        child,
        data,
        mcp,
        admin,
        stderr_lines: lines,
    }
}

fn http_get(addr: &str, path: &str) -> String {
    let mut stream = std::net::TcpStream::connect(addr).expect("connect listener");
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    response
}

fn assert_nonzero_port(addr: &str) -> SocketAddr {
    let parsed: SocketAddr = addr.parse().expect("readiness address is ip:port");
    assert_ne!(parsed.port(), 0, "port 0 resolves to the OS-assigned port");
    parsed
}

/// A loopback listener answering `GET /healthz` with 200 only while `state` exists, used
/// to simulate a live router for `service status` (run.json + /healthz probe, D196).
fn health_listener(state: PathBuf) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind health listener");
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

fn write_live_run_json(managed_dir: &Path, admin: &str) {
    std::fs::create_dir_all(managed_dir).expect("managed dir");
    std::fs::write(
        managed_dir.join("run.json"),
        serde_json::json!({
            "pid": std::process::id(),
            "started_at": "2026-12-25T00:00:00Z",
            "data": "127.0.0.1:1",
            "mcp": "127.0.0.1:2",
            "admin": admin,
            "version": "0.3.1",
        })
        .to_string(),
    )
    .expect("write run.json");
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

#[test]
fn p14_boot_busy_port_falls_back_and_admin_is_reachable() {
    // Hold a loopback port so `listen.data` cannot bind it.
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").expect("occupy port");
    let busy = occupied.local_addr().expect("busy addr");
    assert!(busy.ip().is_loopback());
    let home = tempfile::tempdir().expect("temp home");
    let (config, _managed, _db) = write_config(
        home.path(),
        &format!("data = \"{busy}\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\""),
    );

    let running = spawn_router(
        home.path(),
        &["--config", config.to_str().expect("config path")],
    );
    let data = assert_nonzero_port(&running.data);
    assert_eq!(
        data.ip(),
        IpAddr::from([127, 0, 0, 1]),
        "same host as configured"
    );
    assert_ne!(data.port(), busy.port(), "bound another port");
    assert_ne!(running.data, busy.to_string());
    assert_nonzero_port(&running.mcp);
    assert_nonzero_port(&running.admin);

    // The fallback is a WARN naming the configured address and the actual bound port.
    let lines = running.stderr_lines();
    let warn = lines
        .iter()
        .find(|line| line.contains("WARN") && line.contains("OS-assigned"))
        .unwrap_or_else(|| panic!("no fallback WARN line:\n{}", lines.join("\n")));
    assert!(warn.contains(&busy.to_string()), "{warn}");
    assert!(warn.contains(&data.to_string()), "{warn}");
    assert!(warn.contains("data"), "{warn}");

    // The admin listener is reachable on its actual (published) address.
    let response = http_get(&running.admin, "/healthz");
    assert!(response.contains("200 OK"), "{response}");
    assert!(response.contains(r#"{"status":"ok"}"#), "{response}");

    // The data listener also answers on its actual address.
    let response = http_get(&running.data, "/nope");
    assert!(response.contains("404"), "{response}");
}

#[test]
fn p14_data_addr_override_zero_works_and_avoids_fallback() {
    // The config names an occupied data port; --data-addr replaces it before binding.
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").expect("occupy port");
    let busy = occupied.local_addr().expect("busy addr");
    let home = tempfile::tempdir().expect("temp home");
    let (config, _managed, _db) = write_config(
        home.path(),
        &format!("data = \"{busy}\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\""),
    );

    let running = spawn_router(
        home.path(),
        &[
            "--config",
            config.to_str().expect("config path"),
            "--data-addr",
            "127.0.0.1:0",
            "--mcp-addr",
            "127.0.0.1:0",
            "--admin-addr",
            "127.0.0.1:0",
        ],
    );
    assert_nonzero_port(&running.data);
    assert_nonzero_port(&running.mcp);
    assert_nonzero_port(&running.admin);
    let lines = running.stderr_lines();
    assert!(
        !lines.iter().any(|line| line.contains("fell back")),
        "override bypasses the busy port:\n{}",
        lines.join("\n")
    );
    let response = http_get(&running.admin, "/healthz");
    assert!(response.contains("200 OK"), "{response}");
}

#[test]
fn p14_cli_addr_overrides_are_validated_like_config() {
    let home = tempfile::tempdir().expect("temp home");
    let (config, _managed, _db) = write_config(
        home.path(),
        "data = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"",
    );
    let config_arg = config.to_str().expect("config path");

    let bad = Command::new(BIN)
        .args(["--config", config_arg, "--data-addr", "nope"])
        .env("HOME", home.path())
        .output()
        .expect("run atomic-router");
    assert!(!bad.status.success(), "bad --data-addr exits non-zero");
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(err.contains("--data-addr"), "{err}");
    assert!(err.contains("host:port"), "{err}");

    let duplicate = Command::new(BIN)
        .args([
            "--config",
            config_arg,
            "--data-addr",
            "127.0.0.1:9123",
            "--mcp-addr",
            "127.0.0.1:9123",
        ])
        .env("HOME", home.path())
        .output()
        .expect("run atomic-router");
    assert!(
        !duplicate.status.success(),
        "duplicate override exits non-zero"
    );
    let err = String::from_utf8_lossy(&duplicate.stderr);
    assert!(err.contains("--mcp-addr"), "{err}");
    assert!(err.contains("duplicates"), "{err}");

    let bad_mcp = Command::new(BIN)
        .args(["--config", config_arg, "--mcp-addr", "127.0.0.1:99999"])
        .env("HOME", home.path())
        .output()
        .expect("run atomic-router");
    assert!(!bad_mcp.status.success());
    let err = String::from_utf8_lossy(&bad_mcp.stderr);
    assert!(err.contains("--mcp-addr"), "{err}");
}

#[test]
fn p14_launch_agent_plist_contents() {
    let config = Path::new("/Users/u/.atomic-router/config.toml");
    let label = service_label(config);
    assert_eq!(
        label.len(),
        "com.aimlapi.atomic-router.".len() + 8,
        "{label}"
    );
    assert!(label.starts_with("com.aimlapi.atomic-router."), "{label}");
    let plist = launch_agent_plist(
        Path::new("/opt/atomic-router/atomic-router"),
        config,
        Path::new("/Users/u"),
        Path::new("/Users/u/.atomic-router/logs/atomic-router.out.log"),
        Path::new("/Users/u/.atomic-router/logs/atomic-router.err.log"),
    );
    assert!(plist.contains("<key>Label</key>"), "{plist}");
    assert!(
        plist.contains(&format!("<string>{label}</string>")),
        "{plist}"
    );
    assert!(plist.contains("<key>ProgramArguments</key>"), "{plist}");
    assert!(
        plist.contains("<string>/opt/atomic-router/atomic-router</string>"),
        "{plist}"
    );
    assert!(plist.contains("<string>--config</string>"), "{plist}");
    assert!(
        plist.contains("<string>/Users/u/.atomic-router/config.toml</string>"),
        "{plist}"
    );
    assert!(plist.contains("<key>EnvironmentVariables</key>"), "{plist}");
    assert!(
        plist.contains("<key>HOME</key>\n    <string>/Users/u</string>"),
        "{plist}"
    );
    assert!(
        plist.contains("<key>PATH</key>\n    <string>/usr/bin:/bin:/usr/sbin:/sbin</string>"),
        "{plist}"
    );
    assert!(
        plist.contains("<key>Umask</key>\n  <integer>63</integer>"),
        "{plist}"
    );
    assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>"), "{plist}");
    assert!(plist.contains("<key>KeepAlive</key>\n  <true/>"), "{plist}");
    assert!(plist.contains("<key>StandardOutPath</key>"), "{plist}");
    assert!(
        plist.contains("<string>/Users/u/.atomic-router/logs/atomic-router.out.log</string>"),
        "{plist}"
    );
    assert!(plist.contains("<key>StandardErrorPath</key>"), "{plist}");
    assert!(
        plist.contains("<string>/Users/u/.atomic-router/logs/atomic-router.err.log</string>"),
        "{plist}"
    );

    // A different config path gets a different label and plist.
    let other = launch_agent_plist(
        Path::new("/opt/atomic-router/atomic-router"),
        Path::new("/Users/u/other/config.toml"),
        Path::new("/Users/u"),
        Path::new("/tmp/out.log"),
        Path::new("/tmp/err.log"),
    );
    assert!(other.contains(&format!(
        "<string>{}</string>",
        service_label(Path::new("/Users/u/other/config.toml"))
    )));
    assert_ne!(
        service_label(Path::new("/Users/u/other/config.toml")),
        label
    );

    let escaped = launch_agent_plist(
        Path::new("/opt/a&b/<router>"),
        Path::new("/Users/u/cfg.toml"),
        Path::new("/Users/a&b"),
        Path::new("/tmp/out.log"),
        Path::new("/tmp/err.log"),
    );
    assert!(
        escaped.contains("<string>/opt/a&amp;b/&lt;router&gt;</string>"),
        "{escaped}"
    );
    assert!(
        escaped.contains("<string>/Users/a&amp;b</string>"),
        "{escaped}"
    );
    // The plist must parse as XML (well-formed enough for launchd).
    assert_eq!(escaped.matches("<dict>").count(), 2);
    assert_eq!(escaped.matches("</dict>").count(), 2);
}

#[test]
fn p14_systemd_unit_contents() {
    let unit = systemd_unit(
        Path::new("/opt/atomic-router/atomic-router"),
        Path::new("/home/u/.atomic-router/config.toml"),
        Path::new("/home/u"),
        Path::new("/home/u/.atomic-router/logs/atomic-router.log"),
    );
    assert!(unit.contains("[Unit]"), "{unit}");
    assert!(unit.contains("[Service]"), "{unit}");
    assert!(unit.contains("[Install]"), "{unit}");
    assert!(
        unit.contains(
            "ExecStart=/opt/atomic-router/atomic-router --config /home/u/.atomic-router/config.toml"
        ),
        "{unit}"
    );
    assert!(unit.contains("Restart=on-failure"), "{unit}");
    assert!(unit.contains("UMask=0077"), "{unit}");
    assert!(unit.contains("Environment=HOME=/home/u"), "{unit}");
    assert!(
        unit.contains("Environment=PATH=/usr/bin:/bin:/usr/sbin:/sbin"),
        "{unit}"
    );
    assert!(unit.contains("WantedBy=default.target"), "{unit}");
    assert!(
        unit.contains("StandardOutput=append:/home/u/.atomic-router/logs/atomic-router.log"),
        "{unit}"
    );
    assert!(
        unit.contains("StandardError=append:/home/u/.atomic-router/logs/atomic-router.log"),
        "{unit}"
    );

    let spaced = systemd_unit(
        Path::new("/opt/my router/atomic-router"),
        Path::new("/home/u/config.toml"),
        Path::new("/home/u"),
        Path::new("/home/u/logs/atomic-router.log"),
    );
    assert!(
        spaced.contains("ExecStart=\"/opt/my router/atomic-router\" --config /home/u/config.toml"),
        "{spaced}"
    );
    let spaced_home = systemd_unit(
        Path::new("/opt/atomic-router/atomic-router"),
        Path::new("/home/u/config.toml"),
        Path::new("/home/my user"),
        Path::new("/home/my user/logs/atomic-router.log"),
    );
    assert!(
        spaced_home.contains("Environment=\"HOME=/home/my user\""),
        "{spaced_home}"
    );

    // D234: the systemd unit name is unique per canonical config path, mirroring the
    // macOS launchd label.
    let config = Path::new("/home/u/.atomic-router/config.toml");
    let name = systemd_unit_name(config);
    assert!(name.starts_with("atomic-router-"), "{name}");
    assert!(name.ends_with(".service"), "{name}");
    assert_eq!(name.len(), "atomic-router-".len() + 8 + ".service".len());
    assert_ne!(
        systemd_unit_name(Path::new("/home/u/other/config.toml")),
        name
    );
    assert_eq!(
        systemd_unit_path(Path::new("/home/u"), config),
        PathBuf::from("/home/u/.config/systemd/user").join(&name)
    );
    assert_ne!(name, "atomic-router.service");
}

#[test]
fn p14_help_documents_config_ports_readiness_and_service() {
    let output = Command::new(BIN)
        .arg("--help")
        .output()
        .expect("run atomic-router --help");
    assert!(output.status.success(), "--help exits 0");
    let help = String::from_utf8_lossy(&output.stdout);
    for needle in [
        "--config",
        "~/.atomic-router/config.toml",
        "first run",
        "[listen]",
        "host:port",
        "Port 0",
        "OS-assigned",
        "busy",
        "listening data=<addr> mcp=<addr> admin=<addr>",
        "stderr",
        "--version",
        "rotate-admin-token",
        "service install",
        "service uninstall",
        "service status",
        "service start",
        "--data-addr",
        "--mcp-addr",
        "--admin-addr",
        "launchctl",
        "systemctl --user",
        "CLIENT KEY",
        "atomic-router-local",
        "[auth] data_tokens",
        "[mcp] require_token = true",
        "admin.token",
        "per-config systemd user unit",
        "atomic-router-<8 hex",
        "atomic-router.service",
    ] {
        assert!(help.contains(needle), "--help missing {needle:?}:\n{help}");
    }
}

#[cfg(unix)]
fn write_exec(path: &Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, contents).expect("write shim");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod shim");
}

#[cfg(target_os = "macos")]
fn current_uid() -> String {
    let output = Command::new("id").arg("-u").output().expect("run id -u");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn run_service(home: &Path, path: &str, config: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(["--config", config.to_str().expect("config path")])
        .args(args)
        .env("HOME", home)
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .expect("run atomic-router service")
}

fn string_output(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[cfg(target_os = "macos")]
#[test]
fn p14_macos_service_install_status_uninstall_with_launchctl_shim() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("launchctl.log");
    let state = home.path().join("launchctl.state");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"${{1:-}}\" in\n  print) if [ -f '{state}' ]; then printf 'path = %s\\n' \"$(cat '{state}')\" ; exit 0; else exit 1; fi ;;\n  bootstrap) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  load) printf '%s' \"$3\" > '{state}'; exit 0 ;;\n  bootout|unload) rm -f '{state}'; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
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
    let managed = home.path().join(".atomic-router");
    let admin = health_listener(state.clone());
    write_live_run_json(&managed, &admin);
    let uid = current_uid();

    // Install: writes the default config (first boot), a per-config launchd label/plist,
    // private logs, and starts the job.
    let out = run_service(home.path(), &path, &config, &["service", "install"]);
    let (stdout, stderr) = string_output(&out);
    assert!(out.status.success(), "install failed: {stderr}\n{stdout}");
    assert_eq!(
        std::fs::read_to_string(&config).expect("default config written"),
        DEFAULT_CONFIG
    );
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let label = service_label(&config_abs);
    let target = format!("gui/{uid}/{label}");
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    assert!(plist.is_file(), "plist created at {}", plist.display());
    let exe = std::fs::canonicalize(BIN).expect("canonical exe");
    let contents = std::fs::read_to_string(&plist).expect("read plist");
    assert!(
        contents.contains(&format!("<string>{label}</string>")),
        "{contents}"
    );
    assert!(
        contents.contains(&format!("<string>{}</string>", exe.display())),
        "{contents}"
    );
    assert!(contents.contains("<string>--config</string>"), "{contents}");
    assert!(
        contents.contains(&format!("<string>{}</string>", config_abs.display())),
        "{contents}"
    );
    assert!(
        contents.contains(&format!(
            "<key>HOME</key>\n    <string>{}</string>",
            home.path().display()
        )),
        "{contents}"
    );
    assert!(
        contents.contains("<key>PATH</key>\n    <string>/usr/bin:/bin:/usr/sbin:/sbin</string>"),
        "{contents}"
    );
    assert!(
        contents.contains("<key>Umask</key>\n  <integer>63</integer>"),
        "{contents}"
    );
    assert!(
        contents.contains("<key>RunAtLoad</key>\n  <true/>"),
        "{contents}"
    );
    assert!(
        contents.contains("<key>KeepAlive</key>\n  <true/>"),
        "{contents}"
    );
    let logs = home.path().join(".atomic-router/logs");
    assert!(logs.is_dir(), "logs dir created");
    assert_eq!(mode_of(&logs), 0o700);
    assert_eq!(mode_of(&logs.join("atomic-router.err.log")), 0o600);
    assert_eq!(mode_of(&logs.join("atomic-router.out.log")), 0o600);
    assert!(
        contents.contains(&format!(
            "<string>{}</string>",
            logs.join("atomic-router.out.log").display()
        )),
        "{contents}"
    );
    assert!(
        contents.contains(&format!(
            "<string>{}</string>",
            logs.join("atomic-router.err.log").display()
        )),
        "{contents}"
    );
    let calls = std::fs::read_to_string(&log).expect("launchctl log");
    assert!(
        calls.contains(&format!("bootstrap gui/{uid} {}", plist.display())),
        "{calls}"
    );
    assert!(calls.contains(&format!("enable {target}")), "{calls}");
    assert!(calls.contains(&format!("kickstart -k {target}")), "{calls}");

    // Idempotent: a second install boots the old job out and loads the unit again.
    let again = run_service(home.path(), &path, &config, &["service", "install"]);
    assert!(
        again.status.success(),
        "second install failed: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    let calls = std::fs::read_to_string(&log).expect("launchctl log");
    assert!(calls.contains(&format!("bootout {target}")), "{calls}");
    assert!(plist.is_file());

    // Status reports installed + loaded + running from run.json/probe.
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(status.status.success());
    assert!(stdout.contains("installed: yes"), "{stdout}");
    assert!(stdout.contains("loaded: yes"), "{stdout}");
    assert!(stdout.contains("running: yes"), "{stdout}");
    assert!(stdout.contains(&format!("admin={admin}")), "{stdout}");
    assert!(stdout.contains(&plist.display().to_string()), "{stdout}");

    // Stop keeps the unit, reports loaded/running no; start brings it back; restart kicks.
    let stop = run_service(home.path(), &path, &config, &["service", "stop"]);
    assert!(stop.status.success());
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(stdout.contains("installed: yes"), "{stdout}");
    assert!(stdout.contains("loaded: no"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");

    let start = run_service(home.path(), &path, &config, &["service", "start"]);
    assert!(
        start.status.success(),
        "start failed: {}",
        String::from_utf8_lossy(&start.stderr)
    );
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(stdout.contains("running: yes"), "{stdout}");

    let restart = run_service(home.path(), &path, &config, &["service", "restart"]);
    assert!(restart.status.success());
    let calls = std::fs::read_to_string(&log).expect("launchctl log");
    assert!(
        calls
            .lines()
            .filter(|line| *line == format!("kickstart -k {target}"))
            .count()
            >= 3,
        "restart kicks the job:\n{calls}"
    );

    // Uninstall boots out and removes the plist; config and data stay.
    let uninstall = run_service(home.path(), &path, &config, &["service", "uninstall"]);
    assert!(
        uninstall.status.success(),
        "uninstall failed: {}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!plist.exists(), "plist removed");
    assert_eq!(
        std::fs::read_to_string(&config).expect("config kept"),
        DEFAULT_CONFIG
    );
    assert!(
        home.path().join(".atomic-router/plugins").is_dir(),
        "managed dir kept"
    );
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(stdout.contains("installed: no"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");

    // D242: a syntactically invalid config warns and falls back to the default managed dir
    // instead of failing status/install.
    std::fs::write(&config, "[listen]\ndata = \"not-an-address\"\n").expect("write invalid config");
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, stderr) = string_output(&status);
    assert!(status.status.success(), "status failed: {stderr}\n{stdout}");
    assert!(stderr.contains("warning: config error"), "{stderr}");
    assert!(stderr.contains("must be host:port"), "{stderr}");
    assert!(stderr.contains(&managed.display().to_string()), "{stderr}");
    assert!(stdout.contains("installed: no"), "{stdout}");
    assert!(stdout.contains("loaded: no"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");
    let install = run_service(home.path(), &path, &config, &["service", "install"]);
    let (stdout, stderr) = string_output(&install);
    assert!(
        install.status.success(),
        "install failed: {stderr}\n{stdout}"
    );
    assert!(stderr.contains("warning: config error"), "{stderr}");
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let plist = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", service_label(&config_abs)));
    assert!(plist.is_file(), "plist at {}", plist.display());
}

#[cfg(target_os = "linux")]
#[test]
fn p14_linux_service_install_status_uninstall_with_systemctl_shim() {
    let home = tempfile::tempdir().expect("temp home");
    let shim = tempfile::tempdir().expect("shim dir");
    let log = home.path().join("systemctl.log");
    let state = home.path().join("systemctl.state");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncmd=\"${{2:-}}\"\ncase \"$cmd\" in\n  enable|start|restart) : > '{state}'; exit 0 ;;\n  stop|disable) rm -f '{state}'; exit 0 ;;\n  is-active) [ -f '{state}' ] && {{ printf 'active\\n'; exit 0; }} || {{ printf 'inactive\\n'; exit 3; }} ;;\n  show) printf 'FragmentPath=%s\\n' \"${{UNIT_PATH}}\"; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
        log = log.display(),
        state = state.display(),
    );
    write_exec(&shim.path().join("systemctl"), &script);
    let path = format!(
        "{}:{}",
        shim.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let config = home.path().join(".atomic-router/config.toml");
    let managed = home.path().join(".atomic-router");
    let admin = health_listener(state.clone());
    write_live_run_json(&managed, &admin);
    // A pre-D234 fixed unit to migrate on install.
    let legacy_unit_path = home
        .path()
        .join(".config/systemd/user/atomic-router.service");
    std::fs::create_dir_all(legacy_unit_path.parent().unwrap()).unwrap();
    std::fs::write(&legacy_unit_path, "legacy unit").unwrap();

    let out = run_service(home.path(), &path, &config, &["service", "install"]);
    let (stdout, stderr) = string_output(&out);
    assert!(out.status.success(), "install failed: {stderr}\n{stdout}");
    assert_eq!(
        std::fs::read_to_string(&config).expect("default config written"),
        DEFAULT_CONFIG
    );
    let exe = std::fs::canonicalize(BIN).expect("canonical exe");
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let unit_name = systemd_unit_name(&config_abs);
    let unit_path = home.path().join(".config/systemd/user").join(&unit_name);
    assert!(!legacy_unit_path.exists(), "legacy unit removed");
    assert!(stdout.contains("migrated legacy systemd unit"), "{stdout}");
    let contents = std::fs::read_to_string(&unit_path).expect("read unit");
    assert!(
        contents.contains(&format!(
            "ExecStart={} --config {}",
            exe.display(),
            config_abs.display()
        )),
        "{contents}"
    );
    assert!(contents.contains("Restart=on-failure"), "{contents}");
    assert!(contents.contains("UMask=0077"), "{contents}");
    assert!(
        contents.contains(&format!("Environment=HOME={}", home.path().display())),
        "{contents}"
    );
    assert!(
        contents.contains("Environment=PATH=/usr/bin:/bin:/usr/sbin:/sbin"),
        "{contents}"
    );
    assert!(contents.contains("WantedBy=default.target"), "{contents}");
    assert!(stdout.contains("loginctl enable-linger $USER"), "{stdout}");
    assert!(
        stdout.contains(&format!("started: {unit_name}")),
        "{stdout}"
    );
    assert_eq!(mode_of(&home.path().join(".atomic-router/logs")), 0o700);
    assert_eq!(
        mode_of(&home.path().join(".atomic-router/logs/atomic-router.log")),
        0o600
    );
    let calls = std::fs::read_to_string(&log).expect("systemctl log");
    assert!(calls.contains("--user daemon-reload"), "{calls}");
    assert!(
        calls.contains(&format!("--user enable --now {unit_name}")),
        "{calls}"
    );
    assert!(
        calls.contains("--user disable --now atomic-router.service"),
        "legacy unit stopped: {calls}"
    );

    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(status.status.success());
    assert!(stdout.contains("installed: yes"), "{stdout}");
    assert!(stdout.contains("loaded: yes"), "{stdout}");
    assert!(stdout.contains("running: yes"), "{stdout}");

    let stop = run_service(home.path(), &path, &config, &["service", "stop"]);
    assert!(stop.status.success());
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(stdout.contains("installed: yes"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");

    let start = run_service(home.path(), &path, &config, &["service", "start"]);
    assert!(start.status.success());
    let restart = run_service(home.path(), &path, &config, &["service", "restart"]);
    assert!(restart.status.success());
    let calls = std::fs::read_to_string(&log).expect("systemctl log");
    assert!(
        calls.contains(&format!("--user start {unit_name}")),
        "{calls}"
    );
    assert!(
        calls.contains(&format!("--user restart {unit_name}")),
        "{calls}"
    );

    let uninstall = run_service(home.path(), &path, &config, &["service", "uninstall"]);
    assert!(
        uninstall.status.success(),
        "uninstall failed: {}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!unit_path.exists(), "unit removed");
    assert_eq!(
        std::fs::read_to_string(&config).expect("config kept"),
        DEFAULT_CONFIG
    );
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, _) = string_output(&status);
    assert!(stdout.contains("installed: no"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");

    // D242: a syntactically invalid config warns and falls back to the default managed dir
    // instead of failing status/install.
    std::fs::write(&config, "[listen]\ndata = \"not-an-address\"\n").expect("write invalid config");
    let status = run_service(home.path(), &path, &config, &["service", "status"]);
    let (stdout, stderr) = string_output(&status);
    assert!(status.status.success(), "status failed: {stderr}\n{stdout}");
    assert!(stderr.contains("warning: config error"), "{stderr}");
    assert!(stderr.contains("must be host:port"), "{stderr}");
    assert!(stderr.contains(&managed.display().to_string()), "{stderr}");
    assert!(stdout.contains("installed: no"), "{stdout}");
    assert!(stdout.contains("loaded: no"), "{stdout}");
    assert!(stdout.contains("running: no"), "{stdout}");
    let install = run_service(home.path(), &path, &config, &["service", "install"]);
    let (stdout, stderr) = string_output(&install);
    assert!(
        install.status.success(),
        "install failed: {stderr}\n{stdout}"
    );
    assert!(stderr.contains("warning: config error"), "{stderr}");
    let config_abs = std::fs::canonicalize(&config).expect("canonical config");
    let unit_path = home
        .path()
        .join(".config/systemd/user")
        .join(systemd_unit_name(&config_abs));
    assert!(unit_path.is_file(), "unit at {}", unit_path.display());
}
