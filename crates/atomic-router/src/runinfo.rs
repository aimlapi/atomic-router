//! Runtime address file `<managed_dir>/run.json` (D196): the actual bound listener
//! addresses of the running router, written after boot and removed on clean shutdown.
//! `atomic-router connect` and `service status` read it to report live URLs instead of the
//! configured (possibly wrong) addresses.
//!
//! Shape: `{pid, started_at, data: "host:port", mcp, admin, version}`; mode `0600`,
//! written atomically via a temp file + rename.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// File name under `<managed_dir>`.
pub const RUN_FILE_NAME: &str = "run.json";

/// The contents of `<managed_dir>/run.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInfo {
    pub pid: u32,
    /// UTC RFC 3339 timestamp, second precision (`2026-12-25T13:04:03Z`).
    pub started_at: String,
    /// Actual bound `data` listener address (`host:port`), never port 0.
    pub data: String,
    /// Actual bound `mcp` listener address (`host:port`).
    pub mcp: String,
    /// Actual bound `admin` listener address (`host:port`).
    pub admin: String,
    /// Router version (`CARGO_PKG_VERSION`).
    pub version: String,
}

impl RunInfo {
    /// Builds the record for the current process from its bound listener addresses.
    pub fn current(data: SocketAddr, mcp: SocketAddr, admin: SocketAddr) -> Self {
        Self {
            pid: std::process::id(),
            started_at: iso8601_utc(SystemTime::now()),
            data: data.to_string(),
            mcp: mcp.to_string(),
            admin: admin.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

/// Splits `host:port` into a connectable [`SocketAddr`]: wildcard binds (`0.0.0.0`, `::`)
/// map to loopback and hostnames resolve; `None` when the address is unusable.
pub fn socket_addr_of(addr: &str) -> Option<SocketAddr> {
    if let Ok(parsed) = addr.parse::<SocketAddr>() {
        return Some(map_wildcard(parsed));
    }
    addr.to_socket_addrs().ok()?.next().map(map_wildcard)
}

fn map_wildcard(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => {
            SocketAddr::from(([127, 0, 0, 1], v4.port()))
        }
        SocketAddr::V6(v6) if v6.ip().is_unspecified() => {
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], v6.port()))
        }
        other => other,
    }
}

/// `true` when the pid is alive (Unix `kill(pid, 0)`; `EPERM` still means it exists).
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as i32, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
pub fn pid_alive(pid: u32) -> bool {
    pid != 0
}

/// Synchronous `GET /healthz` probe against an admin listener address; `true` on HTTP 200.
/// Short timeouts (connect + read + write) bound the worst case.
pub fn probe_healthz(addr: &str, timeout: Duration) -> bool {
    let Some(target) = socket_addr_of(addr) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&target, timeout) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let host = addr.rsplit_once(':').map(|(host, _)| host).unwrap_or(addr);
    let request = format!("GET /healthz HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if std::io::Write::write_all(&mut stream, request.as_bytes()).is_err() {
        return false;
    }
    let mut response = [0u8; 512];
    let Ok(read) = std::io::Read::read(&mut stream, &mut response) else {
        return false;
    };
    let text = String::from_utf8_lossy(&response[..read]);
    let status_line = text.lines().next().unwrap_or_default();
    status_line.contains(" 200 ")
}

/// The state of `<managed_dir>/run.json`: live only when the file parses, its pid is
/// alive and its admin listener answers `/healthz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunState {
    /// No `run.json` in the managed directory.
    Absent,
    /// The recorded router is alive and answering `/healthz`.
    Live(RunInfo),
    /// `run.json` exists but is unreadable/corrupt, its pid is dead or `/healthz` fails.
    Stale {
        info: Option<RunInfo>,
        reason: String,
    },
}

