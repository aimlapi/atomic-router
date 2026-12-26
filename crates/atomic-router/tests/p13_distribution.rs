//! P13 (D152): distribution — `--version` and the `install.sh` contract (OS/arch
//! mapping, latest/pinned URL resolution, checksum verification fail-closed, atomic
//! install, install-dir env, token header, next steps). The installer is run with `sh`
//! against a loopback release stub and PATH shims for `curl` and `uname`, so the test is
//! hermetic and never touches the network or the real home directory.

#![cfg(unix)]

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tempfile::TempDir;

const FIXTURE_BIN: &str = r##"#!/bin/sh
if [ "${1:-}" = "--version" ]; then
  printf 'atomic-router 0.3.1\n'
  exit 0
fi
if [ "${1:-}" = "service" ] && [ "${2:-}" = "install" ]; then
  mkdir -p "${HOME}/.atomic-router"
  printf '[listen]\ndata = "127.0.0.1:8787"\nmcp = "127.0.0.1:8788"\nadmin = "127.0.0.1:8789"\n' > "${HOME}/.atomic-router/config.toml"
  printf '{"pid":1,"started_at":"2026-12-25T00:00:00Z","data":"127.0.0.1:8787","mcp":"127.0.0.1:8788","admin":"127.0.0.1:8789","version":"0.3.1"}\n' > "${HOME}/.atomic-router/run.json"
fi
if [ "${1:-}" = "service" ] && [ "${2:-}" = "status" ]; then printf 'logs: ~/.atomic-router/logs/\n'; fi
printf 'atomic-router fixture\n'
"##;

const FIXTURE_BIN_RECORDING: &str = r##"#!/bin/sh
if [ "${1:-}" = "--version" ]; then
  printf 'atomic-router 0.3.1\n'
  exit 0
fi
printf '%s\n' "$*" >> "${HOME}/atomic-router-calls.log"
if [ "${1:-}" = "service" ] && [ "${2:-}" = "status" ]; then printf 'logs: ~/.atomic-router/logs/\n'; fi
if [ "${1:-}" = "service" ] && [ "${2:-}" = "install" ]; then
  if [ "${FAKE_SERVICE_FAIL:-}" = "1" ]; then
    printf 'service install failed\n' >&2
    exit 1
  fi
  mkdir -p "${HOME}/.atomic-router"
  printf '[listen]\ndata = "127.0.0.1:8787"\nmcp = "127.0.0.1:8788"\nadmin = "127.0.0.1:8789"\n' > "${HOME}/.atomic-router/config.toml"
  if [ "${FAKE_SERVICE_NO_READY:-}" != "1" ]; then
    if [ "${FAKE_FALLBACK:-}" = "1" ]; then
      printf '{"pid":1,"started_at":"2026-12-25T00:00:00Z","data":"127.0.0.1:54833","mcp":"127.0.0.1:54834","admin":"127.0.0.1:54835","version":"0.3.1"}\n' > "${HOME}/.atomic-router/run.json"
    else
      printf '{"pid":1,"started_at":"2026-12-25T00:00:00Z","data":"127.0.0.1:8787","mcp":"127.0.0.1:8788","admin":"127.0.0.1:8789","version":"0.3.1"}\n' > "${HOME}/.atomic-router/run.json"
    fi
  fi
fi
printf 'atomic-router fixture\n'
"##;

fn install_script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.sh")
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn write_exec(path: &Path, contents: &str) {
    std::fs::write(path, contents).expect("write shim");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod shim");
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().expect("temp sha dir");
    let file = dir.path().join("blob");
    std::fs::write(&file, bytes).expect("write sha blob");
    let output = if let Some(tool) = find_in_path("sha256sum") {
        Command::new(tool)
            .arg(&file)
            .output()
            .expect("run sha256sum")
    } else if let Some(tool) = find_in_path("shasum") {
        Command::new(tool)
            .args(["-a", "256"])
            .arg(&file)
            .output()
            .expect("run shasum")
    } else {
        panic!("neither sha256sum nor shasum is on PATH");
    };
    assert!(output.status.success(), "sha256 tool failed");
    let text = String::from_utf8(output.stdout).expect("sha output utf8");
    text.split_whitespace()
        .next()
        .expect("sha output hash")
        .to_string()
}

