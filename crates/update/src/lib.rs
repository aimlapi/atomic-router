//! Self-update for atomic-router (D247): GitHub release check (stable web redirect /
//! prerelease REST list with ETag), minisign Ed25519 verification of `SHA256SUMS`, staged
//! download + `--version` check, apply/restart (exit 75 under a service supervisor, `execv`
//! in the foreground), crash-loop guard and the post-update default-plugin refresh.
//!
//! Shapes and ops: `spec/data-shapes.md` §2 `[update]` and §6 (update ops, `UpdateInfo`);
//! behaviour: ADR D247; research `r1-auto-update`.

use std::cmp::Ordering as CmpOrdering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atomic_router_config::schema::UpdateConfig;
use atomic_router_shared::error::{ErrorKind, RouterError};
use semver::Version;
use tokio::sync::watch;

pub mod apply;
pub mod boot_guard;
pub mod github;
pub mod r#loop;
pub mod plugins;
pub mod pubkey;
pub mod stage;
pub mod state;
pub mod tar;
pub mod target;
pub mod verify;

pub use apply::{ApplyAck, ApplyError, RestartMode, apply, detect_mode};
pub use boot_guard::{
    BootGuardOutcome, boot_guard, boot_guard_at, boot_guard_pre_restart, mark_ready,
};
pub use github::{Downloaded, GithubError, Release, ReleaseAsset, ReleasesOutcome};
pub use r#loop::{next_wait, next_wait_at, spawn_loop};
pub use plugins::{
    PluginRefreshError, PluginRefresher, RefreshCandidate, default_provider_assets,
    github_source_ref, refresh_candidates,
};
pub use stage::{stage, verify_binary_version};
pub use state::{
    Backoff, LastBound, Pending, PluginError, StagedBinary, StagedRelease, UpdateDownload,
    UpdateError, UpdateErrorKind, UpdateInfo, UpdateLatest, UpdateState, UpdateStatus,
};
pub use tar::{TarError, extract_binary};
pub use target::{asset_name, current_asset, current_target};
pub use verify::{VerifyError, expected_sha256, sha256_hex, verify_sums_signature};

/// Persistent state schema version (`state.json` `schema` field).
pub const UPDATE_SCHEMA: u32 = 1;

/// The running router's version (`CARGO_PKG_VERSION`).
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Parses a release tag into a semver version: `v0.4.0`, `0.4.0` or a per-plugin tag
/// `<plugin-id>-v0.4.0` (e.g. `exa-v0.1.0`, D344). `None` for non-semver tags (ignored
/// when choosing a release).
pub fn parse_tag_version(tag: &str) -> Option<Version> {
    let trimmed = tag.trim();
    if trimmed.is_empty() || trimmed != tag {
        return None;
    }
    let stripped = match trimmed.strip_prefix('v') {
        Some(rest) => rest,
        None => match trimmed.split_once("-v") {
            Some((prefix, rest))
                if !prefix.is_empty()
                    && prefix
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') =>
            {
                rest
            }
            _ if trimmed.starts_with(|c: char| c.is_ascii_digit()) => trimmed,
            _ => return None,
        },
    };
    if stripped.is_empty() || stripped.starts_with('v') {
        return None;
    }
    Version::parse(stripped).ok()
}

/// `true` when `candidate_tag` is a valid semver release newer than `current_version`.
pub fn is_newer_version(current_version: &str, candidate_tag: &str) -> bool {
    let Some(current) = parse_tag_version(current_version) else {
        return false;
    };
    parse_tag_version(candidate_tag)
        .is_some_and(|candidate| candidate.cmp_precedence(&current) == CmpOrdering::Greater)
}

/// L8: the admin UI renders `release_url` as an href; accept only `https://` URLs from
/// the API and fall back to the deterministic GitHub release URL otherwise.
pub fn https_release_url(
    candidate: Option<&str>,
    github_base_url: &str,
    repo: &str,
    tag: &str,
) -> String {
    match candidate {
        Some(url) if url.starts_with("https://") => url.to_string(),
        _ => format!("{github_base_url}/{repo}/releases/tag/{tag}"),
    }
}

