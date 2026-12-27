//! The composition root: boot order, the three listeners and the readiness line
//! (data-shapes §2, D71, D82, D105, D180).

pub mod runinfo;
pub mod service;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use atomic_router_config::bootstrap::ResolvedConfig;
use atomic_router_provider_host::{HostConfig, ProviderHost};
use atomic_router_shared::settings::SettingsSource;
use atomic_router_shared::surface::PluginStatus;
use tokio::net::TcpListener;

/// CLI listener overrides (`--data-addr`, `--mcp-addr`, `--admin-addr`), applied over the
/// boot config and validated like `[listen]` (D180).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListenOverrides {
    pub data: Option<String>,
    pub mcp: Option<String>,
    pub admin: Option<String>,
}

/// How `run`/`serve` ended (D247): a clean stop, or an update restart under a service
/// supervisor where `main` must exit with code 75 so launchd/systemd starts the new binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitOutcome {
    Clean,
    /// `POST /update/apply` replaced the binary; the process must exit 75 (service mode).
    UpdateRestart,
}

/// Runs the router: resolves the boot config, applies CLI listener overrides, boots, and
/// serves until killed. `original_args` is the process argv captured once at `main` entry
/// (used for the foreground `execv` update restart, D247).
pub async fn run(
    cli_config: Option<PathBuf>,
    overrides: ListenOverrides,
    original_args: Vec<std::ffi::OsString>,
) -> anyhow::Result<ExitOutcome> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let mut resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)
        .map_err(|error| {
            let path = atomic_router_config::bootstrap::effective_config_path(
                cli_config.as_deref(),
                &home,
            );
            anyhow::anyhow!(
                "{error}\nfix: edit {} (or pass --config <path>)",
                path.display()
            )
        })?;
    atomic_router_config::schema::apply_listen_overrides(
        &mut resolved.config,
        overrides.data.as_deref(),
        overrides.mcp.as_deref(),
        overrides.admin.as_deref(),
    )?;
    init_tracing();
    serve(resolved, original_args).await
}