fn fixture_tarball(script: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().expect("temp tarball dir");
    let bin = dir.path().join("atomic-router");
    write_exec(&bin, script);
    let archive = dir.path().join("atomic-router-fixture.tar.gz");
    let status = Command::new("tar")
        .args([
            "-czf",
            archive.to_str().expect("archive path"),
            "-C",
            dir.path().to_str().expect("archive dir"),
            "atomic-router",
        ])
        .status()
        .expect("run tar");
    assert!(status.success(), "tar fixture failed");
    std::fs::read(archive).expect("read tarball")
}

fn sums_with(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut text = String::new();
    for (hash, name) in entries {
        text.push_str(&format!("{hash}  {name}\n"));
    }
    text.into_bytes()
}

#[derive(Clone)]
struct RecordedRequest {
    path: String,
    authorization: Option<String>,
}

#[derive(Default)]
struct StubState {
    files: HashMap<String, Vec<u8>>,
    requests: Vec<RecordedRequest>,
}

struct ReleaseStub {
    base: String,
    state: Arc<Mutex<StubState>>,
}

impl ReleaseStub {
    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }
}

async fn serve_latest(
    State(state): State<Arc<Mutex<StubState>>>,
    AxumPath(file): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    serve(
        state,
        format!("/aimlapi/atomic-router/releases/latest/download/{file}"),
        &file,
        headers,
    )
}

async fn serve_versioned(
    State(state): State<Arc<Mutex<StubState>>>,
    AxumPath((tag, file)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    serve(
        state,
        format!("/aimlapi/atomic-router/releases/download/{tag}/{file}"),
        &file,
        headers,
    )
}

fn serve(state: Arc<Mutex<StubState>>, path: String, file: &str, headers: HeaderMap) -> Response {
    let authorization = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let mut guard = state.lock().unwrap();
    guard.requests.push(RecordedRequest {
        path,
        authorization,
    });
    match guard.files.get(file) {
        Some(bytes) => (StatusCode::OK, bytes.clone()).into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn spawn_stub(files: HashMap<String, Vec<u8>>) -> ReleaseStub {
    let state = Arc::new(Mutex::new(StubState {
        files,
        requests: Vec::new(),
    }));
    let app = Router::new()
        .route(
            "/aimlapi/atomic-router/releases/latest/download/{file}",
            get(serve_latest),
        )
        .route(
            "/aimlapi/atomic-router/releases/download/{tag}/{file}",
            get(serve_versioned),
        )
        .with_state(state.clone());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub");
    listener.set_nonblocking(true).expect("nonblocking stub");
    let addr = listener.local_addr().expect("stub addr");
    std::thread::Builder::new()
        .name("p13-release-stub".to_string())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("stub runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).expect("tokio listener");
                axum::serve(listener, app).await.expect("stub serve");
            });
        })
        .expect("spawn stub thread");
    ReleaseStub {
        base: format!("http://{addr}"),
        state,
    }
}

/// PATH shims: `curl` rewrites `https://github.com/...` to the loopback stub (still
/// running the real curl) and `uname` reports `$FAKE_UNAME_S` / `$FAKE_UNAME_M`.
fn shim_dir(base: &str) -> TempDir {
    let dir = tempfile::tempdir().expect("shim dir");
    let real_curl = find_in_path("curl").expect("real curl on PATH");
    let real_uname = find_in_path("uname").expect("real uname on PATH");
    let curl = format!(
        "#!/bin/bash\nargs=()\nfor arg in \"$@\"; do\n  case \"$arg\" in\n    https://github.com/*) args+=(\"{base}${{arg#https://github.com}}\") ;;\n    *) args+=(\"$arg\") ;;\n  esac\ndone\nexec \"{real_curl}\" \"${{args[@]}}\"\n",
        base = base,
        real_curl = real_curl.display(),
    );
    write_exec(&dir.path().join("curl"), &curl);
    let uname = format!(
        "#!/bin/sh\ncase \"${{1:-}}\" in\n  -s) printf '%s\\n' \"${{FAKE_UNAME_S:?}}\" ;;\n  -m) printf '%s\\n' \"${{FAKE_UNAME_M:?}}\" ;;\n  *) exec \"{real_uname}\" \"$@\" ;;\nesac\n",
        real_uname = real_uname.display(),
    );
    write_exec(&dir.path().join("uname"), &uname);
    dir
}