/// Reads and validates `<managed_dir>/run.json` (500 ms `/healthz` probe).
pub fn inspect(managed_dir: &Path) -> RunState {
    let path = managed_dir.join(RUN_FILE_NAME);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return RunState::Absent,
        Err(error) => {
            return RunState::Stale {
                info: None,
                reason: format!("cannot read {}: {error}", path.display()),
            };
        }
    };
    let info: RunInfo = match serde_json::from_str(&text) {
        Ok(info) => info,
        Err(error) => {
            return RunState::Stale {
                info: None,
                reason: format!("cannot parse {}: {error}", path.display()),
            };
        }
    };
    if !pid_alive(info.pid) {
        return RunState::Stale {
            info: Some(info.clone()),
            reason: format!("recorded pid {} is not running", info.pid),
        };
    }
    if !probe_healthz(&info.admin, Duration::from_millis(500)) {
        return RunState::Stale {
            info: Some(info.clone()),
            reason: format!("{} does not answer /healthz", info.admin),
        };
    }
    RunState::Live(info)
}

/// Writes `<managed_dir>/run.json` atomically with mode `0600` (temp file + rename).
pub fn write(managed_dir: &Path, info: &RunInfo) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(managed_dir)?;
    let path = managed_dir.join(RUN_FILE_NAME);
    let tmp = managed_dir.join(format!(".{RUN_FILE_NAME}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let body = serde_json::to_vec(info)
        .map_err(|error| std::io::Error::other(format!("serialize run.json: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let write_result = file.write_all(&body).and_then(|_| file.write_all(b"\n"));
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
        let _ = file.sync_all();
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        if let Err(error) = std::fs::write(&tmp, &body) {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
    }
    if let Err(error) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

/// Removes `<managed_dir>/run.json` if present (ignores `NotFound`).
pub fn remove(managed_dir: &Path) {
    let _ = std::fs::remove_file(managed_dir.join(RUN_FILE_NAME));
}

/// Removes `run.json` when dropped (clean shutdown / boot failure after the write).
pub struct RunGuard {
    managed_dir: PathBuf,
}

impl RunGuard {
    pub fn new(managed_dir: PathBuf) -> Self {
        Self { managed_dir }
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        remove(&self.managed_dir);
    }
}

/// UTC RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for `time`.
pub fn iso8601_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days since 1970-01-01 → `(year, month, day)` (Howard Hinnant's civil-from-days).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_round_trips_known_timestamps() {
        assert_eq!(iso8601_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        let time = UNIX_EPOCH + Duration::from_secs(1_798_205_043);
        assert_eq!(iso8601_utc(time), "2026-12-25T13:24:03Z");
    }

    #[test]
    fn write_inspect_and_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(inspect(dir.path()), RunState::Absent);
        // A dead admin listener makes it stale.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let admin = listener.local_addr().unwrap().to_string();
        let info = RunInfo {
            pid: std::process::id(),
            started_at: iso8601_utc(SystemTime::now()),
            data: "127.0.0.1:1".to_string(),
            mcp: "127.0.0.1:2".to_string(),
            admin,
            version: "0.3.1".to_string(),
        };
        let path = write(dir.path(), &info).unwrap();
        assert_eq!(path, dir.path().join(RUN_FILE_NAME));
        let parsed: RunInfo =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed, info);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(matches!(inspect(dir.path()), RunState::Stale { .. }));
        remove(dir.path());
        assert_eq!(inspect(dir.path()), RunState::Absent);

        // A dead pid is stale even if the health endpoint answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let admin = listener.local_addr().unwrap().to_string();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 256];
                let _ = std::io::Read::read(&mut stream, &mut buf);
                let _ = std::io::Write::write_all(
                    &mut stream,
                    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\n\r\n{\"status\":\"ok\"}",
                );
            }
        });
        let mut dead = info.clone();
        dead.pid = 4_000_000_000;
        dead.admin = admin;
        write(dir.path(), &dead).unwrap();
        assert!(matches!(inspect(dir.path()), RunState::Stale { .. }));
        let _ = std::net::TcpStream::connect(dead.admin.as_str());
        let _ = handle.join();
    }

    #[test]
    fn guard_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let info = RunInfo {
            pid: 1,
            started_at: "x".to_string(),
            data: "a".to_string(),
            mcp: "b".to_string(),
            admin: "c".to_string(),
            version: "v".to_string(),
        };
        write(dir.path(), &info).unwrap();
        {
            let _guard = RunGuard::new(dir.path().to_path_buf());
            assert!(dir.path().join(RUN_FILE_NAME).is_file());
        }
        assert!(!dir.path().join(RUN_FILE_NAME).exists());
    }
}
