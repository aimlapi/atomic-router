//! Service mode: run `atomic-router` as a login service via macOS launchd (LaunchAgent) or a
//! Linux systemd user unit (D182, D197). The unit runs `atomic-router --config <abs config
//! path>` with the install-time `HOME` and a minimal `PATH` in its environment (so `~` paths
//! resolve to the real config/data), `Umask 0077` and private logs under
//! `~/.atomic-router/logs/`. The macOS launchd label (`com.aimlapi.atomic-router.<8 hex>`)
//! and the Linux systemd user unit name (`atomic-router-<8 hex>.service`) are unique per
//! canonical config path (D197, D234) so parallel/temp-HOME installs coexist; status is
//! verified through `<managed_dir>/run.json` + `/healthz` (D196), not unit presence.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use sha2::{Digest, Sha256};

use crate::runinfo::{self, RunState};

/// Prefix of the launchd label; the label appends `.<8 hex of the canonical config path>`.
pub const SERVICE_LABEL_PREFIX: &str = "com.aimlapi.atomic-router";
/// The pre-D197 fixed launchd label (one per user); `service install` migrates it to the
/// per-config label and `service uninstall` removes it.
pub const LEGACY_SERVICE_LABEL: &str = "com.aimlapi.atomic-router";
/// Prefix of the per-config systemd user unit name; the name appends
/// `-<8 hex chars of the canonical config path>.service` (D234).
pub const SYSTEMD_UNIT_PREFIX: &str = "atomic-router";
/// The pre-D234 fixed systemd user unit (one per user); `service install` migrates it to
/// the per-config unit and `service uninstall` removes it.
pub const LEGACY_SYSTEMD_UNIT_NAME: &str = "atomic-router.service";
/// Fixed `PATH` for the service environment (launchd/systemd do not inherit the shell's).
pub const SERVICE_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// `atomic-router service <action>` (D182).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Status,
    Start,
    Stop,
    Restart,
}

/// Runs a service action. Every action resolves the effective `--config` the same way as
/// the router itself (`Install` first writes the embedded default config when missing) so
/// the unit path, launchd label and managed dir (`run.json`) belong to this install.
pub fn run(action: ServiceAction, cli_config: Option<PathBuf>) -> anyhow::Result<()> {
    let home = home_dir()?;
    match atomic_router_config::bootstrap::load(cli_config.as_deref(), &home) {
        Ok(resolved) => {
            let config_path = absolute_path(&resolved.config_path)?;
            let managed_dir = absolute_path(&resolved.managed_dir)?;
            platform_run(action, &home, &config_path, &managed_dir)
        }
        Err(error) => {
            // D242: a syntactically invalid config must not hide service state or block
            // installing a unit (the router itself then reports the config error in its
            // log). `status` and `install` proceed best-effort with a warning and the
            // default `$HOME/.atomic-router` managed dir; other actions still fail.
            let config_path = atomic_router_config::bootstrap::effective_config_path(
                cli_config.as_deref(),
                &home,
            );
            let config_path = absolute_path(&config_path)?;
            let managed_dir = absolute_path(&home.join(".atomic-router"))?;
            match action {
                ServiceAction::Status | ServiceAction::Install => {
                    eprintln!(
                        "warning: config error: {error:#}; using default managed directory {}",
                        managed_dir.display()
                    );
                    platform_run(action, &home, &config_path, &managed_dir)
                }
                _ => Err(error.into()),
            }
        }
    }
}

/// `~/.atomic-router/logs`: service stdout/stderr logs (D182).
pub fn log_dir(home: &Path) -> PathBuf {
    home.join(".atomic-router").join("logs")
}