fn full_path(shim: &Path) -> String {
    let original = std::env::var("PATH").unwrap_or_default();
    format!("{}:{original}", shim.display())
}

fn run_install(
    shim: &Path,
    home: &Path,
    platform: (&str, &str),
    extra_env: &[(&str, &str)],
) -> Output {
    run_install_with_path(&full_path(shim), shim, home, platform, extra_env)
}

fn run_install_with_path(
    path: &str,
    _shim: &Path,
    home: &Path,
    platform: (&str, &str),
    extra_env: &[(&str, &str)],
) -> Output {
    let script = std::fs::read(install_script_path()).expect("read install.sh");
    let mut command = Command::new("/bin/sh");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("FAKE_UNAME_S", platform.0)
        .env("FAKE_UNAME_M", platform.1);
    if let Ok(tmpdir) = std::env::var("TMPDIR") {
        command.env("TMPDIR", tmpdir);
    }
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("spawn sh");
    {
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .expect("child stdin")
            .write_all(&script)
            .expect("pipe install.sh to sh");
    }
    drop(child.stdin.take());
    child.wait_with_output().expect("wait for sh")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "install.sh failed: {}\nstdout:\n{}",
        stderr(output),
        stdout(output)
    );
}

#[test]
fn p13_version_flag_prints_name_and_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_atomic-router"))
        .arg("--version")
        .output()
        .expect("run atomic-router --version");
    assert_success(&output);
    let expected = format!("atomic-router {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(stdout(&output), expected);
    assert_eq!(stderr(&output), "");
}

