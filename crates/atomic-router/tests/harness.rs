//! Test harness: spawns the real `atomic-router` binary against a temp HOME / managed dir
//! and port-0 listeners (implementation-plan "Test doubles and harness").

#![allow(dead_code)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atomic_router_store::{Db, StoreError};
use tempfile::TempDir;

fn is_busy(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(err, _))
            if matches!(
                err.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

/// Runs a direct-DB test operation, retrying on `SQLITE_BUSY`/`SQLITE_LOCKED` with bounded
/// backoff (10 attempts, 50 ms doubling to a 2 s cap). The running router process holds the
/// database write lock; under coverage instrumentation its writes can outlast even the
/// store's 30 s busy timeout, so tests retry instead of flaking.
pub fn retry_busy<T>(
    mut op: impl FnMut() -> atomic_router_store::Result<T>,
) -> atomic_router_store::Result<T> {
    let mut delay = Duration::from_millis(50);
    let mut attempt = 0;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) if is_busy(&error) && attempt < 9 => {
                attempt += 1;
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(2));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Opens the harness database directly (retrying on lock contention with the router).
pub fn open_db(h: &Harness) -> Db {
    try_open_db(h).expect("open db")
}

/// Fallible form of [`open_db`] for use inside a larger [`retry_busy`] operation.
pub fn try_open_db(h: &Harness) -> atomic_router_store::Result<Db> {
    retry_busy(|| Db::open(&h.database_path))
}

/// The binary Cargo built for this package.
pub const BIN: &str = env!("CARGO_BIN_EXE_atomic-router");

/// Base config text for a spawned test: port-0 listeners, temp managed dir and database.
pub fn base_config(managed_dir: &Path, database_path: &Path) -> String {
    format!(
        "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n\n[database]\npath = \"{}\"\n\n[paths]\nmanaged_dir = \"{}\"\n\n[plugins]\ndefault = []\n\n[update]\nenabled = false\n",
        database_path.display(),
        managed_dir.display()
    )
}

/// Removes the empty `[plugins]` block so a test may append its own `[plugins]` table.
pub fn without_plugins_table(text: &str) -> String {
    text.replace("\n[plugins]\ndefault = []\n", "\n")
}

/// Removes the base `[update]` block so a test may append its own `[update]` table.
pub fn without_update_table(text: &str) -> String {
    text.replace("\n\n[update]\nenabled = false\n", "\n")
}

/// Runs the binary with `--config <config_path>` expecting it to exit, with a
/// [`ready_timeout`] budget (a regression that lets the config pass boot would otherwise
/// hang the test forever).
pub fn run_config(home: &Path, config_path: &Path) -> Output {
    let mut child = Command::new(BIN)
        .arg("--config")
        .arg(config_path)
        .env("HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn atomic-router");
    let timeout = ready_timeout();
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait().expect("try_wait").is_some() {
            return child.wait_with_output().expect("collect output");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "atomic-router did not exit within {timeout:?} (config: {})",
                config_path.display()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How long a spawned test waits for the readiness line and other boot/plugin-install
/// waits. A boot that installs or repairs a dependency compiles a wasm (D146: ~13 s on a
/// cold CI runner), and coverage-instrumented router startup can exceed 60 s on a slow
/// 2-core runner, so the default is 180 s; override with
/// `ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS` for an even slower runner.
pub fn ready_timeout() -> Duration {
    match std::env::var("ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS") {
        Ok(value) => match value.trim().parse::<u64>() {
            Ok(ms) if ms > 0 => Duration::from_millis(ms),
            _ => panic!(
                "ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS must be a positive integer, got {value:?}"
            ),
        },
        Err(_) => Duration::from_millis(180_000),
    }
}

/// Waits out the tail of the current wall-clock minute when fewer than 20 s remain, so
/// fixed-window rate-limit assertions (`rate_limit_rpm`, reset at `now_ms / 60_000`)
/// cannot straddle a rollover even on a slow instrumented runner.
pub async fn wait_for_fresh_rate_window() {
    const MARGIN_S: u64 = 20;
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        % 60;
    if seconds >= 60 - MARGIN_S {
        tokio::time::sleep(Duration::from_secs(60 - seconds + 1)).await;
    }
}

/// Parses `… listening data=<addr> mcp=<addr> admin=<addr>`; returns the three addresses.
pub fn parse_readiness(line: &str) -> Option<(String, String, String)> {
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

/// A running child plus the paths and addresses it booted with. Killed on drop.
pub struct Harness {
    pub home: TempDir,
    pub managed_dir: PathBuf,
    pub config_path: PathBuf,
    pub database_path: PathBuf,
    pub data_addr: String,
    pub mcp_addr: String,
    pub admin_addr: String,
    pub admin_token: String,
    /// Every stderr line the child has written so far, drained in the background.
    stderr_lines: Arc<Mutex<Vec<String>>>,
    child: Child,
}

impl Harness {
    /// Starts the binary with a fresh temp HOME, managed dir and a port-0 config.
    pub fn start() -> Self {
        let home = tempfile::tempdir().expect("temp home");
        let managed_dir = home.path().join("managed");
        let database_path = managed_dir.join("router.sqlite3");
        let config_path = home.path().join("config.toml");
        std::fs::write(&config_path, base_config(&managed_dir, &database_path))
            .expect("write config");
        Self::spawn(home, managed_dir, database_path, config_path)
    }

    /// Starts with additional TOML appended to the base config.
    pub fn start_with(extra_toml: &str) -> Self {
        Self::start_with_env(extra_toml, &[])
    }

    /// Starts with a full config text built from `(managed_dir, database_path)`.
    pub fn start_with_config_text(build: impl FnOnce(&Path, &Path) -> String) -> Self {
        let home = tempfile::tempdir().expect("temp home");
        let managed_dir = home.path().join("managed");
        let database_path = managed_dir.join("router.sqlite3");
        let config_path = home.path().join("config.toml");
        let text = build(&managed_dir, &database_path);
        std::fs::write(&config_path, text).expect("write config");
        Self::spawn(home, managed_dir, database_path, config_path)
    }

    /// Starts with additional TOML appended to the base config and extra environment
    /// variables for the child (e.g. `ATOMIC_ROUTER_GITHUB_BASE_URL`).
    pub fn start_with_env(extra_toml: &str, envs: &[(&str, &str)]) -> Self {
        let home = tempfile::tempdir().expect("temp home");
        let managed_dir = home.path().join("managed");
        let database_path = managed_dir.join("router.sqlite3");
        let config_path = home.path().join("config.toml");
        let mut text = base_config(&managed_dir, &database_path);
        if extra_toml.contains("[plugins]") {
            text = without_plugins_table(&text);
        }
        if extra_toml.contains("[update]") {
            text = without_update_table(&text);
        }
        text.push('\n');
        text.push_str(extra_toml);
        std::fs::write(&config_path, text).expect("write config");
        Self::spawn_env(home, managed_dir, database_path, config_path, envs)
    }

    /// Spawns the binary with `--config <config_path>` and waits for the readiness line
    /// ([`ready_timeout`], 180 s by default), parsing the three bound addresses.
    pub fn spawn(
        home: TempDir,
        managed_dir: PathBuf,
        database_path: PathBuf,
        config_path: PathBuf,
    ) -> Self {
        Self::spawn_env(home, managed_dir, database_path, config_path, &[])
    }

    /// [`Harness::spawn`] plus extra environment variables for the child.
    pub fn spawn_env(
        home: TempDir,
        managed_dir: PathBuf,
        database_path: PathBuf,
        config_path: PathBuf,
        envs: &[(&str, &str)],
    ) -> Self {
        let mut command = Command::new(BIN);
        command
            .arg("--config")
            .arg(&config_path)
            .env("HOME", home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for (key, value) in envs {
            command.env(key, value);
        }
        // D247: a service supervisor marker would make the update restart path exit 75
        // instead of the foreground execv; keep test spawns supervisor-free.
        for key in ["XPC_SERVICE_NAME", "INVOCATION_ID", "JOURNAL_STREAM"] {
            command.env_remove(key);
        }
        let mut child = command.spawn().expect("spawn atomic-router");

        let stderr = child.stderr.take().expect("stderr piped");
        let (tx, rx) = mpsc::channel::<String>();
        let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let shared = Arc::clone(&stderr_lines);
        // Keeps draining stderr for the child's whole life into `stderr_lines`, so later
        // logs (WARN lines, panics) are never lost and the child never blocks on the pipe.
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(line.clone());
                let _ = tx.send(line);
            }
        });

        let timeout = ready_timeout();
        let deadline = Instant::now() + timeout;
        let addresses = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "timed out after {timeout:?} waiting for the readiness line \u{2014} set ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS to adjust; stderr:\n{}",
                    self_lines(&stderr_lines)
                );
            }
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(line) => {
                    if let Some(addresses) = parse_readiness(&line) {
                        break addresses;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        std::thread::sleep(Duration::from_millis(20));
                        panic!(
                            "atomic-router exited before readiness ({status}); stderr:\n{}",
                            self_lines(&stderr_lines)
                        );
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = child.try_wait().ok().flatten();
                    panic!(
                        "atomic-router exited before readiness ({status:?}); stderr:\n{}",
                        self_lines(&stderr_lines)
                    );
                }
            }
        };

        let admin_token = std::fs::read_to_string(managed_dir.join("admin.token"))
            .expect("admin.token exists after readiness")
            .trim()
            .to_string();
        let (data_addr, mcp_addr, admin_addr) = addresses;
        Self {
            home,
            managed_dir,
            config_path,
            database_path,
            data_addr,
            mcp_addr,
            admin_addr,
            admin_token,
            stderr_lines,
            child,
        }
    }

    /// The spawned router process id (RSS measurement in the scale benchmark).
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn data_url(&self, path: &str) -> String {
        format!("http://{}{}", self.data_addr, path)
    }

    pub fn mcp_url(&self, path: &str) -> String {
        format!("http://{}{}", self.mcp_addr, path)
    }

    pub fn admin_url(&self, path: &str) -> String {
        format!("http://{}{}", self.admin_addr, path)
    }

    /// All stderr lines the child has written so far.
    pub fn stderr_lines(&self) -> Vec<String> {
        self.stderr_lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn kill(&mut self) {
        terminate_child(&mut self.child, Duration::from_secs(3));
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.kill();
    }
}

fn self_lines(lines: &Arc<Mutex<Vec<String>>>) -> String {
    lines
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .join("\n")
}

/// Gracefully stops a spawned router child: `SIGTERM`, wait up to `grace` for a clean
/// exit, then `SIGKILL`. A clean exit runs the LLVM profile runtime's `atexit` flush, so
/// the router process's coverage is recorded under `cargo llvm-cov` (F1).
pub fn terminate_child(child: &mut Child, grace: Duration) -> std::process::ExitStatus {
    if let Ok(Some(status)) = child.try_wait() {
        return status;
    }
    #[cfg(unix)]
    {
        let pid = child.id();
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        let deadline = Instant::now() + grace;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return status;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    #[cfg(not(unix))]
    let _ = grace;
    let _ = child.kill();
    child.wait().expect("wait for router child")
}