/// Boots from a resolved config in data-shapes §2 order: open the database (+ FTS rebuild),
/// load or create `admin.token`, bind the three listeners, finish boot work, log the
/// readiness line to stderr, then serve.
pub async fn serve(
    resolved: ResolvedConfig,
    original_args: Vec<std::ffi::OsString>,
) -> anyhow::Result<ExitOutcome> {
    let started = Instant::now();
    // D199: tighten existing state directories/files (0700 dirs / 0600 files) before any
    // component writes into them.
    tighten_managed_permissions(&resolved.managed_dir, &resolved.config_path);
    // D247: the update boot guard runs BEFORE the database/listeners: a pending update
    // increments `boots`, more than 2 failed boots restore the previous binary and exit 75.
    atomic_router_update::boot_guard(&resolved.managed_dir, env!("CARGO_PKG_VERSION"));
    let db =
        Arc::new(atomic_router_store::Db::open(&resolved.database_path).context("open database")?);
    // D298: skip the full FTS re-tokenization when the schema version and row counts match.
    db.ensure_entries_fts().context("ensure entries FTS")?;
    db.tighten_state_permissions()
        .context("tighten database permissions")?;

    let admin_token =
        load_or_create_admin_token(&resolved.managed_dir).context("load admin.token")?;

    let listen = &resolved.config.listen;
    let data_listener = bind_listener("data", &listen.data).await?;
    let mcp_listener = bind_listener("mcp", &listen.mcp).await?;
    let admin_listener = bind_listener("admin", &listen.admin).await?;

    let data_addr = data_listener.local_addr().context("data local_addr")?;
    let mcp_addr = mcp_listener.local_addr().context("mcp local_addr")?;
    let admin_addr = admin_listener.local_addr().context("admin local_addr")?;
    // D271: host-managed OAuth manager (discovery, DCR, PKCE, callback on the admin
    // listener, token injection into provider settings snapshots, ops 36–39).
    let oauth_config = atomic_router_config::schema::OauthConfig {
        redirect_uri: if resolved.config.oauth.redirect_uri.is_empty() {
            format!("http://127.0.0.1:{}/oauth/callback", admin_addr.port())
        } else {
            resolved.config.oauth.redirect_uri.clone()
        },
        ..resolved.config.oauth.clone()
    };
    let oauth_http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let oauth = std::sync::Arc::new(atomic_router_oauth::OauthManager::new(
        db.clone(),
        oauth_http,
        oauth_config,
        std::sync::Arc::new(atomic_router_oauth::OpenBrowser),
    ));
    oauth.startup_prune();
    // D135: the MCP Host allowlist is derived from the bound listener (`listen.mcp`) plus
    // `[mcp] allowed_hosts`: loopback always, the literal bind IP when specific, any IP
    // literal on a wildcard bind, and a non-IP `listen.mcp` hostname.
    let mut mcp_extra_hosts = resolved.config.mcp.allowed_hosts.clone();
    let listen_mcp_host = listen
        .mcp
        .rsplit_once(':')
        .map(|(host, _)| host.trim_matches(['[', ']']).to_string())
        .unwrap_or_default();
    if !listen_mcp_host.is_empty()
        && listen_mcp_host.parse::<std::net::IpAddr>().is_err()
        && listen_mcp_host != "localhost"
    {
        mcp_extra_hosts.push(listen_mcp_host);
    }
    let mcp_allowlist =
        atomic_router_mcp::hosts::HostAllowlist::new(mcp_addr.ip(), mcp_extra_hosts);
    tracing::info!(
        allowed_hosts = ?mcp_allowlist.describe(),
        "mcp Host allowlist"
    );
    // D136: warn when any listener binds off-loopback (no TLS; each plane's exposure).
    warn_non_loopback(
        "data",
        data_addr,
        "the data plane accepts any key unless [auth] data_tokens is set",
    );
    warn_non_loopback(
        "mcp",
        mcp_addr,
        "the MCP plane accepts any key and exposes all admin_* tools; Host allowlist applies",
    );
    warn_non_loopback(
        "admin",
        admin_addr,
        "admin REST requires the bearer token; /healthz, /readyz, /metrics and the admin UI are unauthenticated",
    );
    // System-prompt injection (D129): resolved against the bound MCP listener so `0.0.0.0`
    // and port 0 produce a usable endpoint URL.
    let system_prompt = resolved.config.system_prompt.effective_text(mcp_addr);
    // Catalog tool merge mode (D140); config validation already restricted the value.
    let tools_merge = resolved
        .config
        .tools
        .merge
        .parse::<atomic_router_translation::CatalogToolMode>()
        .map_err(|error| anyhow::anyhow!(error))?;

    let limits = &resolved.config.limits;
    let timeouts = &resolved.config.timeouts;
    let host_config = HostConfig {
        cpu_budget_ms: limits.cpu_budget_ms.max(1) as u64,
        memory_mib: limits.memory_mib.max(1) as u64,
        max_instances: limits.max_instances.max(1) as usize,
        describe_ms: timeouts.describe_ms.max(1) as u64,
        install_ms: timeouts.install_ms.max(1) as u64,
        sync_ms: timeouts.sync_ms.max(1) as u64,
        tool_run_ms: timeouts.tool_run_ms.max(0) as u64,
        media_ms: timeouts.media_ms.max(0) as u64,
        decision_ms: timeouts.decision_ms.max(0) as u64,
        audio_ms: timeouts.audio_ms.max(0) as u64,
        embedding_ms: timeouts.embedding_ms.max(0) as u64,
        total_ms: timeouts.total_ms.max(0) as u64,
    };
    let settings_source: Arc<dyn SettingsSource> = db.clone();
    let dependencies = Arc::new(
        atomic_router_control::plugins::StoreDependencyProvider::new(
            db.clone(),
            resolved.managed_dir.clone(),
        ),
    );
    let mut host =
        ProviderHost::new_with_limits(host_config, settings_source, limits, &resolved.managed_dir)
            .map_err(|error| anyhow::anyhow!(error))?
            .with_connect_ms(timeouts.connect_ms.max(0) as u64)
            .with_dependencies(dependencies.clone());
    host.set_oauth(oauth.clone());
    let host = Arc::new(host);
    dependencies.set_host(Arc::downgrade(&host));
    let telemetry = Arc::new(atomic_router_telemetry::Telemetry::start(
        db.clone(),
        limits.telemetry_queue.max(1) as usize,
    ));
    let data_tokens_count = resolved.config.auth.data_tokens.len();
    let update = atomic_router_update::UpdateService::load(
        resolved.config.update.clone(),
        resolved.managed_dir.clone(),
    );
    let plugin_check_interval_s = resolved.config.update.plugin_check_interval_s;
    let plugin_updates_enabled = resolved.config.update.enabled;
    let control = Arc::new_cyclic(|weak| {
        // D265: the plugin update service (registry index wired by S1's registries).
        let plugin_updates = Arc::new(atomic_router_control::plugin_updates::PluginUpdates::new(
            weak.clone(),
            plugin_check_interval_s,
            Arc::new(atomic_router_control::registries::StoreRegistryIndex::new(
                weak.clone(),
            )),
            plugin_updates_enabled,
        ));
        atomic_router_control::Control::new(
            db.clone(),
            host.clone(),
            resolved.managed_dir.clone(),
            admin_token,
            limits.max_plugin_bytes.max(1) as u64,
            limits.refresh_min_interval_ms.max(0) as u64,
            limits.body_limit_bytes.max(1) as usize,
            limits.budget_usd.max(0.0),
            limits.budget_period.clone(),
            telemetry.pending_spend_micros(),
        )
        .with_connect(
            atomic_router_control::connect::ListenAddrs {
                data: data_addr,
                mcp: mcp_addr,
                admin: admin_addr,
            },
            data_tokens_count,
            resolved.config.mcp.require_token,
        )
        .with_update(update.clone())
        .with_registries(
            resolved.config.registries.default.clone(),
            resolved.config.registries.sync_interval_s,
            timeouts.registry_sync_ms,
        )
        .with_oauth(oauth.clone())
        .with_plugin_updates(plugin_updates)
    });
    // D247: the plugin refresher reinstalls untouched default provider plugins from the
    // new release tag after a binary update (same GitHub fetch + install path as boot).
    update.set_plugin_refresher(Arc::new(
        atomic_router_control::update::ControlPluginRefresher::new(
            control.clone(),
            resolved.config.update.repo.clone(),
        ),
    ));
    // Retention prune at boot and every 24 h (data-shapes §1, D68; dropped counter D89).
    let retention_days = resolved.config.telemetry.retention_days;
    atomic_router_telemetry::prune::prune_at_boot(&db, retention_days, &telemetry);
    atomic_router_telemetry::prune::spawn_daily(db.clone(), retention_days, telemetry.clone());
    let catalog = Arc::new(atomic_router_catalog::Catalog::new(db.clone()));
    let ingress_state = Arc::new(atomic_router_ingress::IngressState {
        catalog: catalog.clone(),
        host: host.clone(),
        telemetry: telemetry.clone(),
        config: atomic_router_ingress::IngressConfig {
            body_limit_bytes: limits.body_limit_bytes.max(1) as usize,
            first_event_ms: timeouts.first_event_ms.max(0) as u64,
            idle_ms: timeouts.idle_ms.max(0) as u64,
            nonstream_ms: timeouts.nonstream_ms.max(0) as u64,
            total_ms: timeouts.total_ms.max(0) as u64,
            keepalive_ms: timeouts.keepalive_ms.max(0) as u64,
            tool_run_ms: timeouts.tool_run_ms.max(0) as u64,
            media_ms: timeouts.media_ms.max(0) as u64,
            decision_ms: timeouts.decision_ms.max(0) as u64,
            audio_ms: timeouts.audio_ms.max(0) as u64,
            embedding_ms: timeouts.embedding_ms.max(0) as u64,
            realtime_idle_s: timeouts.realtime_idle_s.max(0) as u64,
            realtime_max_s: timeouts.realtime_max_s.max(0) as u64,
            allow_request_override: timeouts.allow_request_override,
            max_realtime_sessions: limits.max_realtime_sessions.max(1) as usize,
            tool_rounds: limits.tool_rounds.max(0) as usize,
            refresh_min_interval_ms: limits.refresh_min_interval_ms.max(0) as u64,
            system_prompt,
            tools_merge,
            tools_merge_max: resolved.config.tools.merge_max.max(0) as usize,
            budget_usd: limits.budget_usd.max(0.0),
            budget_period: limits.budget_period.clone(),
            data_tokens: resolved.config.auth.data_tokens.clone(),
            allowed_origins: resolved.config.cors.allowed_origins.clone(),
            rate_limit_rpm: limits.rate_limit_rpm.max(0) as u64,
        },
        managed_dir: resolved.managed_dir.clone(),
        realtime_sessions: std::sync::atomic::AtomicUsize::new(0),
        rate_limiter: std::sync::Mutex::new(atomic_router_ingress::security::RateLimiter::new()),
    });

    // D261: seed `[registries] default` rows (a removed row stays removed) and start the
    // background registry sync loop (every 60 s checks `sync_interval_s` due; boot never
    // blocks on the sync).
    control.seed_default_registries();
    if resolved.config.registries.sync_interval_s > 0 {
        let registry_control = control.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                registry_control.sync_due_registries().await;
            }
        });
    }
    // Boot: install `[plugins] default` ids whose plugin key is missing (D43, D77, D99);
    // a failed fetch/install warns and boot continues.
    let fetch = |id: &str| {
        fetch_default_asset(
            id,
            timeouts.install_ms.max(1) as u64,
            limits.max_plugin_bytes.max(1) as u64,
        )
    };
    boot_default_plugins(&resolved.config.plugins.default, &fetch, &control).await;
    // Boot self-heal (D199): an active plugin whose `module.wasm` is missing (e.g. a
    // database restored without `plugins/`) is re-fetched from its recorded source id and
    // reinstalled; a failed reinstall marks it `status = "error"` with a WARN.
    control.heal_missing_modules().await;
    // Boot: ensure every active plugin's declared dependencies are installed (D148,
    // data-shapes §2 boot order); failures warn and the plugin stays active.
    control.repair_dependencies().await;

    // D268 lazy boot: readiness does no wasm compile/instantiate and no describe for a
    // plugin with a trusted persisted descriptor snapshot (`descriptor_json` + hash, same
    // module sha256, same contract). Its catalog is restored from the snapshot without
    // compiling wasm (`apply_descriptor` skips the catalog write when unchanged). Plugins
    // whose snapshot is missing/stale are described by the background descriptor sweep with
    // bounded concurrency (`catalog_sync_concurrency`, `descriptor_sweep_interval_s`) —
    // never serially before readiness.
    let boot_plugins = db.list_plugins().unwrap_or_default();
    let mut snapshot_restored = 0usize;
    let mut snapshot_pending = 0usize;
    for plugin in boot_plugins
        .iter()
        .filter(|plugin| plugin.status == PluginStatus::Active)
    {
        if control.snapshot_valid(plugin) {
            match control.restore_from_snapshot(plugin) {
                Some(Ok(_)) => snapshot_restored += 1,
                Some(Err(error)) => {
                    tracing::warn!(plugin = %plugin.id, error = %error, "boot snapshot restore failed");
                    snapshot_pending += 1;
                }
                None => snapshot_pending += 1,
            }
        } else {
            snapshot_pending += 1;
        }
    }
    tracing::info!(
        restored = snapshot_restored,
        pending = snapshot_pending,
        "boot descriptor snapshots"
    );
    let sweep_interval_s = limits.descriptor_sweep_interval_s.max(0) as u64;
    let sweep_concurrency = limits.catalog_sync_concurrency.max(1) as usize;
    {
        let control = control.clone();
        tokio::spawn(async move {
            control.sweep_describe(sweep_concurrency).await;
            if sweep_interval_s > 0 {
                let period = Duration::from_secs(sweep_interval_s);
                loop {
                    tokio::time::sleep(period).await;
                    control.sweep_describe(sweep_concurrency).await;
                }
            }
        });
    }

    // Install the SIGINT/SIGTERM handler before the readiness line so a supervisor stop
    // that arrives immediately after readiness is handled (graceful stop or L3 restart).
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let shutdown = shutdown_signal();
    tokio::spawn(async move {
        shutdown.await;
        let _ = shutdown_tx.send(true);
    });

    // Tighten anything boot installs wrote (module.wasm 0600, data dirs 0700), then record
    // the actual bound addresses in <managed_dir>/run.json (D196) before the readiness line.
    tighten_managed_permissions(&resolved.managed_dir, &resolved.config_path);
    let run_info = runinfo::RunInfo::current(data_addr, mcp_addr, admin_addr);
    runinfo::write(&resolved.managed_dir, &run_info).context("write run.json")?;
    let run_guard = runinfo::RunGuard::new(resolved.managed_dir.clone());
    tracing::info!("listening data={data_addr} mcp={mcp_addr} admin={admin_addr}");

    // D247: start the background update task; clearing `pending` (and the post-update
    // plugin refresh) is deferred until the serve futures are actually polled (L6).
    let (restart_tx, restart_rx) = tokio::sync::watch::channel(false);
    update.spawn_loop(restart_tx, shutdown_rx.clone());
    // D265: the plugin update check loop (idle when disabled or interval = 0).
    if let Some(plugin_updates) = control.plugin_updates.clone() {
        plugin_updates.spawn_loop(shutdown_rx.clone());
    }

    // D251: analytics rollup retention prune at boot and every 24 h (independent of the
    // raw-records retention).
    let analytics_retention_days = resolved.config.telemetry.analytics_retention_days;
    atomic_router_telemetry::prune::prune_rollups_at_boot(&db, analytics_retention_days);
    atomic_router_telemetry::prune::spawn_rollups_daily(db.clone(), analytics_retention_days);

    // D147, D185: the background dynamic-catalog sync loop starts right after the readiness
    // line (first pass immediately, then every `catalog_check_interval_s`; 0 disables it).
    // `admin_settings_set` wakes it for an immediate pass on a setting change.
    let catalog_check_interval_s = limits.catalog_check_interval_s.max(0) as u64;
    let catalog_wake = Arc::new(tokio::sync::Notify::new());
    control.set_catalog_wake(catalog_wake.clone());
    if catalog_check_interval_s > 0 {
        atomic_router_catalog::refresh::spawn_catalog_sync_loop(
            db.clone(),
            host.clone(),
            resolved.managed_dir.clone(),
            catalog_check_interval_s,
            limits.catalog_sync_concurrency.max(1) as usize,
            catalog_wake,
        );
    }

    let data_router = atomic_router_ingress::router(ingress_state);
    let mcp_state = Arc::new(atomic_router_mcp::McpState {
        catalog,
        control: control.clone(),
        host: host.clone(),
        telemetry,
        config: atomic_router_mcp::McpConfig {
            tool_run_ms: timeouts.tool_run_ms.max(0) as u64,
            media_ms: timeouts.media_ms.max(0) as u64,
            total_ms: (timeouts.total_ms > 0).then_some(timeouts.total_ms as u64),
            refresh_min_interval_ms: limits.refresh_min_interval_ms.max(0) as u64,
            body_limit_bytes: limits.body_limit_bytes.max(1) as usize,
            reveal_secrets: resolved.config.mcp.reveal_secrets,
            require_token: resolved.config.mcp.require_token,
            data_tokens: resolved.config.auth.data_tokens.clone(),
            host_allowlist: mcp_allowlist,
            budget_usd: limits.budget_usd.max(0.0),
            budget_period: limits.budget_period.clone(),
            rate_limit_rpm: limits.rate_limit_rpm.max(0) as u64,
            allowed_origins: resolved.config.cors.allowed_origins.clone(),
        },
        managed_dir: resolved.managed_dir.clone(),
        rate_limiter: std::sync::Mutex::new(atomic_router_mcp::McpRateLimiter::new()),
        skills_cache: std::sync::Mutex::new(None),
    });
    let mcp_router = atomic_router_mcp::router(mcp_state);
    let admin_router = atomic_router_admin_ui::admin_listener(control.clone(), started);

    // D196: on SIGINT/SIGTERM stop serving and remove run.json (the RunGuard also removes
    // it on any early return or serve error).
    let data_shutdown = shutdown_rx.clone();
    let data_restart = restart_rx.clone();
    let mcp_shutdown = shutdown_rx.clone();
    let mcp_restart = restart_rx.clone();
    let admin_shutdown = shutdown_rx.clone();
    let admin_restart = restart_rx.clone();
    let servers_ready = Arc::new(tokio::sync::Notify::new());
    let ready_gate = servers_ready.clone();
    let servers = async move {
        // L6: this body starts on the first poll of the serve future, i.e. when the
        // listeners are actually being polled/served; only then clear `pending`.
        ready_gate.notify_one();
        tokio::try_join!(
            async {
                axum::serve(data_listener, data_router)
                    .with_graceful_shutdown(wait_shutdown(data_shutdown, data_restart))
                    .await
                    .context("data listener")
            },
            async {
                axum::serve(mcp_listener, mcp_router)
                    .with_graceful_shutdown(wait_shutdown(mcp_shutdown, mcp_restart))
                    .await
                    .context("mcp listener")
            },
            async {
                axum::serve(admin_listener, admin_router)
                    .with_graceful_shutdown(wait_shutdown(admin_shutdown, admin_restart))
                    .await
                    .context("admin listener")
            },
        )
    };
    tokio::pin!(servers);
    {
        let update = update.clone();
        tokio::spawn(async move {
            servers_ready.notified().await;
            let _ = tokio::task::spawn_blocking(move || update.mark_ready()).await;
        });
    }
    let pending_update_wins = || {
        atomic_router_update::boot_guard_pre_restart(
            &resolved.managed_dir,
            env!("CARGO_PKG_VERSION"),
        )
    };
    let mut cause = tokio::select! {
        cause = wait_shutdown_cause(shutdown_rx.clone(), restart_rx.clone()) => cause,
        result = &mut servers => {
            drop(run_guard);
            result?;
            // The servers can finish in the same poll as the watch flip (the graceful
            // shutdown future sees the restart watch); the restart flag still decides
            // whether this is a clean stop or an update restart (D247). A stop signal that
            // raced ahead of the update watch (a SIGTERM right after readiness) must also
            // take the restart path when a pending update targets another version (L3).
            if *restart_rx.borrow() || pending_update_wins() {
                return finish_restart(&original_args, update.install_path());
            }
            return Ok(ExitOutcome::Clean);
        }
    };
    // L3: a stop signal that arrives during the ~300 ms apply-to-restart window must
    // still complete the update restart (systemd `Restart=on-failure` ignores exit 0): a
    // pending update whose target differs from the running version wins over the signal.
    if cause == ShutdownCause::Signal && pending_update_wins() {
        cause = ShutdownCause::Restart;
    }
    let serve_result = match cause {
        ShutdownCause::Signal => {
            let result = (&mut servers).await;
            // The pending update may have been recorded while the servers drained.
            if pending_update_wins() {
                cause = ShutdownCause::Restart;
            }
            result
        }
        ShutdownCause::Restart => {
            // D247: stop accepting, drain up to `[update] drain_timeout_s` (race the three
            // servers against the deadline), then drop RunGuard (removes run.json) and
            // restart: exit 75 under a service supervisor, execv in the foreground.
            let drain_s = resolved.config.update.drain_timeout_s.max(0) as u64;
            match tokio::time::timeout(Duration::from_secs(drain_s), &mut servers).await {
                Ok(result) => result,
                Err(_) => {
                    tracing::warn!(
                        drain_timeout_s = drain_s,
                        "update restart drain deadline reached; restarting anyway"
                    );
                    Ok(((), (), ()))
                }
            }
        }
    };
    drop(run_guard);
    serve_result?;
    match cause {
        ShutdownCause::Signal => Ok(ExitOutcome::Clean),
        ShutdownCause::Restart => finish_restart(&original_args, update.install_path()),
    }
}

