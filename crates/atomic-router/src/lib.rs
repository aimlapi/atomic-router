//! The composition root: boot order, the three listeners and the readiness line
//! (data-shapes §2, D71, D82, D105).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use atomic_router_config::bootstrap::ResolvedConfig;
use atomic_router_provider_host::{HostConfig, ProviderHost};
use atomic_router_shared::settings::SettingsSource;
use atomic_router_shared::surface::PluginStatus;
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
    let db =
        Arc::new(atomic_router_store::Db::open(&resolved.database_path).context("open database")?);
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

    let limits = &resolved.config.limits;
    let timeouts = &resolved.config.timeouts;
    let host_config = HostConfig {
        cpu_budget_ms: limits.cpu_budget_ms.max(1) as u64,
        memory_mib: limits.memory_mib.max(1) as u64,
        max_instances: limits.max_instances.max(1) as usize,
        describe_ms: timeouts.describe_ms.max(1) as u64,
        install_ms: timeouts.install_ms.max(1) as u64,
    };
    let settings_source: Arc<dyn SettingsSource> = db.clone();
    let host = Arc::new(
        ProviderHost::new(host_config, settings_source).map_err(|error| anyhow::anyhow!(error))?,
    );
    let control = Arc::new(atomic_router_control::Control::new(
        db.clone(),
        host.clone(),
        resolved.managed_dir.clone(),
        admin_token,
        limits.max_plugin_bytes.max(1) as u64,
        limits.refresh_min_interval_ms.max(0) as u64,
    ));
    let telemetry = Arc::new(atomic_router_telemetry::Telemetry::start(
        db.clone(),
        limits.telemetry_queue.max(1) as usize,
    ));
    let catalog = Arc::new(atomic_router_catalog::Catalog::new(db.clone()));
    let ingress_state = Arc::new(atomic_router_ingress::IngressState {
        catalog: catalog.clone(),
        host: host.clone(),
        telemetry: telemetry.clone(),
        config: atomic_router_ingress::IngressConfig {
            body_limit_bytes: limits.body_limit_bytes.max(1) as usize,
            first_event_ms: timeouts.first_event_ms.max(1) as u64,
            idle_ms: timeouts.idle_ms.max(1) as u64,
            total_ms: timeouts.total_ms.max(1) as u64,
            tool_run_ms: timeouts.tool_run_ms.max(1) as u64,
            media_ms: timeouts.media_ms.max(1) as u64,
            decision_ms: timeouts.decision_ms.max(1) as u64,
            audio_ms: timeouts.audio_ms.max(1) as u64,
            embedding_ms: timeouts.embedding_ms.max(1) as u64,
            realtime_idle_s: timeouts.realtime_idle_s.max(1) as u64,
            realtime_max_s: timeouts.realtime_max_s.max(1) as u64,
            max_realtime_sessions: limits.max_realtime_sessions.max(1) as usize,
            tool_rounds: limits.tool_rounds.max(0) as usize,
            refresh_min_interval_ms: limits.refresh_min_interval_ms.max(0) as u64,
        },
        managed_dir: resolved.managed_dir.clone(),
        realtime_sessions: std::sync::atomic::AtomicUsize::new(0),
    });

    // Boot: install `[plugins] default` ids whose plugin key is missing (D77); a failed
    // fetch/install warns and boot continues.
    for id in &resolved.config.plugins.default {
        let key = if id.starts_with("github:") {
            atomic_router_shared::naming::github_plugin_key(id)
        } else {
            atomic_router_shared::naming::local_plugin_key(id)
        };
        let Some(key) = key else {
            tracing::warn!(plugin = %id, "boot default plugin id is not recognized");
            continue;
        };
        let installed = db
            .list_plugins()
            .map(|plugins| plugins.iter().any(|plugin| plugin.plugin_key == key))
            .unwrap_or(false);
        if installed {
            continue;
        }
        if let Err(error) = control.install_source(id, None).await {
            tracing::warn!(plugin = %id, error = %error, "boot default plugin install failed");
        }
    }

    // Boot: describe every active plugin before the readiness line; failures set
    // `status = 'error'` (kept by `refresh_plugin`) and boot continues (D82, D99, D109).
    let plugins = db.list_plugins().unwrap_or_default();
    for plugin in plugins
        .into_iter()
        .filter(|plugin| plugin.status == PluginStatus::Active)
    {
        match control.refresh_plugin(&plugin.id).await {
            Err(error) => {
                tracing::warn!(plugin = %plugin.id, error = %error, "boot describe failed");
            }
            Ok(value) if value["status"] == "error" => {
                tracing::warn!(
                    plugin = %plugin.id,
                    status_error = value["status_error"].as_str().unwrap_or_default(),
                    "boot describe failed"
                );
            }
            Ok(_) => {}
        }
    }

    tracing::info!("listening data={data_addr} mcp={mcp_addr} admin={admin_addr}");

    let data_router = atomic_router_ingress::router(ingress_state);
    let mcp_state = Arc::new(atomic_router_mcp::McpState {
        catalog,
        control: control.clone(),
        host: host.clone(),
        telemetry,
        config: atomic_router_mcp::McpConfig {
            tool_run_ms: timeouts.tool_run_ms.max(1) as u64,
            media_ms: timeouts.media_ms.max(1) as u64,
            total_ms: timeouts.total_ms.max(1) as u64,
            refresh_min_interval_ms: limits.refresh_min_interval_ms.max(0) as u64,
            body_limit_bytes: limits.body_limit_bytes.max(1) as usize,
        },
        managed_dir: resolved.managed_dir.clone(),
    });
    let mcp_router = atomic_router_mcp::router(mcp_state);
    let admin_router = atomic_router_control::router(control.clone());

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