#[test]
fn p13_install_latest_default_dir_checksum_and_next_steps() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN);
    let sums = sums_with(&[
        (&sha256_hex(&tarball), asset),
        (&"0".repeat(64), "atomic-router-other.tar.gz"),
    ]);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert("SHA256SUMS".to_string(), sums);
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(shim.path(), home.path(), ("Linux", "x86_64"), &[]);
    assert_success(&output);
    let out = stdout(&output);

    let installed = home.path().join(".local/bin/atomic-router");
    assert!(
        installed.is_file(),
        "binary installed at default ~/.local/bin"
    );
    assert!(is_executable(&installed), "installed binary is executable");
    assert_eq!(std::fs::read(&installed).unwrap(), FIXTURE_BIN.as_bytes());
    assert!(
        out.contains(&format!(
            "Installed atomic-router 0.3.1 to {}",
            installed.display()
        )),
        "prints installed version and path:\n{out}"
    );
    assert!(
        out.contains("~/.atomic-router/config.toml"),
        "start step:\n{out}"
    );
    assert!(
        out.contains("http://127.0.0.1:8789/"),
        "admin UI URL:\n{out}"
    );
    assert!(
        out.contains("~/.atomic-router/admin.token"),
        "admin token path:\n{out}"
    );
    assert!(out.contains("http://127.0.0.1:8788/mcp"), "MCP URL:\n{out}");
    assert!(out.contains("docs/keys-needed.md"), "keys doc:\n{out}");
    assert!(
        out.contains("skill://router/atomic-router/SKILL.md"),
        "bundled skill URI:\n{out}"
    );

    let requests = stub.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            format!("/aimlapi/atomic-router/releases/latest/download/{asset}"),
            "/aimlapi/atomic-router/releases/latest/download/SHA256SUMS".to_string(),
        ],
        "latest URLs"
    );
    assert!(
        requests.iter().all(|r| r.authorization.is_none()),
        "no token without env"
    );

    // Idempotent: a second run over the existing install succeeds and leaves no temp files.
    let again = run_install(shim.path(), home.path(), ("Linux", "x86_64"), &[]);
    assert_success(&again);
    assert!(stdout(&again).contains("Installed atomic-router 0.3.1"));
    assert_eq!(std::fs::read(&installed).unwrap(), FIXTURE_BIN.as_bytes());
    let names: Vec<String> = std::fs::read_dir(home.path().join(".local/bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["atomic-router".to_string()]);
}

#[test]
fn p13_install_pinned_version_platform_matrix_and_token() {
    let tarball = fixture_tarball(FIXTURE_BIN);
    let hash = sha256_hex(&tarball);
    let assets = [
        (
            "Linux",
            "x86_64",
            "atomic-router-x86_64-unknown-linux-gnu.tar.gz",
        ),
        (
            "Darwin",
            "arm64",
            "atomic-router-aarch64-apple-darwin.tar.gz",
        ),
        (
            "Darwin",
            "x86_64",
            "atomic-router-x86_64-apple-darwin.tar.gz",
        ),
    ];
    let mut files = HashMap::new();
    let mut entries: Vec<(&str, &str)> = Vec::new();
    for (_, _, asset) in &assets {
        files.insert(asset.to_string(), tarball.clone());
        entries.push((hash.as_str(), asset));
    }
    files.insert("SHA256SUMS".to_string(), sums_with(&entries));
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);

    for (index, (os, arch, asset)) in assets.iter().enumerate() {
        let home = tempfile::tempdir().expect("temp home");
        let install_dir = home.path().join(format!("bin-{index}"));
        let output = run_install(
            shim.path(),
            home.path(),
            (os, arch),
            &[
                ("ATOMIC_ROUTER_VERSION", "v9.9.9"),
                ("ATOMIC_ROUTER_GITHUB_TOKEN", "sekret-token"),
                ("ATOMIC_ROUTER_INSTALL_DIR", install_dir.to_str().unwrap()),
            ],
        );
        assert_success(&output);
        assert!(
            install_dir.join("atomic-router").is_file(),
            "{os} {arch} installs to ATOMIC_ROUTER_INSTALL_DIR"
        );
        assert!(stdout(&output).contains(&format!(
            "Installed atomic-router 0.3.1 to {}",
            install_dir.join("atomic-router").display()
        )));

        let requests = stub.requests();
        let tail: Vec<&RecordedRequest> = requests.iter().skip(index * 2).take(2).collect();
        assert_eq!(
            tail.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            vec![
                format!("/aimlapi/atomic-router/releases/download/v9.9.9/{asset}"),
                "/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS".to_string(),
            ],
            "{os} {arch} picks {asset} under the pinned tag"
        );
        assert!(
            tail.iter()
                .all(|r| r.authorization.as_deref() == Some("Bearer sekret-token")),
            "token sent to github.com on both downloads"
        );
    }
}

#[test]
fn p13_install_fails_closed_on_checksum_mismatch() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball);
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&"0".repeat(64), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");
    let install_dir = home.path().join("bin");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_INSTALL_DIR", install_dir.to_str().unwrap())],
    );
    assert!(!output.status.success(), "checksum mismatch exits non-zero");
    assert!(
        stderr(&output).contains("checksum mismatch"),
        "names the mismatch:\n{}",
        stderr(&output)
    );
    assert!(
        !install_dir.join("atomic-router").exists(),
        "no binary installed"
    );
    assert_eq!(
        stub.requests().len(),
        2,
        "downloaded tarball and SHA256SUMS"
    );
}

#[test]
fn p13_install_fails_closed_on_missing_checksum_entry() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball);
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&"a".repeat(64), "some-other-asset.tar.gz")]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");
    let install_dir = home.path().join("bin");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_INSTALL_DIR", install_dir.to_str().unwrap())],
    );
    assert!(
        !output.status.success(),
        "missing checksum entry exits non-zero"
    );
    assert!(
        stderr(&output).contains("no checksum for"),
        "names the missing entry:\n{}",
        stderr(&output)
    );
    assert!(!install_dir.join("atomic-router").exists());
}

