use std::path::PathBuf;

use atomic_router::ListenOverrides;
use atomic_router::service::ServiceAction as ServiceActionImpl;
use clap::{Parser, Subcommand};

const AFTER_HELP: &str = r#"CONFIG
  The boot config is TOML, read once at start. By default atomic-router reads
  ~/.atomic-router/config.toml. On first run (file missing) the built-in default config is
  written there (mode 0600) and parent directories are created. Use --config <PATH> to
  point at another file; a missing --config file is written the same way. Keys absent from
  the file take their documented defaults; unknown keys or bad values fail boot naming the
  key.

LISTENERS
  [listen] data, mcp and admin are host:port addresses bound at boot:
    data  = "127.0.0.1:8787"   standardized OpenAI/Anthropic/embedding/audio/decision APIs
    mcp   = "127.0.0.1:8788"   MCP Streamable HTTP at /mcp
    admin = "127.0.0.1:8789"   admin REST /api/v1/admin + admin UI
  Port 0 binds an OS-assigned free port. When a configured port is busy (or cannot be
  bound), atomic-router logs a WARN and binds the same host on an OS-assigned port (:0);
  the actual addresses appear in the readiness line, are written to <managed_dir>/run.json
  (mode 0600, removed on clean shutdown) and are used everywhere the router refers to
  itself (the injected system-prompt MCP URL, the MCP Host allowlist).
  Override a listener for one run with --data-addr, --mcp-addr or --admin-addr
  (host:port, validated like [listen]; not written back to the config file).

READINESS
  When boot finishes (database, admin token, listeners, default plugins), atomic-router
  writes <managed_dir>/run.json and prints one INFO readiness line to stderr:
    listening data=<addr> mcp=<addr> admin=<addr>
  The addresses are the real bound ones (use them when a port was 0 or fell back).
  `atomic-router connect` and `atomic-router service status` read run.json (verifying the
  pid is alive and /healthz answers) to report the live bound URLs; when it is absent or
  stale they fall back to the configured addresses with a note.

CLIENT KEY
  Data and MCP planes: any API key (or none) is accepted by default — e.g.
  atomic-router-local. With [auth] data_tokens set, the data plane requires one of those
  tokens as the API key; the MCP plane requires one only when [mcp] require_token = true.
  The admin REST API and admin UI use the separate admin token (mode 0600) at
  <managed_dir>/admin.token. `atomic-router connect` prints copy-paste client config with
  the right key for each plane.

SERVICE
  atomic-router service install     install the login service and start it now (runs on
                                    every login; writes the default config if missing)
  atomic-router service uninstall   stop it and remove the unit (config and data stay)
  atomic-router service status      print installed/loaded/running (run.json + /healthz),
                                    unit path, live addresses and log directory
  atomic-router service start | stop | restart
  macOS: LaunchAgent ~/Library/LaunchAgents/<label>.plist managed with launchctl, where
  <label> is com.aimlapi.atomic-router.<8 hex chars of the canonical config path> so
  parallel installs/HOMEs coexist; RunAtLoad, KeepAlive, Umask 0077, and
  EnvironmentVariables HOME=<install-time HOME> + PATH=/usr/bin:/bin:/usr/sbin:/sbin so
  `~` paths resolve to the real config/data. install is idempotent (bootout, wait, bootstrap,
  kickstart with backoff) and restores a previously running job on failure.
  Linux: per-config systemd user unit
  ~/.config/systemd/user/atomic-router-<8 hex chars of the canonical config path>.service
  managed with systemctl --user, so parallel installs/HOMEs coexist (Restart=on-failure,
  UMask=0077, Environment HOME/PATH, WantedBy=default.target); run
  `loginctl enable-linger $USER` to keep it running without logging in. The unit runs
  `atomic-router --config <absolute config path>`; logs (0600) go to
  ~/.atomic-router/logs/. `service install` migrates the pre-D234 fixed
  atomic-router.service unit; `service status` warns when the loaded unit or legacy unit
  belongs to another config. Other operating systems report a clear error.

EXAMPLES
  atomic-router                                   # first run writes the default config, serves
  atomic-router --config ./router.toml            # use another boot config
  atomic-router --data-addr 127.0.0.1:0 --mcp-addr 127.0.0.1:0 --admin-addr 127.0.0.1:0
  atomic-router rotate-admin-token                # new admin token; old token stops working
  atomic-router --version                         # print the version
  atomic-router service install                   # start now and on every login
  atomic-router service status                    # installed? running? which unit and logs?
  atomic-router service uninstall                 # remove the unit, keep config and data
"#;