/// Completes an update restart (D247): exit 75 under a service supervisor, or `execv`
/// the replaced binary with the original argv in the foreground.
fn finish_restart(
    original_args: &[std::ffi::OsString],
    install_path: &Path,
) -> anyhow::Result<ExitOutcome> {
    match atomic_router_update::detect_mode() {
        atomic_router_update::RestartMode::Service => Ok(ExitOutcome::UpdateRestart),
        atomic_router_update::RestartMode::Foreground => {
            restart_foreground(original_args, install_path)?;
            Ok(ExitOutcome::Clean)
        }
    }
}

/// What ended the serving phase: a signal (clean stop) or an update restart (D247).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ShutdownCause {
    Signal,
    Restart,
}

/// Resolves when either the shutdown watch or the update restart watch flips to `true`.
async fn wait_shutdown(
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    mut restart: tokio::sync::watch::Receiver<bool>,
) {
    if *shutdown.borrow() || *restart.borrow() {
        return;
    }
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() { return; }
            }
            _ = restart.changed() => {
                if *restart.borrow() { return; }
            }
        }
    }
}

/// Resolves with the reason serving should stop (signal vs update restart, D247).
async fn wait_shutdown_cause(
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    mut restart: tokio::sync::watch::Receiver<bool>,
) -> ShutdownCause {
    if *restart.borrow() {
        return ShutdownCause::Restart;
    }
    if *shutdown.borrow() {
        return ShutdownCause::Signal;
    }
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return ShutdownCause::Signal;
                }
            }
            changed = restart.changed() => {
                if changed.is_err() || *restart.borrow() {
                    return ShutdownCause::Restart;
                }
            }
        }
    }
}

