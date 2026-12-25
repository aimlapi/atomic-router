//! Service mode: run `atomic-router` as a login service via macOS launchd (LaunchAgent) or a
//! Linux systemd user unit (D182). The unit runs `atomic-router --config <abs config>`; logs
//! live under `~/.atomic-router/logs/`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, anyhow, bail};

/// The launchd label; also the LaunchAgent plist file stem.
pub const SERVICE_LABEL: &str = "com.aimlapi.atomic-router";
/// The systemd user unit name.
pub const SYSTEMD_UNIT_NAME: &str = "atomic-router.service";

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

/// Runs a service action. `Install` ensures the boot config exists first (the embedded
/// default is written when absent) and stores its absolute path in the unit; every action
/// resolves `--config` the same way as the router itself.
pub fn run(action: ServiceAction, cli_config: Option<PathBuf>) -> anyhow::Result<()> {
    let home = home_dir()?;
    let config_path = if action == ServiceAction::Install {
        let resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)?;
        absolute_path(&resolved.config_path)?
    } else {
        PathBuf::new()
    };
    platform_run(action, &home, &config_path)
}

/// `~/.atomic-router/logs`: service stdout/stderr logs (D182).
pub fn log_dir(home: &Path) -> PathBuf {
    home.join(".atomic-router").join("logs")
}

/// `~/Library/LaunchAgents/com.aimlapi.atomic-router.plist` (macOS).
pub fn launch_agent_path(home: &Path) -> PathBuf {
    home.join("Library")
        .join("LaunchAgents")
        .join(format!("{SERVICE_LABEL}.plist"))
}

/// `~/.config/systemd/user/atomic-router.service` (Linux).
pub fn systemd_unit_path(home: &Path) -> PathBuf {
    home.join(".config")
        .join("systemd")
        .join("user")
        .join(SYSTEMD_UNIT_NAME)
}