/// atomic-router — a local router for everything an agent needs.
#[derive(Debug, Parser)]
#[command(
    name = "atomic-router",
    version = env!("CARGO_PKG_VERSION"),
    about,
    long_about = "atomic-router — a local router for everything an agent needs.\n\nOne binary: OpenAI/Anthropic-compatible data plane, MCP server, admin REST API + UI, SQLite telemetry.",
    after_help = AFTER_HELP,
    after_long_help = AFTER_HELP
)]
struct Cli {
    /// Path to the boot config (default: ~/.atomic-router/config.toml; written with the
    /// built-in defaults on first run when missing).
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    /// Override [listen] data for this run (host:port; port 0 = OS-assigned; a busy port
    /// falls back to an OS-assigned port with a WARN).
    #[arg(long, value_name = "HOST:PORT", global = true)]
    data_addr: Option<String>,
    /// Override [listen] mcp for this run (host:port; port 0 = OS-assigned; a busy port
    /// falls back to an OS-assigned port with a WARN).
    #[arg(long, value_name = "HOST:PORT", global = true)]
    mcp_addr: Option<String>,
    /// Override [listen] admin for this run (host:port; port 0 = OS-assigned; a busy port
    /// falls back to an OS-assigned port with a WARN). For `connect`, a live router recorded
    /// in run.json is read first; otherwise this address is probed before the configured one.
    #[arg(long, value_name = "HOST:PORT", global = true)]
    admin_addr: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
enum Command {
    /// Generate a new admin token and rewrite <managed_dir>/admin.token (0600); the old
    /// token stops working immediately.
    RotateAdminToken,
    /// Print copy-pasteable client connection details: data/MCP/admin URLs, the client
    /// key rule (any value e.g. atomic-router-local; [auth] data_tokens for the data plane;
    /// [mcp] require_token for /mcp), the admin token path, a snippet per client (Freehand,
    /// Claude Code, Cursor, OpenAI SDK, generic MCP) and the MCP skills URI.
    Connect,
    /// Connect a plugin's OAuth account (start, paste-redirect complete, status, disconnect).
    Auth {
        /// Plugin id, plugin_key, short name or slug.
        plugin: String,
        /// Flow override: authorization_code | device_code | client_credentials.
        #[arg(long)]
        flow: Option<String>,
        /// Do not open the browser; print the authorization URL instead.
        #[arg(long)]
        no_browser: bool,
        /// Complete a pending flow with the pasted redirect URL.
        #[arg(long, value_name = "URL")]
        complete: Option<String>,
        /// Print the current OAuth status and exit.
        #[arg(long)]
        status: bool,
        /// Disconnect the OAuth account.
        #[arg(long)]
        disconnect: bool,
        /// Seconds to wait for completion (default [oauth] flow_timeout_s).
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Install, remove, inspect or control the login service (macOS LaunchAgent or Linux
    /// systemd user unit) that runs `atomic-router --config <config>`.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
enum ServiceAction {
    /// Install the service unit, enable it and start it now (starts on every login too);
    /// writes the default config if it does not exist yet.
    Install,
    /// Stop the service, boot it out and remove the unit file; config and data are kept.
    Uninstall,
    /// Report whether the service is installed and running, with the unit and log paths.
    Status,
    /// Start the installed service.
    Start,
    /// Stop the running service (it stays installed; `start` brings it back).
    Stop,
    /// Restart the installed service.
    Restart,
}

impl From<ServiceAction> for ServiceActionImpl {
    fn from(action: ServiceAction) -> Self {
        match action {
            ServiceAction::Install => ServiceActionImpl::Install,
            ServiceAction::Uninstall => ServiceActionImpl::Uninstall,
            ServiceAction::Status => ServiceActionImpl::Status,
            ServiceAction::Start => ServiceActionImpl::Start,
            ServiceAction::Stop => ServiceActionImpl::Stop,
            ServiceAction::Restart => ServiceActionImpl::Restart,
        }
    }
}

#[tokio::main]
async fn main() {
    // D199: every state file, plugin data file and log the router writes is private to the
    // user (0600 files / 0700 directories) regardless of the caller's umask.
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
    // D247: the original argv is captured once at entry for the foreground update restart
    // (`execv` the replaced binary with the same argv and PID).
    let original_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let cli = Cli::parse();
    let overrides = ListenOverrides {
        data: cli.data_addr,
        mcp: cli.mcp_addr,
        admin: cli.admin_addr,
    };
    let result = match cli.command {
        None => atomic_router::run(cli.config, overrides, original_args).await,
        Some(Command::RotateAdminToken) => atomic_router::rotate_admin_token(cli.config)
            .await
            .map(|()| atomic_router::ExitOutcome::Clean),
        Some(Command::Connect) => atomic_router::connect(cli.config, overrides)
            .await
            .map(|()| atomic_router::ExitOutcome::Clean),
        Some(Command::Auth {
            plugin,
            flow,
            no_browser,
            complete,
            status,
            disconnect,
            timeout,
        }) => atomic_router::auth(
            cli.config,
            overrides,
            plugin,
            atomic_router::AuthOptions {
                flow,
                no_browser,
                complete,
                status,
                disconnect,
                timeout,
            },
        )
        .await
        .map(|()| atomic_router::ExitOutcome::Clean),
        Some(Command::Service { action }) => atomic_router::service::run(action.into(), cli.config)
            .map(|()| atomic_router::ExitOutcome::Clean),
    };
    match result {
        Ok(atomic_router::ExitOutcome::Clean) => {}
        // D247: under a service supervisor (launchd/systemd) exit 75 so the supervisor
        // starts the replaced binary.
        Ok(atomic_router::ExitOutcome::UpdateRestart) => std::process::exit(75),
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn connect_subcommand_is_listed_in_help() {
        let help = Cli::command().render_help().to_string();
        assert!(help.contains("connect"), "{help}");
        assert!(help.contains("rotate-admin-token"), "{help}");
    }

    #[test]
    fn version_flag_prints_name_and_cargo_version() {
        let error = Cli::command()
            .try_get_matches_from(["atomic-router", "--version"])
            .unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
        assert_eq!(
            error.to_string().trim(),
            format!("atomic-router {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn help_documents_config_ports_readiness_and_service() {
        let help = Cli::command().render_long_help().to_string();
        for needle in [
            "--config",
            "~/.atomic-router/config.toml",
            "first run",
            "[listen]",
            "host:port",
            "port 0",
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
        ] {
            assert!(help.contains(needle), "help missing {needle:?}:\n{help}");
        }
    }
}