/// Resolves the path of the running executable (symlinks resolved).
pub(crate) fn resolve_exe() -> PathBuf {
    let raw = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("atomic-router"));
    fs::canonicalize(&raw).unwrap_or(raw)
}

/// Pseudo-random number in `[0, 1)` derived from time, pid and a process counter.
pub fn random_unit() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let counter = state::next_counter();
    let mut x = nanos ^ (pid << 32) ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    subsec_unit(x)
}

fn subsec_unit(x: u64) -> f64 {
    (x >> 11) as f64 / (1u64 << 53) as f64
}

fn env_trimmed(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The update service facade used by the admin ops and wired at boot by the composition
/// root. All fields are immutable after `load`; state is persisted through
/// `<managed_dir>/updates/state.json`.
pub struct UpdateService {
    config: UpdateConfig,
    managed_dir: PathBuf,
    state_dir: PathBuf,
    install_path: PathBuf,
    github_base_url: String,
    github_api_base_url: String,
    token: Option<String>,
    pubkey: String,
    client: reqwest::Client,
    state: Mutex<UpdateState>,
    in_flight: AtomicBool,
    internal_restart_tx: watch::Sender<bool>,
    restart_tx: Mutex<Option<watch::Sender<bool>>>,
    plugin_refresher: Mutex<Option<Arc<dyn PluginRefresher>>>,
    /// Non-zero while this service holds the cross-process `.lock` (stage/apply).
    lock_held: AtomicUsize,
}

/// Guard for the cross-process `.lock` held by `stage`/`apply`; decrements the service's
/// lock counter on drop.
pub(crate) struct HeldUpdateLock {
    _lock: state::UpdateLock,
    service: Arc<UpdateService>,
}

impl Drop for HeldUpdateLock {
    fn drop(&mut self) {
        self.service.lock_held.fetch_sub(1, Ordering::SeqCst);
    }
}

struct InFlightGuard<'a>(&'a AtomicBool);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl UpdateService {
    /// Loads the service from `config` and `managed_dir`; resolves the running
    /// executable and the env seams `ATOMIC_ROUTER_GITHUB_TOKEN`,
    /// `ATOMIC_ROUTER_GITHUB_BASE_URL`, `ATOMIC_ROUTER_GITHUB_API_BASE_URL`.
    pub fn load(config: UpdateConfig, managed_dir: PathBuf) -> Arc<Self> {
        let install_path = resolve_exe();
        let base_url = env_trimmed("ATOMIC_ROUTER_GITHUB_BASE_URL")
            .unwrap_or_else(|| "https://github.com".to_string());
        let api_base_url = env_trimmed("ATOMIC_ROUTER_GITHUB_API_BASE_URL")
            .unwrap_or_else(|| "https://api.github.com".to_string());
        let token = env_trimmed("ATOMIC_ROUTER_GITHUB_TOKEN");
        Self::load_with_endpoints(
            config,
            managed_dir,
            install_path,
            base_url,
            api_base_url,
            token,
        )
    }

    /// [`load`] with an explicit install path (tests, integration).
    pub fn load_with_install(
        config: UpdateConfig,
        managed_dir: PathBuf,
        install_path: PathBuf,
    ) -> Arc<Self> {
        let base_url = env_trimmed("ATOMIC_ROUTER_GITHUB_BASE_URL")
            .unwrap_or_else(|| "https://github.com".to_string());
        let api_base_url = env_trimmed("ATOMIC_ROUTER_GITHUB_API_BASE_URL")
            .unwrap_or_else(|| "https://api.github.com".to_string());
        let token = env_trimmed("ATOMIC_ROUTER_GITHUB_TOKEN");
        Self::load_with_endpoints(
            config,
            managed_dir,
            install_path,
            base_url,
            api_base_url,
            token,
        )
    }