#[test]
fn p13_install_unsupported_platforms_fail_with_supported_list() {
    let tarball = fixture_tarball(FIXTURE_BIN);
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let linux_arm = run_install(shim.path(), home.path(), ("Linux", "aarch64"), &[]);
    assert!(!linux_arm.status.success());
    let err = stderr(&linux_arm);
    assert!(err.contains("unsupported platform: Linux aarch64"), "{err}");
    assert!(
        err.contains("Linux x86_64") && err.contains("macOS arm64"),
        "{err}"
    );

    let windows = run_install(
        shim.path(),
        home.path(),
        ("MINGW64_NT-10.0-22631", "x86_64"),
        &[],
    );
    assert!(!windows.status.success());
    assert!(stderr(&windows).contains("WSL"), "{}", stderr(&windows));

    assert!(
        stub.requests().is_empty(),
        "no downloads for unsupported platforms"
    );
}

#[test]
fn p13_install_fails_closed_without_sha_tool() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);

    // A PATH with every command the installer needs except sha256sum and shasum.
    let restricted = tempfile::tempdir().expect("restricted path");
    for name in ["awk", "tar", "mktemp", "mkdir", "install", "mv", "rm"] {
        let real = find_in_path(name).unwrap_or_else(|| panic!("{name} on PATH"));
        std::os::unix::fs::symlink(real, restricted.path().join(name)).expect("symlink tool");
    }
    for name in ["curl", "uname"] {
        std::os::unix::fs::symlink(shim.path().join(name), restricted.path().join(name))
            .expect("symlink shim");
    }
    let home = tempfile::tempdir().expect("temp home");
    let path = restricted.path().display().to_string();
    let output = run_install_with_path(&path, shim.path(), home.path(), ("Linux", "x86_64"), &[]);
    assert!(!output.status.success(), "missing sha tool exits non-zero");
    let err = stderr(&output);
    assert!(
        err.contains("sha256sum") && err.contains("shasum"),
        "names both tools:\n{err}"
    );
    assert!(!home.path().join(".local/bin/atomic-router").exists());
}

#[test]
fn p13_install_unwritable_dir_error_names_env() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");
    let blocker = home.path().join("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    let install_dir = blocker.join("bin");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_INSTALL_DIR", install_dir.to_str().unwrap())],
    );
    assert!(!output.status.success(), "unwritable dir exits non-zero");
    let err = stderr(&output);
    assert!(err.contains("ATOMIC_ROUTER_INSTALL_DIR"), "{err}");
    assert!(err.contains(install_dir.to_str().unwrap()), "{err}");
}

#[test]
fn p13_install_http_error_fails_cleanly() {
    // No files in the stub: the tarball download answers 404; curl -f must fail.
    let stub = spawn_stub(HashMap::new());
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(shim.path(), home.path(), ("Linux", "x86_64"), &[]);
    assert!(!output.status.success(), "404 exits non-zero");
    let err = stderr(&output);
    assert!(err.contains("download failed"), "{err}");
    assert!(
        err.contains("https://github.com/aimlapi/atomic-router/"),
        "{err}"
    );
    assert!(!home.path().join(".local/bin/atomic-router").exists());
}

#[test]
fn p13_install_reports_progress_steps_and_installs_service() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN_RECORDING);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(shim.path(), home.path(), ("Linux", "x86_64"), &[]);
    assert_success(&output);
    let out = stdout(&output);
    for step in [
        format!("Downloading {asset} ..."),
        "Downloading SHA256SUMS ...".to_string(),
        "Verifying checksum ...".to_string(),
        "Installing atomic-router to ".to_string(),
        "Starting service ...".to_string(),
        "Service installed and started".to_string(),
        "Service is running — live addresses:".to_string(),
        "Data plane:   http://127.0.0.1:8787".to_string(),
        "MCP endpoint: http://127.0.0.1:8788/mcp".to_string(),
        "Admin UI:     http://127.0.0.1:8789/".to_string(),
        "Admin token:  ".to_string(),
        "Client key:   any value, e.g. atomic-router-local — see `atomic-router connect`"
            .to_string(),
        "Connect a client:  atomic-router connect".to_string(),
        "Service status:".to_string(),
        "~/.atomic-router/logs/".to_string(),
        "service uninstall".to_string(),
    ] {
        assert!(out.contains(&step), "missing step {step:?}:\n{out}");
    }
    let download = out.find("Downloading ").expect("download step");
    let verify = out.find("Verifying checksum ...").expect("verify step");
    let install = out
        .find("Installing atomic-router to ")
        .expect("install step");
    let service = out.find("Starting service ...").expect("service step");
    assert!(
        download < verify && verify < install && install < service,
        "{out}"
    );

    // The service is running: no stale "Start the router" next step, no fallback warning.
    assert!(
        !out.contains("Start the router:"),
        "running service must not print the stale start step:\n{out}"
    );
    assert!(!out.contains("WARNING"), "{out}");
    assert!(!out.contains("fell back"), "{out}");
    assert!(
        out.contains("Admin token:  ~/.atomic-router/admin.token"),
        "{out}"
    );

    // Not a terminal on stderr: the plain "Downloading ..." lines replace the bar.
    assert!(
        !out.contains("###"),
        "no progress bar bytes without a tty:\n{out}"
    );

    let calls = std::fs::read_to_string(home.path().join("atomic-router-calls.log"))
        .expect("fixture recorded service calls");
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.first(), Some(&"service install"), "{calls}");
    assert!(lines.contains(&"service status"), "{calls}");
}

