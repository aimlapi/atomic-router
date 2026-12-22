use std::path::PathBuf;

use clap::Parser;

/// atomic-router — a local router for everything an agent needs.
#[derive(Debug, Parser)]
#[command(name = "atomic-router", version, about)]
struct Cli {
    /// Path to the boot config (default: ~/.atomic-router/config.toml).
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(error) = atomic_router::run(cli.config).await {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}
