use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// atomic-router — a local router for everything an agent needs.
#[derive(Debug, Parser)]
#[command(name = "atomic-router", version = env!("CARGO_PKG_VERSION"), about)]
struct Cli {
    /// Path to the boot config (default: ~/.atomic-router/config.toml).
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
enum Command {
    /// Generate a new admin token and rewrite <managed_dir>/admin.token (0600); the old
    /// token stops working immediately.
    RotateAdminToken,
    /// Print copy-pasteable client connection details: data/MCP/admin URLs, client API
    /// key guidance, the admin token path, a snippet per client (Freehand, Claude Code,
    /// Cursor, OpenAI SDK, generic MCP) and the MCP skills URI.
    Connect,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        None => atomic_router::run(cli.config).await,
        Some(Command::RotateAdminToken) => atomic_router::rotate_admin_token(cli.config).await,
        Some(Command::Connect) => atomic_router::connect(cli.config).await,
    };
    if let Err(error) = result {
        eprintln!("error: {error:#}");
        std::process::exit(1);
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
}