    /// [`load`] with explicit endpoints and token (tests, integration, forks).
    pub fn load_with_endpoints(
        config: UpdateConfig,
        managed_dir: PathBuf,
        install_path: PathBuf,
        github_base_url: String,
        github_api_base_url: String,
        token: Option<String>,
    ) -> Arc<Self> {
        let state_dir = managed_dir.join("updates");
        let state = state::load(&state_dir);
        let pubkey = if config.minisign_pubkey.trim().is_empty() {
            pubkey::BUILTIN_PUBKEY.to_string()
        } else {
            config.minisign_pubkey.clone()
        };
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let (internal_restart_tx, _) = watch::channel(false);
        Arc::new(Self {
            config,
            managed_dir,
            state_dir,
            install_path,
            github_base_url: github_base_url.trim_end_matches('/').to_string(),
            github_api_base_url: github_api_base_url.trim_end_matches('/').to_string(),
            token: token.filter(|value| !value.is_empty()),
            pubkey,
            client,
            state: Mutex::new(state),
            in_flight: AtomicBool::new(false),
            internal_restart_tx,
            restart_tx: Mutex::new(None),
            plugin_refresher: Mutex::new(None),
            lock_held: AtomicUsize::new(0),
        })
    }

    /// The directory holding `state.json`, staged versions, `previous/` and `.lock`.
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// The installed executable path the updater replaces (resolved symlinks).
    pub fn install_path(&self) -> &Path {
        &self.install_path
    }

    /// Effective `[update]` config.
    pub fn config(&self) -> &UpdateConfig {
        &self.config
    }

    pub(crate) fn github_base_url(&self) -> &str {
        &self.github_base_url
    }

    #[allow(dead_code)]
    pub(crate) fn github_api_base_url(&self) -> &str {
        &self.github_api_base_url
    }

    pub(crate) fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    pub(crate) fn pubkey(&self) -> &str {
        &self.pubkey
    }

    pub(crate) fn http_client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Acquires the cross-process `.lock` for this service and remembers that it is held
    /// so nested `with_state` calls do not try to re-acquire it (and do not depend on the
    /// async task staying on one thread).
    pub(crate) fn hold_lock(self: &Arc<Self>) -> Result<HeldUpdateLock, state::LockError> {
        let lock = state::lock(&self.state_dir)?;
        self.lock_held.fetch_add(1, Ordering::SeqCst);
        Ok(HeldUpdateLock {
            _lock: lock,
            service: Arc::clone(self),
        })
    }

    /// Snapshot of the persistent state.
    pub fn state_snapshot(&self) -> UpdateState {
        self.state_read(Clone::clone)
    }

    pub(crate) fn state_read<R>(&self, f: impl FnOnce(&UpdateState) -> R) -> R {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// Mutates the state in memory and persists it atomically. L10: takes the
    /// cross-process `.lock` and reloads `state.json` before mutating so two instances on
    /// one managed directory do not lose each other's updates.
    pub(crate) fn with_state<R>(&self, f: impl FnOnce(&mut UpdateState) -> R) -> R {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let already_held = self.lock_held.load(Ordering::SeqCst) > 0;
        let lock = if already_held {
            None
        } else {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match state::lock(&self.state_dir) {
                    Ok(lock) => break Some(lock),
                    Err(state::LockError::Locked(_)) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => {
                        tracing::warn!("failed to lock update state: {error}");
                        break None;
                    }
                }
            }
        };
        if lock.is_some() {
            *guard = state::load(&self.state_dir);
        }
        let result = f(&mut guard);
        if let Err(error) = state::save(&self.state_dir, &guard) {
            tracing::warn!("failed to persist update state: {error}");
        }
        drop(lock);
        result
    }

    /// The `UpdateInfo` response (reads state + in-memory job only, no network).
    pub fn info(&self) -> UpdateInfo {
        let state = self.state_snapshot();
        let mut info = UpdateInfo::from_state(current_version(), &self.config, &state);
        if let Some(latest) = info.latest.as_mut() {
            // L8: only ever serve an https:// release URL.
            latest.release_url = https_release_url(
                Some(&latest.release_url),
                &self.github_base_url,
                &self.config.repo,
                &latest.tag,
            );
        }
        info
    }

    /// Triggers an immediate check and (when a newer release exists) download + stage.
    /// Single-flight: if a check/download is already running, returns the current
    /// `UpdateInfo` without starting a second one. With `enabled = false` returns
    /// `enabled: false`, `status: "idle"`.
    pub async fn check_now(self: &Arc<Self>) -> UpdateInfo {
        self.check_inner(true).await
    }