/// Builds the foreground-restart command for `install_path` (the boot-time resolved
/// executable path the updater replaced) with the original argv (`argv[0]` preserved).
/// Using the boot-time path avoids Linux `/proc/self/exe` reporting `... (deleted)` after
/// the binary was renamed over while running (M2).
fn foreground_command(
    install_path: &Path,
    original_args: &[std::ffi::OsString],
) -> std::process::Command {
    let mut command = std::process::Command::new(install_path);
    if let Some(arg0) = original_args.first() {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.arg0(arg0);
        }
        #[cfg(not(unix))]
        {
            let _ = arg0;
        }
    }
    command.args(original_args.iter().skip(1));
    command
}

/// Foreground update restart (D247): `execv` the replaced binary with the original argv
/// (same PID; `argv[0]` preserved). Only returns on error.
fn restart_foreground(
    original_args: &[std::ffi::OsString],
    install_path: &Path,
) -> anyhow::Result<()> {
    let command = foreground_command(install_path, original_args);
    let exe = command.get_program().to_os_string();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut command = command;
        let error = command.exec();
        anyhow::bail!("exec {} failed: {error}", Path::new(&exe).display());
    }
    #[cfg(not(unix))]
    {
        let mut command = command;
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

/// Waits for SIGINT (Ctrl-C) or SIGTERM (launchd/systemd stop).
///
/// The OS handlers are registered eagerly when this function is called (before the
/// readiness line): `tokio::signal::unix::signal` installs the handler immediately, so a
/// stop signal that arrives right after readiness is never lost to the default action
/// while the spawned task is still queued.
fn shutdown_signal() -> impl std::future::Future<Output = ()> {
    #[cfg(unix)]
    {
        let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
        let interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt());
        async move {
            match (terminate, interrupt) {
                (Ok(mut terminate), Ok(mut interrupt)) => {
                    tokio::select! {
                        _ = interrupt.recv() => {}
                        _ = terminate.recv() => {}
                    }
                }
                (Ok(mut terminate), Err(_)) => {
                    let _ = terminate.recv().await;
                }
                (Err(_), Ok(mut interrupt)) => {
                    let _ = interrupt.recv().await;
                }
                (Err(_), Err(_)) => {
                    let _ = tokio::signal::ctrl_c().await;
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let interrupt = tokio::signal::ctrl_c();
        async move {
            let _ = interrupt.await;
        }
    }
}

/// Installs `[plugins] default` ids whose plugin key is absent (D43, D77, D99). `fetch`
/// returns the asset bytes for an id; an unrecognized id, a failed fetch or a failed
/// install logs a warning and boot continues (retried next boot or by
/// `admin_plugins_install`). An installed version is never changed by boot.
///
/// Registry ids (`registry:<id>` / `registry:<owner>/<repo>:<id>`) are resolved against
/// the synced registry index before the fetch into `(github_id, expected_sha256)` and the
/// sha256 is verified after download (D261); a failure warns and boot continues.
///
/// M-5: missing default assets are fetched in parallel (bounded to 4 concurrent fetches)
/// before installing; a dynamic plugin's `sync()` is left to the background catalog loop
/// (the install marks it due), so boot no longer waits 6 × `sync_ms` behind the fetch.
pub async fn boot_default_plugins(
    ids: &[String],
    fetch: &(dyn Fn(&str) -> Result<Vec<u8>, String> + Sync),
    control: &atomic_router_control::Control,
) {
    let installed_keys: std::collections::HashSet<String> = control
        .db
        .list_plugins()
        .map(|plugins| {
            plugins
                .into_iter()
                .map(|plugin| plugin.plugin_key)
                .collect()
        })
        .unwrap_or_default();
    let mut missing: Vec<(String, String)> = Vec::new();
    let mut expected: std::collections::HashMap<String, std::collections::HashMap<String, String>> =
        std::collections::HashMap::new();
    for id in ids {
        let id_used = if id.starts_with("registry:") {
            let Some((registry, plugin_id)) =
                atomic_router_shared::naming::parse_registry_source(id)
            else {
                tracing::warn!(plugin = %id, "boot default registry id is not recognized");
                continue;
            };
            let resolved = control.resolve_registry_plugin(registry, &plugin_id).await;
            let (row, index, entry) = match resolved {
                Ok(resolved) => resolved,
                Err(error) => {
                    tracing::warn!(plugin = %id, error = %error, "boot default registry resolution failed");
                    continue;
                }
            };
            let host_contract = atomic_router_control::registries::host_contract_version();
            if entry.contract != host_contract {
                tracing::warn!(
                    plugin = %id,
                    contract = %entry.contract,
                    host_contract,
                    "boot default registry plugin is contract-incompatible"
                );
                continue;
            }
            if let Some(min) = &entry.min_router_version
                && let (Ok(required), Ok(current)) = (
                    semver::Version::parse(min),
                    semver::Version::parse(env!("CARGO_PKG_VERSION")),
                )
                && current < required
            {
                tracing::warn!(
                    plugin = %id,
                    required = %min,
                    current = env!("CARGO_PKG_VERSION"),
                    "boot default registry plugin needs a newer router"
                );
                continue;
            }
            let derived = format!("github:{}:{}:{}", row.repo, entry.version, entry.asset);
            let mut map = std::collections::HashMap::new();
            for candidate in &index.plugins {
                if candidate.version == entry.version {
                    map.insert(
                        format!("github:{}:{}", row.repo, candidate.asset),
                        candidate.sha256.clone(),
                    );
                }
            }
            expected.insert(derived.clone(), map);
            derived
        } else {
            id.clone()
        };
        let key = if id_used.starts_with("github:") {
            atomic_router_shared::naming::github_plugin_key(&id_used)
        } else {
            atomic_router_shared::naming::local_plugin_key(&id_used)
        };
        let Some(key) = key else {
            tracing::warn!(plugin = %id, "boot default plugin id is not recognized");
            continue;
        };
        if installed_keys.contains(&key) {
            continue;
        }
        missing.push((id_used, key));
    }
    if missing.is_empty() {
        return;
    }
    // Bounded-parallel fetch: up to 4 worker threads pull from the shared queue.
    let fetched: std::sync::Mutex<std::collections::HashMap<String, Result<Vec<u8>, String>>> =
        std::sync::Mutex::new(std::collections::HashMap::new());
    let cursor = std::sync::atomic::AtomicUsize::new(0);
    let workers = missing.len().min(4);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = cursor.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((id, _)) = missing.get(index) else {
                        break;
                    };
                    let result = fetch(id);
                    fetched
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(id.clone(), result);
                }
            });
        }
    });
    let fetched = fetched
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (id, key) in missing {
        let started = Instant::now();
        let bytes = match fetched.get(&id) {
            Some(Ok(bytes)) => bytes.clone(),
            Some(Err(error)) => {
                tracing::warn!(plugin = %id, error = %error, "boot default plugin fetch failed");
                continue;
            }
            None => {
                tracing::warn!(plugin = %id, "boot default plugin fetch produced no result");
                continue;
            }
        };
        let expected_map = expected.get(&id).cloned().unwrap_or_default();
        if let Some(want) = expected_map.get(&key)
            && &atomic_router_shared::naming::sha256_hex(&bytes) != want
        {
            tracing::warn!(
                plugin = %id,
                "boot default plugin sha256 mismatch; skipping install"
            );
            continue;
        }
        let install_ms = control.host.config().install_ms;
        let budget = Duration::from_millis(install_ms).saturating_sub(started.elapsed());
        if let Err(error) = control
            .install_bytes_with_expected(&id, bytes, budget, &expected_map)
            .await
        {
            tracing::warn!(plugin = %id, plugin_key = %key, error = %error, "boot default plugin install failed");
        }
    }
}