#[test]
fn p13_install_no_service_env_skips_service_install() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN_RECORDING);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_NO_SERVICE", "1")],
    );
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("Skipping service installation (ATOMIC_ROUTER_NO_SERVICE=1)"),
        "skip line:\n{out}"
    );
    assert!(out.contains("Installed atomic-router 0.3.1"), "{out}");
    assert!(!out.contains("Starting service ..."), "{out}");
    assert!(
        !home.path().join("atomic-router-calls.log").exists(),
        "the binary is not called for service install"
    );
    assert!(home.path().join(".local/bin/atomic-router").is_file());
}

#[test]
fn p13_install_service_failure_prints_manual_command_and_exits_nonzero() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN_RECORDING);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("FAKE_SERVICE_FAIL", "1")],
    );
    assert!(
        !output.status.success(),
        "a failed service install must exit nonzero:\n{}",
        stdout(&output)
    );
    assert_eq!(output.status.code(), Some(1));
    let out = stdout(&output);
    let bin = home.path().join(".local/bin/atomic-router");
    assert!(out.contains("Installed atomic-router 0.3.1"), "{out}");
    assert!(out.contains("Service installation failed"), "{out}");
    assert!(out.contains("the router is not running"), "{out}");
    assert!(out.contains("Starting service ..."), "{out}");
    assert!(out.contains("Start the router:"), "{out}");
    assert!(
        out.contains("Client key:        any value, e.g. atomic-router-local"),
        "{out}"
    );
    assert!(
        out.contains(&format!("{} service install", bin.display())),
        "{out}"
    );
    assert!(
        out.contains(&format!("{} service uninstall", bin.display())),
        "{out}"
    );
    assert!(out.contains("~/.atomic-router/logs/"), "{out}");
    assert!(bin.is_file(), "binary stays installed");

    let calls = std::fs::read_to_string(home.path().join("atomic-router-calls.log"))
        .expect("fixture recorded service calls");
    assert!(
        calls.lines().any(|line| line == "service install"),
        "{calls}"
    );
    assert!(
        calls.lines().any(|line| line == "service status"),
        "{calls}"
    );
}

#[test]
fn p13_install_service_fallback_warns_and_prints_bound_urls() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN_RECORDING);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("FAKE_FALLBACK", "1")],
    );
    assert_success(&output);
    let out = stdout(&output);
    // The installer prints the actual bound (fallback) URLs, never the configured ones.
    for needle in [
        "Service is running — live addresses:",
        "Data plane:   http://127.0.0.1:54833",
        "MCP endpoint: http://127.0.0.1:54834/mcp",
        "Admin UI:     http://127.0.0.1:54835/",
        "WARNING: configured data port 8787 was unavailable",
        "WARNING: configured mcp port 8788 was unavailable",
        "WARNING: configured admin port 8789 was unavailable",
        "WARNING: a configured port was busy",
    ] {
        assert!(out.contains(needle), "missing {needle:?}:\n{out}");
    }
    assert!(
        !out.contains("Admin UI:     http://127.0.0.1:8789/"),
        "{out}"
    );
    assert!(!out.contains("Start the router:"), "{out}");
}