    /// Background-loop check (does not retry a version recorded in `failed_version`).
    pub async fn check_background(self: &Arc<Self>) -> UpdateInfo {
        self.check_inner(false).await
    }

    async fn check_inner(self: &Arc<Self>, manual: bool) -> UpdateInfo {
        if !self.config.enabled {
            return self.info();
        }
        if self.state_read(|st| st.status) == UpdateStatus::Applying {
            return self.info();
        }
        if self
            .in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return self.info();
        }
        let _guard = InFlightGuard(&self.in_flight);
        if let Err(error) = self.run_check(manual).await {
            self.record_failure(error);
        }
        self.info()
    }

    async fn run_check(self: &Arc<Self>, manual: bool) -> Result<(), UpdateError> {
        let now = state::now_rfc3339();
        self.with_state(|st| {
            st.status = UpdateStatus::Checking;
            st.checked_at = Some(now.clone());
            st.download = None;
        });
        let Some(asset) = target::current_asset() else {
            return Err(UpdateError::new(
                UpdateErrorKind::UnsupportedPlatform,
                format!("unsupported target triple {}", target::current_target()),
            ));
        };
        let asset = asset.to_string();
        let repo = self.config.repo.clone();

        // Discover the candidate release.
        struct Candidate {
            version: Version,
            version_string: String,
            tag: String,
            release_url: String,
            asset: String,
            size: Option<u64>,
            sha256: Option<String>,
        }
        let (candidate, etag_update) = if self.config.channel == "prerelease" {
            let etag = self.state_read(|st| st.api_etag.clone());
            let outcome = github::releases(
                self.http_client(),
                &self.github_api_base_url,
                &repo,
                self.token(),
                etag.as_deref(),
            )
            .await
            .map_err(GithubError::into_update_error)?;
            let (etag, releases) = match outcome {
                ReleasesOutcome::NotModified => {
                    let removed = self.with_state(|st| {
                        st.last_success_at = Some(now.clone());
                        st.backoff = Backoff::default();
                        st.last_error = None;
                        if st.status == UpdateStatus::Checking {
                            st.status = status_from_state(st);
                        }
                        None::<String>
                    });
                    let _ = removed;
                    return Ok(());
                }
                ReleasesOutcome::List { etag, releases } => (etag, releases),
            };
            let mut best: Option<(Version, Release)> = None;
            for release in releases {
                if release.draft {
                    continue;
                }
                let Some(version) = parse_tag_version(&release.tag_name) else {
                    continue;
                };
                if best
                    .as_ref()
                    .is_none_or(|(current_best, _)| version > *current_best)
                {
                    best = Some((version, release));
                }
            }
            let Some((version, release)) = best else {
                return self.finish_up_to_date(&now, etag);
            };
            let Some(asset_meta) = release.assets.iter().find(|a| a.name == asset) else {
                return Err(UpdateError::new(
                    UpdateErrorKind::UnsupportedPlatform,
                    format!("release {} has no asset {asset}", release.tag_name),
                ));
            };
            let sha256 = asset_meta
                .digest
                .as_deref()
                .and_then(|digest| digest.strip_prefix("sha256:"))
                .map(|hex| hex.to_ascii_lowercase());
            let release_url = https_release_url(
                release.html_url.as_deref(),
                &self.github_base_url,
                &repo,
                &release.tag_name,
            );
            (
                Candidate {
                    version_string: version.to_string(),
                    version,
                    tag: release.tag_name,
                    release_url,
                    asset: asset.clone(),
                    size: Some(asset_meta.size),
                    sha256,
                },
                etag,
            )
        } else {
            let (tag, release_url) = github::latest_tag(
                self.http_client(),
                &repo,
                self.token(),
                &self.github_base_url,
            )
            .await
            .map_err(GithubError::into_update_error)?;
            let Some(version) = parse_tag_version(&tag) else {
                return Err(UpdateError::new(
                    UpdateErrorKind::Other,
                    format!("release tag {tag:?} is not valid semver"),
                ));
            };
            (
                Candidate {
                    version_string: version.to_string(),
                    version,
                    tag,
                    release_url,
                    asset: asset.clone(),
                    size: None,
                    sha256: None,
                },
                None,
            )
        };

        let current = Version::parse(current_version()).map_err(|error| {
            UpdateError::new(UpdateErrorKind::Other, format!("current version: {error}"))
        })?;
        let ignored = self.state_read(|st| st.ignored_version.clone());
        let candidate_ignored = ignored.as_deref() == Some(candidate.version_string.as_str());
        if candidate.version.cmp_precedence(&current) != CmpOrdering::Greater || candidate_ignored {
            if let Some(etag) = etag_update {
                self.with_state(|st| st.api_etag = Some(etag));
            }
            return self.finish_up_to_date(&now, None);
        }

        let staged_now = self.state_read(|st| st.staged.clone());
        let staged_same = staged_now
            .as_ref()
            .filter(|staged| {
                staged.version == candidate.version_string && Path::new(&staged.path).is_file()
            })
            .cloned();
        let failed = self.state_read(|st| st.failed_version.clone());
        let mut latest = UpdateLatest {
            version: candidate.version_string.clone(),
            tag: candidate.tag.clone(),
            release_url: candidate.release_url.clone(),
            asset: candidate.asset.clone(),
            size: candidate.size,
            sha256: candidate.sha256.clone(),
            signature_verified: false,
        };
        if let Some(staged) = &staged_same {
            latest.size = Some(staged.size);
            latest.sha256 = Some(staged.sha256.clone());
            latest.signature_verified = staged.signature_verified;
        }
        self.with_state(|st| {
            if let Some(etag) = etag_update {
                st.api_etag = Some(etag);
            }
            st.latest = Some(latest);
            st.last_success_at = Some(now.clone());
            st.backoff = Backoff::default();
            st.last_error = None;
            if manual {
                st.failed_version = None;
            }
            st.status = if staged_same.is_some() {
                UpdateStatus::Staged
            } else {
                UpdateStatus::Available
            };
        });
        if staged_same.is_some() {
            return Ok(());
        }
        let skip_auto_stage =
            !manual && failed.as_deref() == Some(candidate.version_string.as_str());
        if skip_auto_stage {
            return Ok(());
        }
        stage::stage(self).await
    }

    fn finish_up_to_date(&self, now: &str, etag: Option<String>) -> Result<(), UpdateError> {
        let removed_stage = self.with_state(|st| {
            if let Some(etag) = etag {
                st.api_etag = Some(etag);
            }
            let removed = st.staged.take().map(|staged| staged.version);
            st.latest = None;
            st.download = None;
            st.status = UpdateStatus::Idle;
            st.last_success_at = Some(now.to_string());
            st.backoff = Backoff::default();
            st.last_error = None;
            removed
        });
        if let Some(version) = removed_stage
            && version != current_version()
        {
            let _ = fs::remove_dir_all(self.state_dir.join(version));
        }
        Ok(())
    }

    fn record_failure(&self, mut error: UpdateError) {
        let now_ms = state::unix_ms_now();
        let server_delay = error
            .retry_at
            .as_deref()
            .and_then(state::parse_rfc3339_ms)
            .map(|at| at.saturating_sub(now_ms));
        let failures = self.state_read(|st| st.backoff.failures.saturating_add(1));
        let jitter_permille = ((random_unit() * 200.0) as i64) - 100;
        let delay_ms = r#loop::backoff_delay_ms(failures, server_delay, jitter_permille);
        let next_at = state::rfc3339_from_unix_ms(now_ms + delay_ms);
        error.retry_at = Some(next_at.clone());
        self.with_state(|st| {
            st.backoff.failures = failures;
            st.backoff.next_check_at = Some(next_at);
            st.last_error = Some(error);
            st.status = UpdateStatus::Error;
            st.download = None;
        });
    }

    /// `POST /update/ignore`: skips one exact version, clears its stage and returns the
    /// resulting info (`status: idle`). Bad/empty versions are `invalid_request` with
    /// `details.field = "version"`.
    pub async fn ignore(&self, version: &str) -> Result<UpdateInfo, RouterError> {
        let trimmed = version.trim();
        let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let Some(parsed) = Version::parse(stripped)
            .ok()
            .filter(|_| !stripped.is_empty())
        else {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("version must be a semver version, got {version:?}"),
            )
            .with_field("version"));
        };
        let normalized = parsed.to_string();
        let removed_dir = self.with_state(|st| {
            st.ignored_version = Some(normalized.clone());
            if st
                .latest
                .as_ref()
                .is_some_and(|latest| latest.version == normalized)
            {
                st.latest = None;
            }
            let mut removed = None;
            if st
                .staged
                .as_ref()
                .is_some_and(|staged| staged.version == normalized)
            {
                removed = st.staged.take().map(|staged| staged.version);
            }
            st.download = None;
            if st.status != UpdateStatus::Applying {
                st.status = UpdateStatus::Idle;
            }
            removed
        });
        if let Some(version) = removed_dir {
            let _ = fs::remove_dir_all(self.state_dir.join(version));
        }
        Ok(self.info())
    }

    /// `POST /update/ignore` with `{"version": null}`: clears `ignored_version`.
    pub fn clear_ignored(&self) -> UpdateInfo {
        self.with_state(|st| {
            st.ignored_version = None;
        });
        self.info()
    }

    /// `POST /update/apply`: validates the staged update and schedules the restart.
    pub async fn apply(self: &Arc<Self>) -> Result<ApplyAck, ApplyError> {
        apply::apply(self).await
    }

    /// Spawns the background update loop (after readiness). Registers `restart_tx` for
    /// `apply`'s restart signal.
    pub fn spawn_loop(
        self: &Arc<Self>,
        restart_tx: watch::Sender<bool>,
        shutdown: watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        spawn_loop(Arc::clone(self), restart_tx, shutdown)
    }

    /// Runs the boot guard before the database/listeners (may exit 75 on rollback).
    pub fn boot_guard(&self) {
        boot_guard(&self.managed_dir, current_version());
    }

    /// Clears `pending` after readiness and triggers the plugin refresh when a binary
    /// update just completed.
    pub fn mark_ready(self: &Arc<Self>) {
        boot_guard::mark_ready(self);
    }

    /// A receiver for the restart signal triggered by a successful `apply`.
    pub fn restart_rx(&self) -> watch::Receiver<bool> {
        self.internal_restart_tx.subscribe()
    }

    /// Stores the composition root's restart sender (also done by [`spawn_loop`]).
    pub fn set_restart_sender(&self, tx: watch::Sender<bool>) {
        *self.restart_tx.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
    }

    /// Signals the restart now (both the registered sender and the internal channel).
    pub fn signal_restart_now(&self) {
        if let Some(tx) = self
            .restart_tx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            let _ = tx.send(true);
        }
        let _ = self.internal_restart_tx.send(true);
    }

    pub(crate) fn signal_restart_after(self: &Arc<Self>, delay: Duration) {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            service.signal_restart_now();
        });
    }

    /// Installs the composition root's plugin refresher (called after a binary update).
    pub fn set_plugin_refresher(&self, refresher: Arc<dyn PluginRefresher>) {
        *self
            .plugin_refresher
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(refresher);
    }

    pub(crate) fn plugin_refresher(&self) -> Option<Arc<dyn PluginRefresher>> {
        self.plugin_refresher
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// The status a state should show after a `checking` phase without a new result.
fn status_from_state(state: &UpdateState) -> UpdateStatus {
    if state.staged.as_ref().is_some_and(|staged| {
        state
            .latest
            .as_ref()
            .is_some_and(|latest| latest.version == staged.version)
    }) {
        UpdateStatus::Staged
    } else if state.latest.is_some() {
        UpdateStatus::Available
    } else {
        UpdateStatus::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_tags_and_compares_versions() {
        assert_eq!(parse_tag_version("v0.4.0").unwrap().to_string(), "0.4.0");
        assert_eq!(parse_tag_version("0.4.0").unwrap().to_string(), "0.4.0");
        assert_eq!(
            parse_tag_version("v0.4.0-rc.1").unwrap().to_string(),
            "0.4.0-rc.1"
        );
        assert!(parse_tag_version("latest").is_none());
        assert!(parse_tag_version("v1.2").is_none());
        assert!(parse_tag_version("vv1.0.0").is_none());
        assert!(parse_tag_version(" v1.0.0").is_none());
        assert!(parse_tag_version("").is_none());
        // Per-plugin release tags (<id>-vX.Y.Z, D344).
        assert_eq!(
            parse_tag_version("exa-v0.1.0").unwrap().to_string(),
            "0.1.0"
        );
        assert_eq!(
            parse_tag_version("atomic_mail_agentic-v1.2.3-rc.1")
                .unwrap()
                .to_string(),
            "1.2.3-rc.1"
        );
        assert!(parse_tag_version("exa-0.1.0").is_none());
        assert!(parse_tag_version("-v0.1.0").is_none());
        assert!(parse_tag_version("Exa-v0.1.0").is_none());
        assert!(parse_tag_version("exa-v0.1").is_none());
        assert!(is_newer_version("exa-v0.1.0", "exa-v0.2.0"));
        assert!(!is_newer_version("exa-v0.2.0", "exa-v0.2.0"));
        assert!(is_newer_version("0.3.1", "v0.4.0"));
        assert!(!is_newer_version("0.3.1", "v0.3.1"));
        assert!(!is_newer_version("0.3.1", "v0.3.0"));
        // Prerelease ordering: rc.1 < stable, rc.2 > rc.1.
        assert!(is_newer_version("0.3.1", "v0.4.0-rc.1"));
        assert!(is_newer_version("0.4.0-rc.1", "v0.4.0-rc.2"));
        assert!(is_newer_version("0.4.0-rc.2", "v0.4.0"));
        assert!(!is_newer_version("0.4.0", "v0.4.0-rc.2"));
        // Build metadata does not change precedence.
        assert!(!is_newer_version("0.4.0", "v0.4.0+build.5"));
        assert!(is_newer_version("0.4.0", "v0.4.1+build.5"));
        // Non-semver ignored.
        assert!(!is_newer_version("0.3.1", "nightly"));
    }

    #[test]
    fn current_version_is_compiled_in() {
        assert_eq!(current_version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn https_release_url_requires_https_or_falls_back() {
        let base = "https://github.com";
        assert_eq!(
            https_release_url(Some("https://example.test/r"), base, "o/r", "v1.0.0"),
            "https://example.test/r"
        );
        assert_eq!(
            https_release_url(Some("javascript:alert(1)"), base, "o/r", "v1.0.0"),
            "https://github.com/o/r/releases/tag/v1.0.0"
        );
        assert_eq!(
            https_release_url(None, base, "o/r", "v1.0.0"),
            "https://github.com/o/r/releases/tag/v1.0.0"
        );
    }

    #[test]
    fn concurrent_with_state_on_shared_dir_merges_updates() {
        let dir = tempfile::tempdir().unwrap();
        let managed = dir.path().join("managed");
        let cfg = UpdateConfig::default();
        let a = UpdateService::load_with_endpoints(
            cfg.clone(),
            managed.clone(),
            managed.join("bin/a"),
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
            None,
        );
        let b = UpdateService::load_with_endpoints(
            cfg,
            managed.clone(),
            managed.join("bin/b"),
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
            None,
        );
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let ba = barrier.clone();
        let ta = std::thread::spawn(move || {
            ba.wait();
            for _ in 0..20 {
                a.with_state(|st| {
                    st.ignored_version = Some("1.1.1".to_string());
                });
            }
        });
        let bb = barrier.clone();
        let tb = std::thread::spawn(move || {
            bb.wait();
            for _ in 0..20 {
                b.with_state(|st| {
                    st.failed_version = Some("2.2.2".to_string());
                });
            }
        });
        ta.join().unwrap();
        tb.join().unwrap();
        let final_state = state::load(&managed.join("updates"));
        assert_eq!(final_state.ignored_version.as_deref(), Some("1.1.1"));
        assert_eq!(final_state.failed_version.as_deref(), Some("2.2.2"));
    }
}