/// First 8 hex chars of SHA-256 over the canonical config path (D197, D234): the shared
/// suffix of the launchd label and the systemd unit name.
fn config_hash(config: &Path) -> String {
    let canonical = std::fs::canonicalize(config).unwrap_or_else(|_| absolute_path_lossy(config));
    let digest = Sha256::digest(canonical.to_string_lossy().as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// The launchd label for an install: `com.aimlapi.atomic-router.<8hex>` where the hash is
/// the first 8 hex chars of SHA-256 over the canonical config path (D197). Two installs with
/// different config paths/HOMEs get different labels and plists and never collide.
pub fn service_label(config: &Path) -> String {
    format!("{SERVICE_LABEL_PREFIX}.{}", &config_hash(config)[..8])
}

/// The per-config systemd user unit name: `atomic-router-<8 hex>.service`, the Linux
/// counterpart of the launchd label (D234).
pub fn systemd_unit_name(config: &Path) -> String {
    format!(
        "{SYSTEMD_UNIT_PREFIX}-{}.service",
        &config_hash(config)[..8]
    )
}

/// `~/Library/LaunchAgents/<label>.plist` (macOS).
pub fn launch_agent_path(home: &Path, config: &Path) -> PathBuf {
    home.join("Library")
        .join("LaunchAgents")
        .join(format!("{}.plist", service_label(config)))
}

/// `~/.config/systemd/user/<per-config unit name>` (Linux, D234).
pub fn systemd_unit_path(home: &Path, config: &Path) -> PathBuf {
    home.join(".config")
        .join("systemd")
        .join("user")
        .join(systemd_unit_name(config))
}

/// `~/.config/systemd/user/atomic-router.service`: the pre-D234 fixed unit path.
pub fn legacy_systemd_unit_path(home: &Path) -> PathBuf {
    home.join(".config")
        .join("systemd")
        .join("user")
        .join(LEGACY_SYSTEMD_UNIT_NAME)
}

/// The macOS LaunchAgent plist: Label, `ProgramArguments = [exe, --config, config]`,
/// `EnvironmentVariables` (`HOME=<install-time HOME>`, `PATH=/usr/bin:/bin:/usr/sbin:/sbin`),
/// `Umask 0077` (integer 63), `RunAtLoad`, `KeepAlive`, `StandardOutPath`/`StandardErrorPath`
/// (D182, D197, D199).
pub fn launch_agent_plist(
    exe: &Path,
    config: &Path,
    home: &Path,
    out_log: &Path,
    err_log: &Path,
) -> String {
    let label = xml_escape(&service_label(config));
    let exe = xml_escape(&exe.to_string_lossy());
    let config = xml_escape(&config.to_string_lossy());
    let home = xml_escape(&home.to_string_lossy());
    let out_log = xml_escape(&out_log.to_string_lossy());
    let err_log = xml_escape(&err_log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>--config</string>
    <string>{config}</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>{home}</string>
    <key>PATH</key>
    <string>{SERVICE_PATH}</string>
  </dict>
  <key>Umask</key>
  <integer>63</integer>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#
    )
}

/// The Linux systemd user unit: `ExecStart=<exe> --config <config>`, `Restart=on-failure`,
/// `Umask=0077`, `Environment` HOME/PATH, `WantedBy=default.target`, output appended to
/// `log` (D182, D197, D199).
pub fn systemd_unit(exe: &Path, config: &Path, home: &Path, log: &Path) -> String {
    let exe = systemd_arg(&exe.to_string_lossy());
    let config = systemd_arg(&config.to_string_lossy());
    let log = systemd_arg(&log.to_string_lossy());
    let home_env = systemd_arg(&format!("HOME={}", home.to_string_lossy()));
    let path_env = systemd_arg(&format!("PATH={SERVICE_PATH}"));
    format!(
        "[Unit]
Description=atomic-router - local router for everything an agent needs
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
Environment={home_env}
Environment={path_env}
ExecStart={exe} --config {config}
Restart=on-failure
RestartSec=2
UMask=0077
StandardOutput=append:{log}
StandardError=append:{log}

[Install]
WantedBy=default.target
"
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Escapes one `ExecStart`/`StandardOutput`/`Environment` argument for systemd: `%`
/// specifiers are doubled, backslash and double quote escaped, and arguments with
/// whitespace quoted.
fn systemd_arg(value: &str) -> String {
    let escaped = value
        .replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    if escaped.chars().any(char::is_whitespace) {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

fn home_dir() -> anyhow::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is not set"))
}

fn absolute_path(path: &Path) -> anyhow::Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("resolve current directory")?
            .join(path)
    };
    Ok(std::fs::canonicalize(&joined).unwrap_or(joined))
}

fn absolute_path_lossy(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn current_exe() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe().context("resolve current executable path")?;
    Ok(std::fs::canonicalize(&exe).unwrap_or(exe))
}

#[cfg(target_os = "macos")]
fn path_str(path: &Path) -> anyhow::Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("path is not valid UTF-8: {}", path.display()))
}

#[cfg(target_os = "macos")]
fn current_uid() -> anyhow::Result<String> {
    run_ok("id", &["-u"]).context("resolve current user id")
}

fn command_output(program: &str, args: &[&str]) -> anyhow::Result<Output> {
    Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to run {program}"))
}

fn run_ok(program: &str, args: &[&str]) -> anyhow::Result<String> {
    let output = command_output(program, args)?;
    if !output.status.success() {
        bail!(
            "{program} {} failed ({}): {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(target_os = "linux")]
fn run_status(program: &str, args: &[&str]) -> bool {
    command_output(program, args)
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn write_unit(path: &Path, contents: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(contents.as_bytes())?;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(not(unix))]
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(contents.as_bytes())?;
        }
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("write {}", tmp.display()));
    }
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error)
            .with_context(|| format!("rename {} to {}", tmp.display(), path.display()));
    }
    Ok(())
}