/// The macOS LaunchAgent plist: Label, `ProgramArguments = [exe, --config, config]`,
/// `RunAtLoad`, `KeepAlive`, `StandardOutPath`/`StandardErrorPath` (D182).
pub fn launch_agent_plist(exe: &Path, config: &Path, out_log: &Path, err_log: &Path) -> String {
    let exe = xml_escape(&exe.to_string_lossy());
    let config = xml_escape(&config.to_string_lossy());
    let out_log = xml_escape(&out_log.to_string_lossy());
    let err_log = xml_escape(&err_log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{SERVICE_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>--config</string>
    <string>{config}</string>
  </array>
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
/// `WantedBy=default.target`, output appended to `log` (D182).
pub fn systemd_unit(exe: &Path, config: &Path, log: &Path) -> String {
    let exe = systemd_arg(&exe.to_string_lossy());
    let config = systemd_arg(&config.to_string_lossy());
    let log = systemd_arg(&log.to_string_lossy());
    format!(
        "[Unit]
Description=atomic-router - local router for everything an agent needs
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart={exe} --config {config}
Restart=on-failure
RestartSec=2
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

/// Escapes one `ExecStart`/`StandardOutput` argument for systemd: `%` specifiers are
/// doubled, backslash and double quote escaped, and arguments with whitespace quoted.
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

fn run_status(program: &str, args: &[&str]) -> bool {
    command_output(program, args)
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn write_unit(path: &Path, contents: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .with_context(|| format!("rename {} to {}", tmp.display(), path.display()))?;
    Ok(())
}

fn platform_run(action: ServiceAction, home: &Path, config: &Path) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::run(action, home, config)
    }
    #[cfg(target_os = "linux")]
    {
        linux::run(action, home, config)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (action, home, config);
        bail!(
            "service mode is supported on macOS (launchd) and Linux (systemd user units), not {}",
            std::env::consts::OS
        )
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    pub fn run(action: ServiceAction, home: &Path, config: &Path) -> anyhow::Result<()> {
        match action {
            ServiceAction::Install => install(home, config),
            ServiceAction::Uninstall => uninstall(home),
            ServiceAction::Status => status(home),
            ServiceAction::Start => start(home),
            ServiceAction::Stop => stop(home),
            ServiceAction::Restart => restart(home),
        }
    }

    fn launch_domain() -> anyhow::Result<String> {
        Ok(format!("gui/{}", current_uid()?))
    }

    fn service_target() -> anyhow::Result<String> {
        Ok(format!("{}/{SERVICE_LABEL}", launch_domain()?))
    }

    fn is_running() -> bool {
        match service_target() {
            Ok(target) => run_status("launchctl", &["print", &target]),
            Err(_) => false,
        }
    }

    fn bootstrap(plist: &Path) -> anyhow::Result<()> {
        let domain = launch_domain()?;
        if run_ok("launchctl", &["bootstrap", &domain, path_str(plist)?]).is_err() {
            // Older launchd: fall back to `launchctl load -w`.
            run_ok("launchctl", &["load", "-w", path_str(plist)?])
                .context("launchctl bootstrap and load -w both failed")?;
        }
        let _ = run_ok(
            "launchctl",
            &["enable", &format!("{domain}/{SERVICE_LABEL}")],
        );
        Ok(())
    }

    fn install(home: &Path, config: &Path) -> anyhow::Result<()> {
        let exe = current_exe()?;
        let logs = log_dir(home);
        std::fs::create_dir_all(&logs).with_context(|| format!("create {}", logs.display()))?;
        let out_log = logs.join("atomic-router.out.log");
        let err_log = logs.join("atomic-router.err.log");
        let plist = launch_agent_path(home);
        write_unit(
            &plist,
            &launch_agent_plist(&exe, config, &out_log, &err_log),
        )?;
        let target = service_target()?;
        // Idempotent: boot out any loaded job before bootstrapping the new unit.
        let _ = run_ok("launchctl", &["bootout", &target]);
        bootstrap(&plist)?;
        run_ok("launchctl", &["kickstart", "-k", &target]).context("start the launchd service")?;
        println!("installed: {}", plist.display());
        println!("started: {SERVICE_LABEL}");
        println!("config: {}", config.display());
        println!("logs: {}", logs.display());
        println!("uninstall: atomic-router service uninstall");
        Ok(())
    }

    fn uninstall(home: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home);
        if !plist.is_file() {
            println!("installed: no ({})", plist.display());
            return Ok(());
        }
        let target = service_target()?;
        if run_ok("launchctl", &["bootout", &target]).is_err() {
            let _ = run_ok("launchctl", &["unload", "-w", path_str(&plist)?]);
        }
        std::fs::remove_file(&plist).with_context(|| format!("remove {}", plist.display()))?;
        println!("uninstalled: {}", plist.display());
        println!(
            "config and data kept: {}",
            home.join(".atomic-router").display()
        );
        Ok(())
    }

    fn status(home: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home);
        println!("service: {SERVICE_LABEL} (launchd)");
        println!("unit: {}", plist.display());
        println!("installed: {}", if plist.is_file() { "yes" } else { "no" });
        println!("running: {}", if is_running() { "yes" } else { "no" });
        println!("logs: {}", log_dir(home).display());
        Ok(())
    }

    fn start(home: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home);
        ensure_installed(&plist)?;
        if is_running() {
            println!("running: yes ({SERVICE_LABEL})");
            return Ok(());
        }
        bootstrap(&plist)?;
        let target = service_target()?;
        run_ok("launchctl", &["kickstart", "-k", &target]).context("start the launchd service")?;
        println!("started: {SERVICE_LABEL}");
        Ok(())
    }

    fn stop(home: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home);
        ensure_installed(&plist)?;
        if !is_running() {
            println!("running: no ({SERVICE_LABEL})");
            return Ok(());
        }
        let target = service_target()?;
        if run_ok("launchctl", &["bootout", &target]).is_err() {
            let _ = run_ok("launchctl", &["unload", "-w", path_str(&plist)?]);
        }
        println!("stopped: {SERVICE_LABEL}");
        Ok(())
    }

    fn restart(home: &Path) -> anyhow::Result<()> {
        let plist = launch_agent_path(home);
        ensure_installed(&plist)?;
        let target = service_target()?;
        if is_running() {
            run_ok("launchctl", &["kickstart", "-k", &target])
                .context("restart the launchd service")?;
        } else {
            bootstrap(&plist)?;
            run_ok("launchctl", &["kickstart", "-k", &target])
                .context("start the launchd service")?;
        }
        println!("restarted: {SERVICE_LABEL}");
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

    pub fn run(action: ServiceAction, home: &Path, config: &Path) -> anyhow::Result<()> {
        match action {
            ServiceAction::Install => install(home, config),
            ServiceAction::Uninstall => uninstall(home),
            ServiceAction::Status => status(home),
            ServiceAction::Start => start(home),
            ServiceAction::Stop => stop(home),
            ServiceAction::Restart => restart(home),
        }
    }

    fn systemctl(args: &[&str]) -> anyhow::Result<String> {
        let mut full = vec!["--user"];
        full.extend_from_slice(args);
        run_ok("systemctl", &full)
    }

    fn is_running() -> bool {
        run_status(
            "systemctl",
            &["--user", "is-active", "--quiet", SYSTEMD_UNIT_NAME],
        )
    }

    fn install(home: &Path, config: &Path) -> anyhow::Result<()> {
        let exe = current_exe()?;
        let logs = log_dir(home);
        std::fs::create_dir_all(&logs).with_context(|| format!("create {}", logs.display()))?;
        let log = logs.join("atomic-router.log");
        let unit = systemd_unit_path(home);
        write_unit(&unit, &systemd_unit(&exe, config, &log))?;
        systemctl(&["daemon-reload"]).context("systemctl --user daemon-reload")?;
        systemctl(&["enable", "--now", SYSTEMD_UNIT_NAME])
            .context("systemctl --user enable --now")?;
        println!("installed: {}", unit.display());
        println!("started: {SYSTEMD_UNIT_NAME}");
        println!("config: {}", config.display());
        println!("logs: {}", logs.display());
        println!(
            "hint: run `loginctl enable-linger $USER` to keep the service running without logging in"
        );
        println!("uninstall: atomic-router service uninstall");
        Ok(())
    }

    fn uninstall(home: &Path) -> anyhow::Result<()> {
        let unit = systemd_unit_path(home);
        if !unit.is_file() {
            println!("installed: no ({})", unit.display());
            return Ok(());
        }
        let _ = systemctl(&["disable", "--now", SYSTEMD_UNIT_NAME]);
        std::fs::remove_file(&unit).with_context(|| format!("remove {}", unit.display()))?;
        let _ = systemctl(&["daemon-reload"]);
        println!("uninstalled: {}", unit.display());
        println!(
            "config and data kept: {}",
            home.join(".atomic-router").display()
        );
        Ok(())
    }

    fn status(home: &Path) -> anyhow::Result<()> {
        let unit = systemd_unit_path(home);
        println!("service: {SYSTEMD_UNIT_NAME} (systemd user unit)");
        println!("unit: {}", unit.display());
        println!("installed: {}", if unit.is_file() { "yes" } else { "no" });
        println!("running: {}", if is_running() { "yes" } else { "no" });
        println!("logs: {}", log_dir(home).display());
        Ok(())
    }

    fn start(home: &Path) -> anyhow::Result<()> {
        let unit = systemd_unit_path(home);
        ensure_installed(&unit)?;
        systemctl(&["start", SYSTEMD_UNIT_NAME]).context("systemctl --user start")?;
        println!("started: {SYSTEMD_UNIT_NAME}");
        Ok(())
    }

    fn stop(home: &Path) -> anyhow::Result<()> {
        let unit = systemd_unit_path(home);
        ensure_installed(&unit)?;
        systemctl(&["stop", SYSTEMD_UNIT_NAME]).context("systemctl --user stop")?;
        println!("stopped: {SYSTEMD_UNIT_NAME}");
        Ok(())
    }

    fn restart(home: &Path) -> anyhow::Result<()> {
        let unit = systemd_unit_path(home);
        ensure_installed(&unit)?;
        systemctl(&["restart", SYSTEMD_UNIT_NAME]).context("systemctl --user restart")?;
        println!("restarted: {SYSTEMD_UNIT_NAME}");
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