#[test]
fn p13_install_service_not_ready_exits_nonzero_and_says_not_running() {
    let asset = "atomic-router-x86_64-unknown-linux-gnu.tar.gz";
    let tarball = fixture_tarball(FIXTURE_BIN_RECORDING);
    let mut files = HashMap::new();
    files.insert(asset.to_string(), tarball.clone());
    files.insert(
        "SHA256SUMS".to_string(),
        sums_with(&[(&sha256_hex(&tarball), asset)]),
    );
    let stub = spawn_stub(files);
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[
            ("FAKE_SERVICE_NO_READY", "1"),
            ("ATOMIC_ROUTER_START_TIMEOUT", "1"),
        ],
    );
    assert!(
        !output.status.success(),
        "not-ready service must exit nonzero"
    );
    assert_eq!(output.status.code(), Some(1));
    let out = stdout(&output);
    assert!(out.contains("not answering"), "{out}");
    assert!(out.contains("service status"), "{out}");
    assert!(out.contains(".err.log"), "{out}");
    assert!(!out.contains("Service is running"), "{out}");
    assert!(!out.contains("Start the router:"), "{out}");
}

/// M6: the release tag, `[workspace.package] version`, `ui/package.json` and the
/// `[plugins] default` ids must agree, so a tagged release cannot ship a binary that
/// reports another version or installs plugins from another tag (D235).
#[test]
fn p13_release_version_consistency() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("v{version}");

    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).expect("read Cargo.toml");
    let workspace_version = cargo
        .lines()
        .skip_while(|line| line.trim() != "[workspace.package]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("[workspace.package] version");
    assert_eq!(workspace_version, version, "Cargo.toml version");

    let ui: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("ui/package.json")).expect("read ui/package.json"),
    )
    .expect("ui/package.json JSON");
    assert_eq!(ui["version"], version, "ui/package.json version");

    let default_text =
        std::fs::read_to_string(root.join("config/default.toml")).expect("read default.toml");
    let config = atomic_router_config::schema::parse_toml(&default_text).expect("default config");
    let defaults = atomic_router_config::schema::PluginsConfig::default().default;
    assert_eq!(config.plugins.default, defaults, "embedded default ids");
    // D249: only the aimlapi plugin is installed at boot; the other seven shipped
    // providers are installed by the user.
    assert_eq!(defaults.len(), 1, "one default plugin");
    assert!(
        defaults[0].ends_with(":atomic_router_provider_aimlapi.wasm"),
        "{}",
        defaults[0]
    );
    for id in &defaults {
        let parts: Vec<&str> = id.split(':').collect();
        assert_eq!(parts[0], "github", "{id}");
        assert_eq!(parts[1], "aimlapi/atomic-router", "{id}");
        assert_eq!(
            parts[2], tag,
            "plugin id {id} must use the release tag {tag}"
        );
    }
}

/// L10: installer edge cases fail with clear messages instead of unbound-variable or
/// shell-arithmetic errors.
#[test]
fn p13_install_validates_home_and_start_timeout() {
    let stub = spawn_stub(HashMap::new());
    let shim = shim_dir(&stub.base);
    let home = tempfile::tempdir().expect("temp home");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("HOME", "")],
    );
    assert!(!output.status.success(), "unset HOME must fail");
    let err = stderr(&output);
    assert!(err.contains("HOME is not set"), "{err}");
    assert!(!err.contains("unbound variable"), "{err}");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_START_TIMEOUT", "30s")],
    );
    assert!(!output.status.success(), "non-numeric timeout must fail");
    let err = stderr(&output);
    assert!(
        err.contains("ATOMIC_ROUTER_START_TIMEOUT must be a positive integer"),
        "{err}"
    );
    assert!(!err.contains("arithmetic"), "{err}");

    let output = run_install(
        shim.path(),
        home.path(),
        ("Linux", "x86_64"),
        &[("ATOMIC_ROUTER_START_TIMEOUT", "0")],
    );
    assert!(!output.status.success(), "zero timeout must fail");
    assert!(
        stderr(&output).contains("positive integer"),
        "{}",
        stderr(&output)
    );
}