/// D199: creates the log directory `0700` and ensures each log file exists `0600`.
fn ensure_private_logs(logs: &Path, files: &[&Path]) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::create_dir_all(logs).with_context(|| format!("create {}", logs.display()))?;
        let _ = std::fs::set_permissions(logs, std::fs::Permissions::from_mode(0o700));
        for file in files {
            let opened = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(file)
                .with_context(|| format!("create {}", file.display()))?;
            drop(opened);
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("chmod {}", file.display()))?;
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(logs).with_context(|| format!("create {}", logs.display()))?;
        for file in files {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .with_context(|| format!("create {}", file.display()))?;
        }
    }
    Ok(())
}

fn yesno(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn tail_lines(path: &Path, count: usize) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .rev()
        .take(count)
        .map(str::to_string)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if lines.is_empty() { None } else { Some(lines) }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn same_path(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Prints the `note:`/`log:`/`last log lines:` block when a loaded service is not
/// answering (crash loop) or a foreground router is serving without the service.
fn print_run_notes(loaded: bool, loaded_word: &str, live: bool, state: &RunState, log_path: &Path) {
    if loaded && !live {
        let reason = match state {
            RunState::Stale { reason, .. } => reason.clone(),
            RunState::Absent => {
                "no run.json (the process has not finished booting or exited)".to_string()
            }
            RunState::Live(_) => String::new(),
        };
        println!(
            "note: the {loaded_word} is loaded but the router is not answering ({reason}); it may be crash-looping."
        );
        println!("log: {}", log_path.display());
        if let Some(lines) = tail_lines(log_path, 5) {
            println!("last log lines:");
            for line in lines {
                println!("  {line}");
            }
        }
    }
    if live && !loaded {
        println!(
            "note: the router is answering but not from the {loaded_word} (started in the foreground?)"
        );
    }
}

fn platform_run(
    action: ServiceAction,
    home: &Path,
    config: &Path,
    managed_dir: &Path,
) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::run(action, home, config, managed_dir)
    }
    #[cfg(target_os = "linux")]
    {
        linux::run(action, home, config, managed_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (action, home, config, managed_dir);
        bail!(
            "service mode is supported on macOS (launchd) and Linux (systemd user units), not {}",
            std::env::consts::OS
        )
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    pub fn run(
        action: ServiceAction,
        home: &Path,
        config: &Path,
        managed_dir: &Path,
    ) -> anyhow::Result<()> {
        match action {
            ServiceAction::Install => install(home, config),
            ServiceAction::Uninstall => uninstall(home, config),
            ServiceAction::Status => status(home, config, managed_dir),
            ServiceAction::Start => start(home, config, managed_dir),
            ServiceAction::Stop => stop(home, config),
            ServiceAction::Restart => restart(home, config),
        }
    }

    fn launch_domain() -> anyhow::Result<String> {
        Ok(format!("gui/{}", current_uid()?))
    }

    fn service_target(label: &str) -> anyhow::Result<String> {
        Ok(format!("{}/{label}", launch_domain()?))
    }

    fn legacy_plist_path(home: &Path) -> PathBuf {
        home.join("Library")
            .join("LaunchAgents")
            .join(format!("{LEGACY_SERVICE_LABEL}.plist"))
    }

    /// The legacy fixed-label plist: `(path, loaded_by_this_home, loaded_by_anyone)`.
    fn legacy_state(home: &Path) -> anyhow::Result<(PathBuf, bool, bool)> {
        let legacy = legacy_plist_path(home);
        let target = service_target(LEGACY_SERVICE_LABEL)?;
        let loaded_path = loaded_plist_path(&target);
        let loaded_by_us = loaded_path
            .as_deref()
            .is_some_and(|path| same_path(Path::new(path), &legacy));
        let loaded_any = is_loaded(&target);
        Ok((legacy, loaded_by_us, loaded_any))
    }

    fn restore_legacy(
        legacy: &Path,
        old_legacy: Option<&[u8]>,
        was_loaded: bool,
    ) -> anyhow::Result<()> {
        if old_legacy.is_none() && !was_loaded {
            return Ok(());
        }
        let target = service_target(LEGACY_SERVICE_LABEL)?;
        let _ = run_ok("launchctl", &["bootout", &target]);
        let _ = wait_until(|| !is_loaded(&target), Duration::from_secs(5));
        match old_legacy {
            Some(bytes) => {
                write_unit(legacy, &String::from_utf8_lossy(bytes))?;
                if was_loaded {
                    bootstrap_job(legacy, &target)?;
                    let _ = run_ok("launchctl", &["enable", &target]);
                    kickstart_job(&target)?;
                }
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn launchctl_print(target: &str) -> Option<String> {
        command_output("launchctl", &["print", target])
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn is_loaded(target: &str) -> bool {
        launchctl_print(target).is_some()
    }

    fn loaded_plist_path(target: &str) -> Option<String> {
        let text = launchctl_print(target)?;
        text.lines().find_map(|line| {
            line.trim()
                .strip_prefix("path = ")
                .map(|value| value.trim().to_string())
        })
    }

    fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if predicate() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Boots a unit out (if loaded) and waits until launchd no longer reports the job.
    fn unload_job(target: &str, plist: &Path) -> anyhow::Result<()> {
        if !is_loaded(target) {
            return Ok(());
        }
        if run_ok("launchctl", &["bootout", target]).is_err() {
            let _ = run_ok("launchctl", &["unload", "-w", path_str(plist)?]);
        }
        if wait_until(|| !is_loaded(target), Duration::from_secs(5)) {
            return Ok(());
        }
        let _ = run_ok("launchctl", &["bootout", target]);
        if wait_until(|| !is_loaded(target), Duration::from_secs(3)) {
            return Ok(());
        }
        bail!("could not unload launchd job {target}: `launchctl bootout` did not take effect")
    }

    fn bootstrap_once(domain: &str, plist: &Path) -> anyhow::Result<()> {
        match run_ok("launchctl", &["bootstrap", domain, path_str(plist)?]) {
            Ok(_) => Ok(()),
            Err(bootstrap_error) => run_ok("launchctl", &["load", "-w", path_str(plist)?])
                .map(|_| ())
                .map_err(|load_error| {
                    anyhow!("bootstrap failed ({bootstrap_error}); load -w failed ({load_error})")
                }),
        }
    }

    /// Bootstraps the plist, retrying once after unloading when the job is already loaded
    /// or launchd races (`bootstrap` then `print`); verifies the job is loaded.
    fn bootstrap_job(plist: &Path, target: &str) -> anyhow::Result<()> {
        let domain = launch_domain()?;
        let first = bootstrap_once(&domain, plist);
        if is_loaded(target) {
            return Ok(());
        }
        let _ = run_ok("launchctl", &["bootout", target]);
        let _ = wait_until(|| !is_loaded(target), Duration::from_secs(3));
        let second = bootstrap_once(&domain, plist);
        if is_loaded(target) {
            return Ok(());
        }
        second.map_err(|error| {
            anyhow!(
                "could not load launchd job {target} from {}: {error} (first attempt: {})",
                plist.display(),
                first
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "succeeded but job not loaded".to_string())
            )
        })?;
        if is_loaded(target) {
            Ok(())
        } else {
            bail!(
                "launchd job {target} is not reported by `launchctl print` after bootstrap from {}",
                plist.display()
            )
        }
    }

    /// `kickstart -k` with backoff retries (launchd can momentarily fail with
    /// `Could not find service` right after `bootstrap`).
    fn kickstart_job(target: &str) -> anyhow::Result<()> {
        let delays = [100u64, 250, 500, 1000, 2000];
        let mut last = String::new();
        for (index, delay) in delays.iter().enumerate() {
            match run_ok("launchctl", &["kickstart", "-k", target]) {
                Ok(_) => {
                    if is_loaded(target) {
                        return Ok(());
                    }
                    last = "launchd job not loaded after kickstart".to_string();
                }
                Err(error) => last = error.to_string(),
            }
            if index + 1 < delays.len() {
                std::thread::sleep(Duration::from_millis(*delay));
            }
        }
        bail!(
            "launchctl kickstart -k {target} failed after {} attempts: {last}",
            delays.len()
        )
    }

    /// Restores the previous plist/job after a failed install: writes the old plist back
    /// and, when it was loaded before, bootstraps and kickstarts it again.
    fn restore_previous(
        plist: &Path,
        target: &str,
        old_plist: Option<&[u8]>,
        was_loaded: bool,
    ) -> anyhow::Result<()> {
        let _ = run_ok("launchctl", &["bootout", target]);
        let _ = wait_until(|| !is_loaded(target), Duration::from_secs(5));
        match old_plist {
            Some(bytes) => {
                write_unit(plist, &String::from_utf8_lossy(bytes))?;
                if was_loaded {
                    bootstrap_job(plist, target)?;
                    let _ = run_ok("launchctl", &["enable", target]);
                    kickstart_job(target)?;
                }
                Ok(())
            }
            None => {
                let _ = std::fs::remove_file(plist);
                Ok(())
            }
        }
    }

    fn install(home: &Path, config: &Path) -> anyhow::Result<()> {
        let exe = current_exe()?;
        let label = service_label(config);
        let target = service_target(&label)?;
        let logs = log_dir(home);
        let out_log = logs.join("atomic-router.out.log");
        let err_log = logs.join("atomic-router.err.log");
        let plist = launch_agent_path(home, config);
        let old_plist = std::fs::read(&plist).ok();
        let was_loaded = is_loaded(&target);
        let (legacy, legacy_loaded, legacy_loaded_any) = legacy_state(home)?;
        let legacy_existed = legacy.is_file();
        let old_legacy = std::fs::read(&legacy).ok();
        let legacy_target = service_target(LEGACY_SERVICE_LABEL)?;
        ensure_private_logs(&logs, &[&out_log, &err_log])?;
        write_unit(
            &plist,
            &launch_agent_plist(&exe, config, home, &out_log, &err_log),
        )?;
        let attempt = (|| -> anyhow::Result<()> {
            unload_job(&target, &plist)?;
            // Migrate the pre-D197 fixed label: boot it out so the old job does not keep
            // the configured ports or the database.
            if legacy_loaded {
                unload_job(&legacy_target, &legacy)?;
            }
            bootstrap_job(&plist, &target)?;
            let _ = run_ok("launchctl", &["enable", &target]);
            kickstart_job(&target)?;
            if !is_loaded(&target) {
                bail!("launchd job {target} is not loaded after kickstart");
            }
            Ok(())
        })();
        match attempt {
            Ok(()) => {
                if legacy_existed {
                    let _ = std::fs::remove_file(&legacy);
                    println!("migrated legacy launchd unit: {}", legacy.display());
                }
                if legacy_loaded_any
                    && !legacy_loaded
                    && let Some(path) = loaded_plist_path(&legacy_target)
                {
                    println!(
                        "warning: launchd job {LEGACY_SERVICE_LABEL} is still loaded from {path} (another install); left untouched"
                    );
                }
                println!("installed: {}", plist.display());
                println!("started: {label}");
                println!("config: {}", config.display());
                println!("logs: {}", logs.display());
                println!("uninstall: atomic-router service uninstall");
                Ok(())
            }
            Err(error) => {
                let restore = restore_previous(&plist, &target, old_plist.as_deref(), was_loaded)
                    .and_then(|()| restore_legacy(&legacy, old_legacy.as_deref(), legacy_loaded));
                match restore {
                    Ok(()) => Err(anyhow!(
                        "service install failed: {error:#}; restored the previous service state"
                    )),
                    Err(restore_error) => Err(anyhow!(
                        "service install failed: {error:#}; restoring the previous service state failed: {restore_error:#}"
                    )),
                }
            }
        }
    }

    fn uninstall(home: &Path, config: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home, config);
        let label = service_label(config);
        let target = service_target(&label)?;
        let installed = plist.is_file();
        let loaded = is_loaded(&target);
        let (legacy, legacy_loaded, _) = legacy_state(home)?;
        let legacy_existed = legacy.is_file();
        if !installed && !loaded && !legacy_existed && !legacy_loaded {
            println!("installed: no ({})", plist.display());
            return Ok(());
        }
        if loaded {
            unload_job(&target, &plist)?;
        }
        if legacy_loaded {
            let legacy_target = service_target(LEGACY_SERVICE_LABEL)?;
            unload_job(&legacy_target, &legacy)?;
        }
        if plist.is_file() {
            std::fs::remove_file(&plist).with_context(|| format!("remove {}", plist.display()))?;
        }
        if legacy_existed {
            std::fs::remove_file(&legacy)
                .with_context(|| format!("remove {}", legacy.display()))?;
            println!("uninstalled (legacy): {}", legacy.display());
        }
        println!("uninstalled: {}", plist.display());
        println!(
            "config and data kept: {}",
            home.join(".atomic-router").display()
        );
        Ok(())
    }

    fn status(home: &Path, config: &Path, managed_dir: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home, config);
        let label = service_label(config);
        let target = service_target(&label)?;
        let installed = plist.is_file();
        let loaded = is_loaded(&target);
        let state = runinfo::inspect(managed_dir);
        let live = matches!(state, RunState::Live(_));
        println!("service: {label} (launchd)");
        println!("unit: {}", plist.display());
        println!("installed: {}", yesno(installed));
        println!("loaded: {}", yesno(loaded));
        println!("running: {}", yesno(live));
        if let RunState::Live(info) = &state {
            println!(
                "addresses: data={} mcp={} admin={}",
                info.data, info.mcp, info.admin
            );
            println!(
                "admin_ui: {}/",
                atomic_router_control::connect::http_base_from_str(&info.admin)
            );
        }
        println!("logs: {}", log_dir(home).display());
        if loaded
            && let Some(loaded_path) = loaded_plist_path(&target)
            && !same_path(Path::new(&loaded_path), &plist)
        {
            println!(
                "warning: loaded launchd job {label} uses {loaded_path}, not this install's unit {}",
                plist.display()
            );
        }
        let (legacy, legacy_loaded, legacy_loaded_any) = legacy_state(home)?;
        if legacy_loaded_any {
            if legacy_loaded {
                println!(
                    "warning: legacy launchd job {LEGACY_SERVICE_LABEL} is loaded from {}; run `atomic-router service install` to migrate it to the per-config label",
                    legacy.display()
                );
            } else if let Some(path) = loaded_plist_path(&service_target(LEGACY_SERVICE_LABEL)?) {
                println!(
                    "warning: launchd job {LEGACY_SERVICE_LABEL} is loaded from {path} (another install)"
                );
            }
        }
        print_run_notes(
            loaded,
            "service",
            live,
            &state,
            &log_dir(home).join("atomic-router.err.log"),
        );
        Ok(())
    }

    fn start(home: &Path, config: &Path, managed_dir: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home, config);
        ensure_installed(&plist)?;
        let label = service_label(config);
        let target = service_target(&label)?;
        let live = matches!(runinfo::inspect(managed_dir), RunState::Live(_));
        if is_loaded(&target) {
            if live {
                println!("running: yes ({label})");
                return Ok(());
            }
            kickstart_job(&target).context("start the launchd service")?;
            println!("started: {label}");
            return Ok(());
        }
        bootstrap_job(&plist, &target)?;
        let _ = run_ok("launchctl", &["enable", &target]);
        kickstart_job(&target).context("start the launchd service")?;
        println!("started: {label}");
        Ok(())
    }

    fn stop(home: &Path, config: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home, config);
        ensure_installed(&plist)?;
        let label = service_label(config);
        let target = service_target(&label)?;
        if !is_loaded(&target) {
            println!("running: no ({label})");
            return Ok(());
        }
        unload_job(&target, &plist)?;
        println!("stopped: {label}");
        Ok(())
    }

    fn restart(home: &Path, config: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home, config);
        ensure_installed(&plist)?;
        let label = service_label(config);
        let target = service_target(&label)?;
        if is_loaded(&target) {
            match kickstart_job(&target) {
                Ok(()) => {
                    println!("restarted: {label}");
                    return Ok(());
                }
                Err(kickstart_error) => {
                    // Fall back to a clean bootout + bootstrap (RunAtLoad starts it), and if
                    // that fails try to bring the previous job back.
                    let fallback = (|| -> anyhow::Result<()> {
                        unload_job(&target, &plist)?;
                        bootstrap_job(&plist, &target)?;
                        let _ = run_ok("launchctl", &["enable", &target]);
                        kickstart_job(&target)?;
                        Ok(())
                    })();
                    match fallback {
                        Ok(()) => {
                            println!("restarted: {label}");
                            return Ok(());
                        }
                        Err(error) => {
                            let _ = bootstrap_job(&plist, &target);
                            let _ = kickstart_job(&target);
                            return Err(anyhow!(
                                "service restart failed: {kickstart_error:#}; {error:#}"
                            ));
                        }
                    }
                }
            }
        }
        bootstrap_job(&plist, &target)?;
        let _ = run_ok("launchctl", &["enable", &target]);
        kickstart_job(&target).context("start the launchd service")?;
        println!("restarted: {label}");
        Ok(())
    }

    fn ensure_installed(plist: &Path) -> anyhow::Result<()> {
        if !plist.is_file() {
            bail!(
                "service is not installed ({}); run `atomic-router service install`",
                plist.display()
            );
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    pub fn run(
        action: ServiceAction,
        home: &Path,
        config: &Path,
        managed_dir: &Path,
    ) -> anyhow::Result<()> {
        match action {
            ServiceAction::Install => install(home, config),
            ServiceAction::Uninstall => uninstall(home, config),
            ServiceAction::Status => status(home, config, managed_dir),
            ServiceAction::Start => start(home, config),
            ServiceAction::Stop => stop(home, config),
            ServiceAction::Restart => restart(home, config),
        }
    }

    fn systemctl(args: &[&str]) -> anyhow::Result<String> {
        let mut full = vec!["--user"];
        full.extend_from_slice(args);
        run_ok("systemctl", &full)
    }

    fn is_active(unit_name: &str) -> bool {
        run_status("systemctl", &["--user", "is-active", "--quiet", unit_name])
    }

    /// `FragmentPath` of a loaded unit (`systemctl --user show -p FragmentPath <unit>`);
    /// None when the unit is not loaded or the query fails.
    fn loaded_fragment_path(unit_name: &str) -> Option<String> {
        let output = run_ok(
            "systemctl",
            &["--user", "show", "-p", "FragmentPath", unit_name],
        )
        .ok()?;
        output
            .lines()
            .find_map(|line| line.strip_prefix("FragmentPath="))
            .map(str::to_string)
            .filter(|path| !path.is_empty())
    }

    fn install(home: &Path, config: &Path) -> anyhow::Result<()> {
        let exe = current_exe()?;
        let logs = log_dir(home);
        let log = logs.join("atomic-router.log");
        ensure_private_logs(&logs, &[&log])?;
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        let legacy = legacy_systemd_unit_path(home);
        let old_unit = std::fs::read_to_string(&unit).ok();
        let legacy_existed = legacy.is_file();
        let old_legacy = std::fs::read_to_string(&legacy).ok();
        let was_active = is_active(&unit_name);
        let legacy_was_active = legacy_existed && is_active(LEGACY_SYSTEMD_UNIT_NAME);
        write_unit(&unit, &systemd_unit(&exe, config, home, &log))?;
        systemctl(&["daemon-reload"]).context("systemctl --user daemon-reload")?;
        // Migrate the pre-D234 fixed unit so it cannot keep the ports or the database.
        if legacy_existed {
            let _ = systemctl(&["disable", "--now", LEGACY_SYSTEMD_UNIT_NAME]);
            if let Err(error) = std::fs::remove_file(&legacy) {
                return Err(error).with_context(|| format!("remove {}", legacy.display()));
            }
        }
        if let Err(error) = systemctl(&["enable", "--now", &unit_name]) {
            let restored = (|| -> anyhow::Result<()> {
                match &old_unit {
                    Some(contents) => {
                        write_unit(&unit, contents)?;
                        if was_active {
                            let _ = systemctl(&["start", &unit_name]);
                        }
                    }
                    None => {
                        let _ = std::fs::remove_file(&unit);
                    }
                }
                if let Some(contents) = &old_legacy {
                    write_unit(&legacy, contents)?;
                    if legacy_was_active {
                        let _ = systemctl(&["start", LEGACY_SYSTEMD_UNIT_NAME]);
                    }
                }
                let _ = systemctl(&["daemon-reload"]);
                Ok(())
            })();
            return match restored {
                Ok(()) => Err(anyhow!(
                    "service install failed: {error:#}; restored the previous service state"
                )),
                Err(restore_error) => Err(anyhow!(
                    "service install failed: {error:#}; restoring the previous service state failed: {restore_error:#}"
                )),
            };
        }
        if legacy_existed {
            println!("migrated legacy systemd unit: {}", legacy.display());
        }
        println!("installed: {}", unit.display());
        println!("started: {unit_name}");
        println!("config: {}", config.display());
        println!("logs: {}", logs.display());
        println!(
            "hint: run `loginctl enable-linger $USER` to keep the service running without logging in"
        );
        println!("uninstall: atomic-router service uninstall");
        Ok(())
    }

    fn uninstall(home: &Path, config: &Path) -> anyhow::Result<()> {
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        let legacy = legacy_systemd_unit_path(home);
        let installed = unit.is_file();
        let legacy_existed = legacy.is_file();
        let legacy_active = legacy_existed && is_active(LEGACY_SYSTEMD_UNIT_NAME);
        if !installed && !legacy_existed && !legacy_active {
            println!("installed: no ({})", unit.display());
            return Ok(());
        }
        if installed || is_active(&unit_name) {
            let _ = systemctl(&["disable", "--now", &unit_name]);
        }
        if unit.is_file() {
            std::fs::remove_file(&unit).with_context(|| format!("remove {}", unit.display()))?;
        }
        if legacy_existed || legacy_active {
            let _ = systemctl(&["disable", "--now", LEGACY_SYSTEMD_UNIT_NAME]);
        }
        if legacy_existed {
            std::fs::remove_file(&legacy)
                .with_context(|| format!("remove {}", legacy.display()))?;
            println!("uninstalled (legacy): {}", legacy.display());
        }
        let _ = systemctl(&["daemon-reload"]);
        println!("uninstalled: {}", unit.display());
        println!(
            "config and data kept: {}",
            home.join(".atomic-router").display()
        );
        Ok(())
    }

    fn status(home: &Path, config: &Path, managed_dir: &Path) -> anyhow::Result<()> {
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        let installed = unit.is_file();
        let loaded = is_active(&unit_name);
        let state = runinfo::inspect(managed_dir);
        let live = matches!(state, RunState::Live(_));
        println!("service: {unit_name} (systemd user unit)");
        println!("unit: {}", unit.display());
        println!("installed: {}", yesno(installed));
        println!("loaded: {}", yesno(loaded));
        println!("running: {}", yesno(live));
        if let RunState::Live(info) = &state {
            println!(
                "addresses: data={} mcp={} admin={}",
                info.data, info.mcp, info.admin
            );
            println!(
                "admin_ui: {}/",
                atomic_router_control::connect::http_base_from_str(&info.admin)
            );
        }
        println!("logs: {}", log_dir(home).display());
        if loaded
            && let Some(loaded_path) = loaded_fragment_path(&unit_name)
            && !same_path(Path::new(&loaded_path), &unit)
        {
            println!(
                "warning: loaded systemd unit {unit_name} uses {loaded_path}, not this install's unit {}",
                unit.display()
            );
        }
        let legacy = legacy_systemd_unit_path(home);
        let legacy_loaded = is_active(LEGACY_SYSTEMD_UNIT_NAME);
        if legacy.is_file() || legacy_loaded {
            println!(
                "warning: legacy systemd unit {LEGACY_SYSTEMD_UNIT_NAME} is present at {}; run `atomic-router service install` to migrate it to the per-config unit",
                legacy.display()
            );
        }
        print_run_notes(
            loaded,
            "service",
            live,
            &state,
            &log_dir(home).join("atomic-router.log"),
        );
        Ok(())
    }

    fn start(home: &Path, config: &Path) -> anyhow::Result<()> {
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        ensure_installed(&unit)?;
        systemctl(&["start", &unit_name]).context("systemctl --user start")?;
        println!("started: {unit_name}");
        Ok(())
    }

    fn stop(home: &Path, config: &Path) -> anyhow::Result<()> {
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        ensure_installed(&unit)?;
        systemctl(&["stop", &unit_name]).context("systemctl --user stop")?;
        println!("stopped: {unit_name}");
        Ok(())
    }

    fn restart(home: &Path, config: &Path) -> anyhow::Result<()> {
        let unit_name = systemd_unit_name(config);
        let unit = systemd_unit_path(home, config);
        ensure_installed(&unit)?;
        systemctl(&["restart", &unit_name]).context("systemctl --user restart")?;
        println!("restarted: {unit_name}");
        Ok(())
    }

    fn ensure_installed(unit: &Path) -> anyhow::Result<()> {
        if !unit.is_file() {
            bail!(
                "service is not installed ({}); run `atomic-router service install`",
                unit.display()
            );
        }
        Ok(())
    }
}