/// Fetches one boot-default plugin asset through the shared source parser (D263): a
/// GitHub id / release URL is an HTTP GET of `{ATOMIC_ROUTER_GITHUB_BASE_URL}/
/// <org>/<repo>/releases/download/<tag>/<asset>` (redirects followed, bounded by
/// `install_ms`, at most `max_plugin_bytes`, D99); a local path is read from disk (D77).
/// `releases/latest/download/<asset>` is resolved and pinned before the fetch.
fn fetch_default_asset(
    id: &str,
    install_ms: u64,
    max_plugin_bytes: u64,
) -> Result<Vec<u8>, String> {
    let parsed = atomic_router_control::plugins::parse_source(id).map_err(|e| e.message)?;
    let bytes = match parsed {
        atomic_router_control::plugins::ParsedSource::Local { path, .. } => {
            std::fs::read(&path).map_err(|error| format!("read {path}: {error}"))?
        }
        atomic_router_control::plugins::ParsedSource::Registry { .. } => {
            return Err(format!(
                "registry plugin id {id:?} must be expanded before fetch"
            ));
        }
        parsed @ (atomic_router_control::plugins::ParsedSource::Github { .. }
        | atomic_router_control::plugins::ParsedSource::GithubLatest { .. }) => {
            let deadline = Duration::from_millis(install_ms.max(1));
            let fetch = async {
                let parsed = atomic_router_control::plugins::resolve_latest_source(
                    parsed,
                    Instant::now() + deadline,
                )
                .await
                .map_err(|error| error.message)?;
                let atomic_router_control::plugins::ParsedSource::Github {
                    org,
                    repo,
                    tag,
                    asset,
                    ..
                } = parsed
                else {
                    return Err("unresolved plugin source".to_string());
                };
                let url = format!(
                    "{}/{org}/{repo}/releases/download/{tag}/{asset}",
                    atomic_router_control::plugins::github_base_url()
                );
                let response = atomic_router_control::plugins::github_fetch(
                    &url,
                    deadline,
                    max_plugin_bytes as usize,
                )
                .await?;
                if !(200..300).contains(&response.status) {
                    return Err(atomic_router_control::plugins::github_status_message(
                        &url,
                        response.status,
                    ));
                }
                Ok::<Vec<u8>, String>(response.body)
            };
            // `serve` runs on the multi-thread runtime (`#[tokio::main]`); boot's parallel
            // fetch workers call this from plain OS threads.
            match tokio::runtime::Handle::try_current() {
                Ok(handle)
                    if matches!(
                        handle.runtime_flavor(),
                        tokio::runtime::RuntimeFlavor::MultiThread
                    ) =>
                {
                    tokio::task::block_in_place(|| handle.block_on(fetch))?
                }
                Ok(_handle) => std::thread::scope(|scope| {
                    scope
                        .spawn(move || {
                            tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map_err(|error| error.to_string())?
                                .block_on(fetch)
                        })
                        .join()
                        .map_err(|_| "plugin fetch thread panicked".to_string())?
                })?,
                Err(_) => tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| error.to_string())?
                    .block_on(fetch)?,
            }
        }
    };
    if bytes.len() as u64 > max_plugin_bytes {
        return Err(format!(
            "plugin is {} bytes, above max_plugin_bytes {max_plugin_bytes}",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Binds one listener on its configured `host:port`. When the configured address cannot be
/// bound (e.g. another process holds the port), logs a WARN and binds the same host on an
/// OS-assigned port (`:0`) instead (D180); the actual bound address is what the readiness
/// line, the system-prompt MCP URL and the MCP Host allowlist use.
async fn bind_listener(name: &str, configured: &str) -> anyhow::Result<TcpListener> {
    match TcpListener::bind(configured).await {
        Ok(listener) => Ok(listener),
        Err(error) => {
            let fallback = fallback_addr(configured)?;
            let listener = TcpListener::bind(&fallback).await.with_context(|| {
                format!("bind {name} listener {configured} (and fallback {fallback}): {error}")
            })?;
            let bound = listener
                .local_addr()
                .with_context(|| format!("{name} local_addr"))?;
            tracing::warn!(
                listener = name,
                configured = %configured,
                bound = %bound,
                error = %error,
                "configured listener address unavailable; fell back to an OS-assigned port on the same host"
            );
            Ok(listener)
        }
    }
}

/// The same host as `configured` (`host:port`) on port 0 (OS-assigned).
fn fallback_addr(configured: &str) -> anyhow::Result<String> {
    let Some((host, _port)) = configured.rsplit_once(':') else {
        anyhow::bail!("listen address {configured:?} must be host:port");
    };
    Ok(format!("{host}:0"))
}

/// Logs a WARN line when a listener bound a non-loopback address (D136).
fn warn_non_loopback(name: &str, addr: std::net::SocketAddr, note: &str) {
    if !addr.ip().is_loopback() {
        tracing::warn!(
            listener = name,
            addr = %addr,
            "listener bound to a non-loopback address; {note}"
        );
    }
}

fn generate_admin_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("getrandom failed: {error}"))?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        token.push_str(&format!("{byte:02x}"));
    }
    Ok(token)
}

