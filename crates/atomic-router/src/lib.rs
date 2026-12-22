//! The composition root: boot order, the three listeners and the readiness line
//! (data-shapes §2, D71, D82, D105).

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use atomic_router_config::bootstrap::ResolvedConfig;
use tokio::net::TcpListener;

/// Runs the router: resolves the boot config, boots, and serves until killed.
pub async fn run(cli_config: Option<PathBuf>) -> anyhow::Result<()> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)?;
    init_tracing();
    serve(resolved).await
}

/// Boots from a resolved config in data-shapes §2 order: open the database (+ FTS rebuild),
/// load or create `admin.token`, bind the three listeners, finish boot work, log the
/// readiness line to stderr, then serve.
pub async fn serve(resolved: ResolvedConfig) -> anyhow::Result<()> {
    let db = atomic_router_store::Db::open(&resolved.database_path).context("open database")?;
    db.rebuild_entries_fts().context("rebuild entries FTS")?;

    let admin_token =
        load_or_create_admin_token(&resolved.managed_dir).context("load admin.token")?;

    let listen = &resolved.config.listen;
    let data_listener = TcpListener::bind(&listen.data)
        .await
        .with_context(|| format!("bind data listener {}", listen.data))?;
    let mcp_listener = TcpListener::bind(&listen.mcp)
        .await
        .with_context(|| format!("bind mcp listener {}", listen.mcp))?;
    let admin_listener = TcpListener::bind(&listen.admin)
        .await
        .with_context(|| format!("bind admin listener {}", listen.admin))?;

    let data_addr = data_listener.local_addr().context("data local_addr")?;
    let mcp_addr = mcp_listener.local_addr().context("mcp local_addr")?;
    let admin_addr = admin_listener.local_addr().context("admin local_addr")?;

    // P1+ installs `[plugins] default` and describes active plugins here, before the
    // readiness line (P0 has no provider host yet).

    tracing::info!("listening data={data_addr} mcp={mcp_addr} admin={admin_addr}");

    let data_router = atomic_router_ingress::router();
    let mcp_router = atomic_router_mcp::router();
    let admin_router = atomic_router_control::router();
    let _ = admin_token;

    tokio::try_join!(
        async {
            axum::serve(data_listener, data_router)
                .await
                .context("data listener")
        },
        async {
            axum::serve(mcp_listener, mcp_router)
                .await
                .context("mcp listener")
        },
        async {
            axum::serve(admin_listener, admin_router)
                .await
                .context("admin listener")
        },
    )?;
    Ok(())
}

/// Loads `<managed_dir>/admin.token` or creates it on first boot: 32 random bytes as 64
/// hex chars, mode 0600 (D69, D71).
pub fn load_or_create_admin_token(managed_dir: &Path) -> anyhow::Result<String> {
    let path = managed_dir.join("admin.token");
    if path.exists() {
        let token =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let token = token.trim().to_string();
        anyhow::ensure!(!token.is_empty(), "admin token {} is empty", path.display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        return Ok(token);
    }
    std::fs::create_dir_all(managed_dir)?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("getrandom failed: {error}"))?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        token.push_str(&format!("{byte:02x}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(token.as_bytes())?;
        file.sync_all()?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, &token)?;
    }
    Ok(token)
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}