/// Generates a new token and atomically rewrites `<managed_dir>/admin.token` (mode 0600);
/// returns the path and token (D136).
fn write_admin_token(managed_dir: &Path) -> anyhow::Result<(PathBuf, String)> {
    std::fs::create_dir_all(managed_dir)?;
    let token = generate_admin_token()?;
    let path = managed_dir.join("admin.token");
    let tmp = managed_dir.join("admin.token.tmp");
    let _ = std::fs::remove_file(&tmp);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(token.as_bytes())?;
        file.sync_all()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, &token)?;
    }
    // Preserve the existing token file's owner/group (e.g. rotating as root for a service
    // user); best-effort — an unprivileged owner already matches.
    #[cfg(unix)]
    if let Ok(metadata) = std::fs::metadata(&path) {
        use std::os::unix::fs::MetadataExt;
        let _ = std::os::unix::fs::chown(&tmp, Some(metadata.uid()), Some(metadata.gid()));
    }
    std::fs::rename(&tmp, &path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok((path, token))
}

/// Loads `<managed_dir>/admin.token` or creates it on first boot: 32 random bytes as 64
/// hex chars, mode 0600; an existing token shorter than the minimum (or containing
/// whitespace) fails boot with a message pointing at `atomic-router rotate-admin-token`
/// (D69, D71, D136).
pub fn load_or_create_admin_token(managed_dir: &Path) -> anyhow::Result<String> {
    let path = managed_dir.join("admin.token");
    if path.exists() {
        let token =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let token = token.trim().to_string();
        anyhow::ensure!(
            atomic_router_control::auth::valid_token(&token),
            "admin token {} must be at least {} ASCII non-whitespace characters; run `atomic-router rotate-admin-token`",
            path.display(),
            atomic_router_control::auth::MIN_TOKEN_LEN
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        return Ok(token);
    }
    let (_path, token) = write_admin_token(managed_dir)?;
    Ok(token)
}

/// Options of `atomic-router auth <plugin>` (D272, D271).
#[derive(Debug, Clone, Default)]
pub struct AuthOptions {
    pub flow: Option<String>,
    pub no_browser: bool,
    pub complete: Option<String>,
    pub status: bool,
    pub disconnect: bool,
    pub timeout: Option<u64>,
}

fn path_segment(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// `atomic-router auth <plugin>`: drives the admin OAuth ops (`admin_plugin_oauth_*`) from
/// the CLI — start (optionally opening the browser), paste-redirect completion, status
/// polling and disconnect. Same REST ops as the admin UI.
pub async fn auth(
    cli_config: Option<PathBuf>,
    overrides: ListenOverrides,
    plugin: String,
    options: AuthOptions,
) -> anyhow::Result<()> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)?;
    let token_path = resolved.managed_dir.join("admin.token");
    let token = std::fs::read_to_string(&token_path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .ok_or_else(|| anyhow::anyhow!("admin token missing at {}", token_path.display()))?;
    let admin_addr = match runinfo::inspect(&resolved.managed_dir) {
        runinfo::RunState::Live(live) => live.admin,
        _ => overrides
            .admin
            .clone()
            .unwrap_or_else(|| resolved.config.listen.admin.clone()),
    };
    if admin_addr.ends_with(":0") {
        anyhow::bail!(
            "admin listener address {admin_addr} is not bound; pass --admin-addr or start the router"
        );
    }
    let base = format!(
        "{}/api/v1/admin/plugins/{}",
        atomic_router_control::connect::http_base_from_str(&admin_addr),
        path_segment(&plugin)
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let call = |method: reqwest::Method, url: String, body: Option<serde_json::Value>| {
        let client = client.clone();
        let token = token.clone();
        async move {
            let mut request = client.request(method, &url).bearer_auth(&token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await?;
            let status = response.status();
            let value: serde_json::Value = response
                .json()
                .await
                .unwrap_or_else(|_| serde_json::json!({"error": {"message": "invalid response"}}));
            if !status.is_success() {
                anyhow::bail!(
                    "{}: {}",
                    status.as_u16(),
                    value
                        .pointer("/error/message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("request failed")
                );
            }
            Ok::<_, anyhow::Error>(value)
        }
    };
    if options.status {
        let status = call(reqwest::Method::GET, format!("{base}/oauth"), None).await?;
        println!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(());
    }
    if options.disconnect {
        let removed = call(reqwest::Method::DELETE, format!("{base}/oauth"), None).await?;
        println!("{}", serde_json::to_string(&removed)?);
        return Ok(());
    }
    if let Some(redirect_url) = options.complete {
        let status = call(
            reqwest::Method::POST,
            format!("{base}/oauth/complete"),
            Some(serde_json::json!({"redirect_url": redirect_url})),
        )
        .await?;
        println!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(());
    }
    let started = call(
        reqwest::Method::POST,
        format!("{base}/oauth/start"),
        Some(serde_json::json!({
            "flow": options.flow,
            "open_browser": !options.no_browser,
        })),
    )
    .await?;
    if let Some(url) = started
        .get("authorization_url")
        .and_then(|value| value.as_str())
    {
        println!("authorization_url: {url}");
    }
    if let Some(uri) = started
        .get("verification_uri")
        .and_then(|value| value.as_str())
    {
        println!("verification_uri: {uri}");
    }
    if let Some(code) = started.get("user_code").and_then(|value| value.as_str()) {
        println!("user_code: {code}");
    }
    if started.get("status").and_then(|value| value.as_str()) == Some("connected") {
        println!("connected");
        return Ok(());
    }
    let flow_id = started
        .get("flow_id")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    use std::io::IsTerminal as _;
    let interactive = std::io::stdin().is_terminal() && !options.no_browser;
    if !interactive {
        println!(
            "flow_id: {flow_id}\ncomplete with: atomic-router auth {plugin} --complete '<redirect url>' (or poll --status)"
        );
        return Ok(());
    }
    let timeout_s = options
        .timeout
        .unwrap_or(resolved.config.oauth.flow_timeout_s.max(1) as u64);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_s);
    loop {
        let status = call(reqwest::Method::GET, format!("{base}/oauth"), None).await?;
        match status.get("status").and_then(|value| value.as_str()) {
            Some("connected") => {
                println!("connected");
                return Ok(());
            }
            Some("failed") | Some("expired") | Some("needs_reauth") => {
                println!(
                    "{}: {}",
                    status["status"],
                    status
                        .get("last_error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                );
                anyhow::bail!("oauth flow did not complete");
            }
            _ => {}
        }
        if std::time::Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for authorization after {timeout_s}s");
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// `atomic-router connect`: prints a copy-pasteable connection summary (data/MCP/admin
/// URLs, client API key guidance, admin token path, a snippet per client and the MCP
/// skills URI; D192). Reads the running router's `<managed_dir>/run.json` (D196) to report
/// the ACTUAL bound addresses: when live it reads `GET /api/v1/admin/connect` from the
/// recorded admin listener (or, if that fails, uses the recorded addresses); when `run.json`
/// is absent or stale it probes the `--admin-addr` override first, then the configured
/// admin listener and a stale run.json's admin listener (D232), and otherwise falls back to
/// the configured addresses with a note naming the log/readiness line and the admin UI.
/// Never prints the false "not answering" note for a live router.
pub async fn connect(
    cli_config: Option<PathBuf>,
    overrides: ListenOverrides,
) -> anyhow::Result<()> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let mut resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)?;
    atomic_router_config::schema::apply_listen_overrides(
        &mut resolved.config,
        overrides.data.as_deref(),
        overrides.mcp.as_deref(),
        overrides.admin.as_deref(),
    )?;
    let token_path = resolved.managed_dir.join("admin.token");
    let token = std::fs::read_to_string(&token_path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let state = runinfo::inspect(&resolved.managed_dir);
    let (info, note) = match &state {
        runinfo::RunState::Live(live) => {
            match fetch_connect_info_at(&live.admin, token.as_deref()).await {
                Some(info) => (info, None),
                None => {
                    let info = connect_info_from_addrs(
                        &live.data,
                        &live.mcp,
                        &live.admin,
                        &resolved,
                        &token_path,
                    );
                    let note = format!(
                        "Note: live bound addresses were read from {}; the admin `/api/v1/admin/connect` endpoint did not answer (missing admin token or a different token), so catalog counts are omitted.",
                        resolved.managed_dir.join(runinfo::RUN_FILE_NAME).display()
                    );
                    (info, Some(note))
                }
            }
        }
        _ => {
            // Not live via run.json: try the admin listeners we can name (CLI overrides
            // first, then the config listener and a stale run.json's admin listener).
            let mut candidates: Vec<String> = Vec::new();
            let mut push_candidate = |addr: String| {
                if !addr.is_empty() && !candidates.contains(&addr) {
                    candidates.push(addr);
                }
            };
            let listen = &resolved.config.listen;
            if let Some(admin) = &overrides.admin {
                push_candidate(admin.clone());
            }
            push_candidate(listen.admin.clone());
            if let runinfo::RunState::Stale {
                info: Some(stale), ..
            } = &state
            {
                push_candidate(stale.admin.clone());
            }
            candidates.retain(|addr| addr.rsplit_once(':').is_some_and(|(_, port)| port != "0"));
            let mut found = None;
            for candidate in candidates {
                if let Some(info) = fetch_connect_info_at(&candidate, token.as_deref()).await {
                    found = Some(info);
                    break;
                }
            }
            match found {
                Some(info) => (info, None),
                None => {
                    let data_url = atomic_router_control::connect::http_base_from_str(
                        &overrides
                            .data
                            .clone()
                            .unwrap_or_else(|| resolved.config.listen.data.clone()),
                    );
                    let admin_base = atomic_router_control::connect::http_base_from_str(
                        &overrides
                            .admin
                            .clone()
                            .unwrap_or_else(|| resolved.config.listen.admin.clone()),
                    );
                    let mcp_base = atomic_router_control::connect::http_base_from_str(
                        &overrides
                            .mcp
                            .clone()
                            .unwrap_or_else(|| resolved.config.listen.mcp.clone()),
                    );
                    let mcp_url = format!("{mcp_base}/mcp");
                    let admin_url = format!("{admin_base}/api/v1/admin");
                    let ui_url = format!("{admin_base}/");
                    let token_path_display = token_path.display().to_string();
                    let info = atomic_router_control::connect::connect_info_json(
                        atomic_router_control::connect::ConnectInfoParts {
                            data_url: &data_url,
                            mcp_url: &mcp_url,
                            admin_url: &admin_url,
                            ui_url: &ui_url,
                            admin_token_path: &token_path_display,
                            data_tokens_count: resolved.config.auth.data_tokens.len(),
                            mcp_requires_token: resolved.config.mcp.require_token,
                            models: serde_json::json!({}),
                            plugins: 0,
                            tools: 0,
                            update: None,
                        },
                    );
                    let log_hint = resolved
                        .managed_dir
                        .join("logs")
                        .join("atomic-router.err.log");
                    let note = match &state {
                        runinfo::RunState::Absent => format!(
                            "Note: these are the configured addresses — no live router is recorded in {} yet. Once the router is running, re-run `atomic-router connect` (it reads run.json), or look at the `listening data=<addr> mcp=<addr> admin=<addr>` readiness line on stderr / in the service log ({}) or the admin UI Connect page for the actual bound URLs.",
                            resolved.managed_dir.join(runinfo::RUN_FILE_NAME).display(),
                            log_hint.display()
                        ),
                        runinfo::RunState::Stale { reason, .. } => format!(
                            "Note: these are the configured addresses — {} is stale ({reason}). Re-run `atomic-router connect` once the router answers, or read the `listening data=<addr> mcp=<addr> admin=<addr>` readiness line on stderr / in the service log ({}) or the admin UI Connect page.",
                            resolved.managed_dir.join(runinfo::RUN_FILE_NAME).display(),
                            log_hint.display()
                        ),
                        runinfo::RunState::Live(_) => String::new(),
                    };
                    (info, Some(note))
                }
            }
        }
    };
    print!(
        "{}",
        atomic_router_control::connect::render_connect_summary(&info)
    );
    if let Some(note) = note
        && !note.is_empty()
    {
        println!("\n{note}");
    }
    Ok(())
}

/// Builds a `connect_info_json`-shaped value from bound listener addresses (live run.json
/// fallback when the admin `/api/v1/admin/connect` endpoint did not answer).
fn connect_info_from_addrs(
    data: &str,
    mcp: &str,
    admin: &str,
    resolved: &ResolvedConfig,
    token_path: &Path,
) -> serde_json::Value {
    let data_url = atomic_router_control::connect::http_base_from_str(data);
    let mcp_url = format!(
        "{}/mcp",
        atomic_router_control::connect::http_base_from_str(mcp)
    );
    let admin_base = atomic_router_control::connect::http_base_from_str(admin);
    let admin_url = format!("{admin_base}/api/v1/admin");
    let ui_url = format!("{admin_base}/");
    let token_path_display = token_path.display().to_string();
    atomic_router_control::connect::connect_info_json(
        atomic_router_control::connect::ConnectInfoParts {
            data_url: &data_url,
            mcp_url: &mcp_url,
            admin_url: &admin_url,
            ui_url: &ui_url,
            admin_token_path: &token_path_display,
            data_tokens_count: resolved.config.auth.data_tokens.len(),
            mcp_requires_token: resolved.config.mcp.require_token,
            models: serde_json::json!({}),
            plugins: 0,
            tools: 0,
            update: None,
        },
    )
}

/// Fetches `GET /api/v1/admin/connect` from an admin listener address when a local admin
/// token is present; `None` on any connect/auth/parse failure (CLI fallback).
async fn fetch_connect_info_at(admin_addr: &str, token: Option<&str>) -> Option<serde_json::Value> {
    let token = token?;
    let base = atomic_router_control::connect::http_base_from_str(admin_addr);
    if base.ends_with(":0") {
        return None;
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .ok()?;
    let response = client
        .get(format!("{base}/api/v1/admin/connect"))
        .bearer_auth(token)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<serde_json::Value>().await.ok()
}

/// D199: tightens the managed directory tree: `0700` for state/plugin/data directories and
/// `0600` for files (`admin.token`, `config.toml`, `run.json`, `module.wasm`, plugin data,
/// logs). Symlinks are skipped; failures log a WARN and boot continues.
#[cfg(unix)]
fn tighten_managed_permissions(managed_dir: &Path, config_path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    fn chmod(path: &Path, mode: u32) {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return;
        };
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.permissions().mode() & 0o777 == mode {
            return;
        }
        if let Err(error) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)) {
            tracing::warn!(path = %path.display(), error = %error, "could not tighten permissions");
        }
    }

    fn tighten_tree(dir: &Path, depth: usize) {
        if depth > 4 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                chmod(&path, 0o700);
                tighten_tree(&path, depth + 1);
            } else if meta.is_file() {
                chmod(&path, 0o600);
            }
        }
    }

    chmod(managed_dir, 0o700);
    for sub in ["plugins", "models", "logs"] {
        let path = managed_dir.join(sub);
        if path.exists() {
            chmod(&path, 0o700);
        }
    }
    for file in ["admin.token", "run.json", "config.toml"] {
        chmod(&managed_dir.join(file), 0o600);
    }
    chmod(config_path, 0o600);
    let plugins = managed_dir.join("plugins");
    if let Ok(entries) = std::fs::read_dir(&plugins) {
        for entry in entries.flatten() {
            let dir = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            chmod(&dir, 0o700);
            chmod(&dir.join("module.wasm"), 0o600);
            let data = dir.join("data");
            if data.exists() {
                chmod(&data, 0o700);
                tighten_tree(&data, 0);
            }
        }
    }
    let logs = managed_dir.join("logs");
    if logs.is_dir() {
        tighten_tree(&logs, 0);
    }
}

#[cfg(not(unix))]
fn tighten_managed_permissions(_managed_dir: &Path, _config_path: &Path) {}

/// `atomic-router rotate-admin-token`: writes a fresh 32-byte hex token to
/// `<managed_dir>/admin.token` (0600, atomic replace). A running router re-reads the file
/// on every request, so the old token stops working immediately (D136).
pub async fn rotate_admin_token(cli_config: Option<PathBuf>) -> anyhow::Result<()> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    let resolved = atomic_router_config::bootstrap::load(cli_config.as_deref(), &home)?;
    let (path, _token) = write_admin_token(&resolved.managed_dir)?;
    println!("rotated admin token: {}", path.display());
    Ok(())
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn foreground_command_uses_explicit_install_path_and_preserves_argv() {
        let args = vec![
            OsString::from("my-argv0"),
            OsString::from("-c"),
            OsString::from("printf '%s' \"$0\""),
        ];
        let mut command = foreground_command(Path::new("/bin/sh"), &args);
        let output = command.output().expect("run explicit install path");
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "my-argv0");
    }
}
