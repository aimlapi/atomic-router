//! Plugin update checks and applies (D265, D266; data-shapes §6 ops 26–29): registry-first
//! candidate discovery (`RegistryIndex`, implemented by S1 over the `registries` rows),
//! GitHub `/releases/latest` fallback for `github:`-sourced plugins, the compatibility gate
//! (exact provider contract + `min_router_version <= current`), per-plugin single-flight
//! apply through `install_bytes` (pre-flight describe, sha256 verify, rollback on failure)
//! and dependency-first update-all.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_provider_host::bindings::CONTRACT;
use atomic_router_provider_host::{DescribeResult, HostError};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::surface::PluginSource;
use atomic_router_shared::validate::dependency_plugin_key;
use atomic_router_store::plugin_updates::PluginUpdateRow;
use atomic_router_store::rows::PluginRow;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::Control;
use crate::plugins::{
    github_base_url, github_fetch, github_release_tags, github_status_message,
    latest_tag_for_asset, now_ms, parse_source,
};

/// One registry-declared plugin candidate (plan §2.6 boundary shape; consumed from S1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryCandidate {
    /// `github:<owner>/<repo>:<asset>` when the index entry resolves to an installed key.
    pub plugin_key: Option<String>,
    pub asset: String,
    /// Published version (`v0.1.0` or `0.1.0`).
    pub version: String,
    /// Derived install id (`github:<owner>/<repo>:<version>:<asset>`).
    pub source: String,
    /// Declared provider contract (`0.4.0` or `atomic-router:provider@0.4.0`).
    pub contract: Option<String>,
    pub sha256: Option<String>,
    pub min_router_version: Option<String>,
    pub registry: String,
}

/// One registry refresh/sync failure (`RegistryIndex` returns per-registry errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryError {
    pub registry: Option<String>,
    /// `network` | `rate_limited` | `not_found` | `invalid_index` | `other`.
    pub kind: String,
    pub message: String,
}

impl RegistryError {
    pub fn new(
        kind: impl Into<String>,
        registry: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            registry,
            kind: kind.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.registry {
            Some(registry) => write!(f, "{registry}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// The boxed future a [`RegistryIndex`] returns.
pub type RegistryCandidatesFuture<'a> =
    Pin<Box<dyn Future<Output = Vec<Result<Vec<RegistryCandidate>, RegistryError>>> + Send + 'a>>;

/// The boundary trait S1 implements over the `registries` rows: candidates for every
/// active registry after one ETag conditional refresh per stale registry (304 = reuse).
pub trait RegistryIndex: Send + Sync {
    fn candidates<'a>(&'a self, refresh: bool) -> RegistryCandidatesFuture<'a>;
}

/// No registries configured yet (base before S1's registry wiring lands): every check
/// falls back to the GitHub `/releases/latest` path.
pub struct EmptyRegistryIndex;

impl RegistryIndex for EmptyRegistryIndex {
    fn candidates<'a>(&'a self, _refresh: bool) -> RegistryCandidatesFuture<'a> {
        Box::pin(async { Vec::new() })
    }
}

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn conflict(reason: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::Conflict, message).with_details(json!({ "reason": reason }))
}

fn update_disabled() -> RouterError {
    conflict(
        "update_disabled",
        "plugin updates are disabled ([update] enabled = false)",
    )
}

fn iso(ms: i64) -> String {
    atomic_router_update::state::rfc3339_from_unix_ms(ms.max(0) as u64)
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_version(tag: &str) -> Option<semver::Version> {
    atomic_router_update::parse_tag_version(tag)
}

/// `true` when `candidate` is semver-newer than `installed` (build metadata ignored;
/// unknown/non-semver versions never offer an update).
pub fn is_newer(installed: Option<&str>, candidate: &str) -> bool {
    let (Some(installed), Some(candidate)) =
        (installed.and_then(parse_version), parse_version(candidate))
    else {
        return false;
    };
    candidate.cmp_precedence(&installed) == Ordering::Greater
}

/// The compatibility gate: exact contract match and `min_router_version <= current`.
/// Missing contract (GitHub fallback) is provisional and enforced after download.
pub fn compatibility(
    contract: Option<&str>,
    min_router_version: Option<&str>,
) -> (bool, Option<&'static str>, Option<String>) {
    if let Some(contract) = contract
        && contract != CONTRACT
    {
        return (
            false,
            Some("contract_mismatch"),
            min_router_version.map(str::to_string),
        );
    }
    if let Some(min) = min_router_version {
        let current = parse_version(atomic_router_update::current_version());
        match (parse_version(min), current) {
            (Some(min), Some(current)) if min.cmp_precedence(&current) == Ordering::Greater => {
                return (false, Some("router_too_old"), Some(min.to_string()));
            }
            (None, _) => return (false, Some("router_too_old"), Some(min.to_string())),
            _ => {}
        }
    }
    (true, None, None)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn candidate_key(candidate: &RegistryCandidate) -> Option<String> {
    if let Some(key) = &candidate.plugin_key {
        return Some(key.clone());
    }
    naming::parse_github_id(&candidate.source)
        .map(|(org, repo, _, asset)| format!("github:{org}/{repo}:{asset}"))
}

/// The wire `PluginUpdate` (data-shapes §6).
pub fn plugin_update_json(row: &PluginUpdateRow, plugin: &PluginRow) -> Value {
    json!({
        "verified": row.sha256.is_some(),
        "plugin_key": row.plugin_key,
        "plugin_id": plugin.id,
        "current_version": plugin.version,
        "version": row.available_version,
        "source": row.source,
        "contract": row.contract,
        "compatible": row.compatible,
        "incompatibility": row.incompatibility,
        "requires_contract": row.contract,
        "requires_router": row.requires_router,
        "sha256": row.sha256,
        "origin": row.origin,
        "registry": row.registry,
        "checked_at": iso(row.checked_at),
        "last_error": row
            .last_error
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
    })
}

fn cached_view(control: &Control, enabled: bool) -> Value {
    let plugins: HashMap<String, PluginRow> = control
        .db
        .list_plugins()
        .unwrap_or_default()
        .into_iter()
        .map(|plugin| (plugin.plugin_key.clone(), plugin))
        .collect();
    let rows = control.db.all_plugin_updates().unwrap_or_default();
    let mut items = Vec::with_capacity(rows.len());
    let mut available_count = 0usize;
    let mut incompatible_count = 0usize;
    for row in &rows {
        let Some(plugin) = plugins.get(&row.plugin_key) else {
            continue;
        };
        if row.compatible {
            available_count += 1;
        } else {
            incompatible_count += 1;
        }
        items.push(plugin_update_json(row, plugin));
    }
    let meta = control.db.get_plugin_update_meta().unwrap_or_default();
    json!({
        "enabled": enabled,
        "checked_at": meta.checked_at.map(iso),
        "last_success_at": meta.last_success_at.map(iso),
        "next_check_at": meta.next_check_at.map(iso),
        "last_error": meta
            .last_error
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
        "available_count": available_count,
        "incompatible_count": incompatible_count,
        "items": items,
    })
}

fn check_error_kind(kind: &str, message: &str) -> &'static str {
    match kind {
        "rate_limited" => "rate_limited",
        "not_found" => "not_found",
        "invalid_index" => "invalid_index",
        "network" => "network",
        _ => {
            if message.contains("429") {
                "rate_limited"
            } else if message.contains("404") {
                "not_found"
            } else {
                "network"
            }
        }
    }
}

fn apply_error_kind(stage: &str, status: Option<u16>) -> &'static str {
    match (stage, status) {
        ("verify", _) => "checksum",
        (_, Some(429)) => "rate_limited",
        (_, Some(404)) => "not_found_or_private",
        ("fetch", _) => "network",
        _ => "other",
    }
}

/// The plugin update service (D265, D266): check, apply one, apply all and the background
/// loop. Holds a weak reference to `Control` (the control owns the service).
pub struct PluginUpdates {
    control: Weak<Control>,
    interval_s: i64,
    enabled: bool,
    registry: Arc<dyn RegistryIndex>,
    checking: AtomicBool,
    update_all_in_flight: AtomicBool,
    updating: Mutex<HashSet<String>>,
}

impl PluginUpdates {
    pub fn new(
        control: Weak<Control>,
        interval_s: i64,
        registry: Arc<dyn RegistryIndex>,
        enabled: bool,
    ) -> Self {
        Self {
            control,
            interval_s,
            enabled,
            registry,
            checking: AtomicBool::new(false),
            update_all_in_flight: AtomicBool::new(false),
            updating: Mutex::new(HashSet::new()),
        }
    }

    fn control(&self) -> Option<Arc<Control>> {
        self.control.upgrade()
    }

    /// Effective gate: `[update] enabled = false` disables checks and applies (D265).
    pub fn enabled(&self) -> bool {
        self.enabled
            && self
                .control()
                .is_none_or(|control| control.update.as_ref().is_none_or(|u| u.config().enabled))
    }

    pub fn interval_s(&self) -> i64 {
        self.interval_s
    }

    /// Cached `PluginsUpdates` view (DB only, no network).
    pub fn updates(&self) -> Value {
        match self.control() {
            Some(control) => cached_view(&control, self.enabled()),
            None => cached_view_empty(),
        }
    }

    /// Runs an update check (manual or background). Single-flight: a concurrent check
    /// returns the cached view. When updates are disabled returns `enabled:false` with no
    /// network.
    pub async fn check_now(&self, manual: bool) -> Value {
        let Some(control) = self.control() else {
            return cached_view_empty();
        };
        if !self.enabled() {
            return cached_view(&control, false);
        }
        if self.checking.swap(true, AtomicOrdering::AcqRel) {
            return cached_view(&control, true);
        }
        // C2: the RAII guard clears the single-flight flag even when the admin handler
        // future is dropped (client disconnect) while `run_check` is awaiting.
        let _flag = FlagGuard(&self.checking);
        self.run_check(&control, manual).await;
        cached_view(&control, true)
    }

    async fn run_check(&self, control: &Control, manual: bool) {
        let now = now_ms();
        let plugins = control.db.list_plugins().unwrap_or_default();
        let mut errors: Vec<(&'static str, String)> = Vec::new();
        let registry_results = self.registry.candidates(true).await;
        let mut candidates: Vec<RegistryCandidate> = Vec::new();
        for result in registry_results {
            match result {
                Ok(list) => candidates.extend(list),
                Err(error) => errors.push((
                    check_error_kind(&error.kind, &error.message),
                    error.to_string(),
                )),
            }
        }
        let mut by_key: HashMap<String, Vec<&RegistryCandidate>> = HashMap::new();
        let mut by_asset: HashMap<String, Vec<&RegistryCandidate>> = HashMap::new();
        for candidate in &candidates {
            if let Some(key) = candidate_key(candidate) {
                by_key.entry(key).or_default().push(candidate);
            }
            by_asset
                .entry(candidate.asset.clone())
                .or_default()
                .push(candidate);
        }

        let mut new_rows: HashMap<String, PluginUpdateRow> = HashMap::new();
        let mut fallback: Vec<(&PluginRow, String, String, String)> = Vec::new();
        for plugin in &plugins {
            if plugin.source != PluginSource::Github {
                continue;
            }
            let Some((org, repo, asset)) = naming::parse_github_key(&plugin.plugin_key) else {
                continue;
            };
            let mut matched: Vec<&RegistryCandidate> = Vec::new();
            if let Some(list) = by_key.get(&plugin.plugin_key) {
                matched.extend(list.iter().copied());
            }
            if matched.is_empty()
                && let Some(list) = by_asset.get(asset)
            {
                matched.extend(list.iter().copied());
            }
            if matched.is_empty() {
                fallback.push((plugin, org.to_string(), repo.to_string(), asset.to_string()));
                continue;
            }
            matched.sort_by(|a, b| (&a.source, &a.version).cmp(&(&b.source, &b.version)));
            matched.dedup_by(|a, b| a.source == b.source && a.version == b.version);
            if matched.len() > 1 {
                // Ambiguous asset across registries: no candidate.
                continue;
            }
            let candidate = matched[0];
            if let Some(row) = registry_row(plugin, candidate, now) {
                new_rows.insert(plugin.plugin_key.clone(), row);
            }
        }

        // GitHub fallback: one `releases.atom` read per distinct (org, repo) per check —
        // the feed lists every release, so each plugin asset picks its own tag (D344) —
        // cached per (org, repo, asset) in `plugin_source_tags` for non-manual checks.
        let mut repos: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (_, org, repo, asset) in &fallback {
            let assets = repos.entry((org.clone(), repo.clone())).or_default();
            if !assets.contains(asset) {
                assets.push(asset.clone());
            }
        }
        let mut asset_results: HashMap<(String, String, String), Result<String, String>> =
            HashMap::new();
        let install_ms = control.host.config().install_ms.max(1);
        for ((org, repo), assets) in repos {
            let mut stale = Vec::new();
            for asset in &assets {
                let cached = control
                    .db
                    .get_plugin_source_tag(&org, &repo, asset)
                    .ok()
                    .flatten();
                let fresh = cached.as_ref().is_some_and(|tag| {
                    self.interval_s > 0
                        && now.saturating_sub(tag.checked_at) < self.interval_s.saturating_mul(1000)
                });
                match cached {
                    Some(tag) if !manual && fresh => {
                        asset_results
                            .insert((org.clone(), repo.clone(), asset.clone()), Ok(tag.tag));
                    }
                    _ => stale.push(asset.clone()),
                }
            }
            if stale.is_empty() {
                continue;
            }
            match github_release_tags(&org, &repo, Duration::from_millis(install_ms)).await {
                Ok(tags) => {
                    for asset in stale {
                        match latest_tag_for_asset(&asset, &tags) {
                            Some(tag) => {
                                if let Err(error) = control
                                    .db
                                    .upsert_plugin_source_tag(&org, &repo, &asset, &tag, now)
                                {
                                    tracing::warn!(error = %error, "plugin source tag cache write failed");
                                }
                                asset_results.insert((org.clone(), repo.clone(), asset), Ok(tag));
                            }
                            None => {
                                let message = format!("no release for {asset} in {org}/{repo}");
                                errors.push((check_error_kind("", &message), message.clone()));
                                asset_results
                                    .insert((org.clone(), repo.clone(), asset), Err(message));
                            }
                        }
                    }
                }
                Err(message) => {
                    for asset in stale {
                        errors.push((check_error_kind("", &message), message.clone()));
                        asset_results
                            .insert((org.clone(), repo.clone(), asset), Err(message.clone()));
                    }
                }
            }
        }
        for (plugin, org, repo, asset) in &fallback {
            match asset_results.get(&(org.clone(), repo.clone(), asset.clone())) {
                Some(Ok(tag)) => {
                    if let Some(mut row) = github_row(plugin, org, repo, asset, tag, now) {
                        // S4: pin the candidate bytes: hash the downloaded asset at check
                        // time so apply verifies exactly the checked bytes.
                        if is_newer(plugin.version.as_deref(), tag) {
                            let url = format!(
                                "{}/{org}/{repo}/releases/download/{tag}/{asset}",
                                github_base_url()
                            );
                            let deadline =
                                Instant::now() + Duration::from_millis(install_ms.max(1));
                            match github_fetch(
                                &url,
                                deadline.saturating_duration_since(Instant::now()),
                                control.max_plugin_bytes as usize,
                            )
                            .await
                            {
                                Ok(response) if (200..300).contains(&response.status) => {
                                    row.sha256 = Some(naming::sha256_hex(&response.body));
                                }
                                Ok(response) => {
                                    errors.push((
                                        check_error_kind("", &format!("HTTP {}", response.status)),
                                        format!("GET {url} returned {}", response.status),
                                    ));
                                }
                                Err(message) => {
                                    errors.push((check_error_kind("", &message), message));
                                }
                            }
                        }
                        new_rows.insert(plugin.plugin_key.clone(), row);
                    }
                }
                Some(Err(_)) => {
                    // Failure keeps the previous cached row for the plugin.
                    if let Ok(Some(existing)) = control.db.get_plugin_update(&plugin.plugin_key) {
                        new_rows.insert(plugin.plugin_key.clone(), existing);
                    }
                }
                None => {}
            }
        }

        if !errors.is_empty() {
            // A failed check keeps the previously cached rows (report §5 step 7).
            for existing in control.db.all_plugin_updates().unwrap_or_default() {
                new_rows
                    .entry(existing.plugin_key.clone())
                    .or_insert(existing);
            }
        }
        let rows: Vec<PluginUpdateRow> = new_rows.into_values().collect();
        if let Err(error) = control.db.replace_plugin_update_candidates(&rows) {
            tracing::warn!(error = %error, "plugin update rows write failed");
        }
        let mut meta = control.db.get_plugin_update_meta().unwrap_or_default();
        if errors.is_empty() {
            meta.checked_at = Some(now);
            meta.last_success_at = Some(now);
            meta.failures = 0;
            let jitter_permille = (atomic_router_update::random_unit() * 200.0) as f64 - 100.0;
            let delay =
                ((self.interval_s.max(0) as f64) * 1000.0 * (1.0 + jitter_permille / 1000.0))
                    .max(0.0) as i64;
            meta.next_check_at = (self.interval_s > 0).then_some(now.saturating_add(delay));
            meta.last_error = None;
        } else {
            meta.failures += 1;
            let jitter_permille = ((atomic_router_update::random_unit() * 200.0) as i64) - 100;
            let delay = atomic_router_update::r#loop::backoff_delay_ms(
                meta.failures as u32,
                None,
                jitter_permille,
            ) as i64;
            let next = now.saturating_add(delay);
            meta.next_check_at = Some(next);
            let (kind, message) = errors
                .first()
                .cloned()
                .unwrap_or(("network", "plugin update check failed".to_string()));
            let message = if errors.len() > 1 {
                format!("{message} (+{} more)", errors.len() - 1)
            } else {
                message
            };
            meta.last_error = Some(
                json!({
                    "at": iso(now),
                    "kind": kind,
                    "message": message,
                    "retry_at": iso(next),
                })
                .to_string(),
            );
        }
        if let Err(error) = control.db.save_plugin_update_meta(&meta) {
            tracing::warn!(error = %error, "plugin update meta write failed");
        }
        let available = rows.iter().filter(|row| row.compatible).count();
        let incompatible = rows.len() - available;
        if errors.is_empty() {
            tracing::info!(
                checked = plugins.len(),
                available,
                incompatible,
                "plugin update check"
            );
        } else {
            tracing::warn!(
                checked = plugins.len(),
                available,
                incompatible,
                errors = errors.len(),
                "plugin update check failed"
            );
        }
    }

    /// Applies one plugin update (same-key only; pre-flight describe + sha256 verify +
    /// `install_bytes` with rollback). Returns the updated `Plugin` JSON.
    pub async fn update_one(&self, plugin_ref: &str) -> Result<Value, RouterError> {
        let control = self.control().ok_or_else(update_disabled)?;
        if !self.enabled() {
            return Err(update_disabled());
        }
        let plugin = control.resolve_plugin_ref(plugin_ref)?;
        self.update_plugin_key(&control, &plugin.plugin_key).await
    }

    async fn update_plugin_key(
        &self,
        control: &Arc<Control>,
        key: &str,
    ) -> Result<Value, RouterError> {
        let plugin = control
            .db
            .get_plugin(key)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("plugin", key))?;
        let row = control
            .db
            .get_plugin_update(&plugin.plugin_key)
            .map_err(store_internal)?
            .ok_or_else(|| {
                conflict(
                    "no_update",
                    format!(
                        "no compatible update is available for {}",
                        plugin.plugin_key
                    ),
                )
            })?;
        if !row.compatible {
            return Err(incompatible_error(&plugin.plugin_key, &row));
        }
        {
            let mut updating = self
                .updating
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !updating.insert(plugin.plugin_key.clone()) {
                return Err(conflict(
                    "update_in_progress",
                    format!("an update of {} is already in progress", plugin.plugin_key),
                ));
            }
        }
        let _guard = UpdatingGuard {
            updates: self,
            key: plugin.plugin_key.clone(),
        };
        let now = now_ms();

        // Re-validate against the current installed version.
        if !is_newer(plugin.version.as_deref(), &row.available_version) {
            let _ = control.db.delete_plugin_update(&plugin.plugin_key);
            return Err(conflict(
                "no_update",
                format!(
                    "no compatible update is available for {}",
                    plugin.plugin_key
                ),
            ));
        }
        let parsed = parse_source(&row.source)?;
        let (org, repo, tag, asset) = match &parsed {
            crate::plugins::ParsedSource::Github {
                org,
                repo,
                tag,
                asset,
                key: candidate_key,
                ..
            } => {
                if candidate_key != &plugin.plugin_key {
                    let _ = control.db.delete_plugin_update(&plugin.plugin_key);
                    return Err(conflict(
                        "no_update",
                        format!(
                            "{} update {} moves the plugin to a new source; install it from the registry to replace the existing plugin",
                            plugin.plugin_key, row.available_version
                        ),
                    ));
                }
                (org.clone(), repo.clone(), tag.clone(), asset.clone())
            }
            crate::plugins::ParsedSource::GithubLatest { .. }
            | crate::plugins::ParsedSource::Registry { .. }
            | crate::plugins::ParsedSource::Local { .. } => {
                let _ = control.db.delete_plugin_update(&plugin.plugin_key);
                return Err(conflict(
                    "no_update",
                    format!(
                        "no compatible update is available for {}",
                        plugin.plugin_key
                    ),
                ));
            }
        };
        let deadline =
            Instant::now() + Duration::from_millis(control.host.config().install_ms.max(1));
        let url = format!(
            "{}/{org}/{repo}/releases/download/{tag}/{asset}",
            github_base_url()
        );
        let response = match github_fetch(
            &url,
            deadline.saturating_duration_since(Instant::now()),
            control.max_plugin_bytes as usize,
        )
        .await
        {
            Ok(response) => response,
            Err(message) => {
                record_apply_error(
                    control,
                    &plugin.plugin_key,
                    apply_error_kind("fetch", None),
                    &message,
                );
                return Err(RouterError::install_failed_hint(
                    "fetch",
                    format!("could not download {url}: {message}"),
                    "check network access and the release URL, then retry the update",
                )
                .with_docs(RouterError::DOCS_INSTALL));
            }
        };
        if !(200..300).contains(&response.status) {
            let message = github_status_message(&url, response.status);
            record_apply_error(
                control,
                &plugin.plugin_key,
                apply_error_kind("fetch", Some(response.status)),
                &message,
            );
            let hint = if response.status == 404 {
                "no release asset at that tag — the release may be unpublished or private; set ATOMIC_ROUTER_GITHUB_TOKEN for private repositories"
            } else if matches!(response.status, 401 | 403) {
                "set ATOMIC_ROUTER_GITHUB_TOKEN for private repositories or retry when the rate limit resets"
            } else {
                "GitHub may be unavailable — retry in a moment"
            };
            return Err(RouterError::install_failed_hint("fetch", message, hint)
                .with_details(json!({ "stage": "fetch", "status": response.status, "url": url }))
                .with_docs(RouterError::DOCS_INSTALL));
        }
        if row.origin == "github" && row.sha256.is_none() {
            let message = "GitHub update candidate has no pinned sha256; run a fresh update check";
            record_apply_error(control, &plugin.plugin_key, "checksum", message);
            return Err(RouterError::install_failed_hint(
                "verify",
                message,
                "run admin_plugins_updates_check and retry the update",
            )
            .with_docs(RouterError::DOCS_INSTALL));
        }
        if let Some(expected) = &row.sha256 {
            let actual = naming::sha256_hex(&response.body);
            if !constant_time_eq(expected.to_ascii_lowercase().as_bytes(), actual.as_bytes()) {
                let message =
                    format!("plugin asset sha256 mismatch: expected {expected}, got {actual}");
                record_apply_error(control, &plugin.plugin_key, "checksum", &message);
                return Err(
                    RouterError::install_failed("verify", message).with_details(json!({
                        "stage": "verify",
                        "reason": "checksum_mismatch",
                        "expected": expected,
                        "actual": actual,
                    })),
                );
            }
        }
        let data_dir = atomic_router_provider_host::data_dir(&control.managed_dir, &plugin.slug);
        match control
            .host
            .describe(&plugin.plugin_key, &response.body, &data_dir, &plugin.hosts)
            .await
        {
            Ok(DescribeResult::Descriptor(_)) => {}
            Ok(DescribeResult::Incompatible {
                contract,
                message: _,
            }) => {
                record_apply_error(
                    control,
                    &plugin.plugin_key,
                    "other",
                    &format!("incompatible contract {contract}"),
                );
                return Err(RouterError::new(
                    ErrorKind::Conflict,
                    format!(
                        "downloaded {} is built for {contract}, expected {CONTRACT}; the previous version was kept",
                        row.available_version
                    ),
                )
                .with_details(json!({
                    "reason": "incompatible",
                    "requires_contract": contract,
                })));
            }
            Err(error) => {
                let stage = if matches!(error, HostError::NotComponent(_)) {
                    "fetch"
                } else {
                    "describe"
                };
                let message = error.to_string();
                record_apply_error(
                    control,
                    &plugin.plugin_key,
                    apply_error_kind(stage, None),
                    &message,
                );
                return Err(RouterError::install_failed_hint(
                    stage,
                    message,
                    "the downloaded asset may not be a wasm32-wasip2 component for the current provider contract",
                )
                .with_docs(RouterError::DOCS_INSTALL));
            }
        }
        let before = control.db.list_plugins().map_err(store_internal)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let installed = control
            .install_bytes(&row.source, response.body, remaining)
            .await;
        match installed {
            Ok(_) => {
                let after = control.db.list_plugins().map_err(store_internal)?;
                for plugin in &after {
                    let changed = before
                        .iter()
                        .find(|old| old.plugin_key == plugin.plugin_key)
                        .is_some_and(|old| {
                            old.version != plugin.version || old.source_ref != plugin.source_ref
                        });
                    if changed {
                        let _ = control.db.delete_plugin_update(&plugin.plugin_key);
                    }
                }
                let _ = control.db.delete_plugin_update(key);
                let updated = control
                    .db
                    .get_plugin(key)
                    .map_err(store_internal)?
                    .unwrap_or(plugin);
                let _ = now;
                tracing::info!(
                    plugin = %updated.plugin_key,
                    version = ?updated.version,
                    "plugin updated"
                );
                Ok(crate::plugins::plugin_json_single(
                    &control.db,
                    &control.managed_dir,
                    &updated,
                ))
            }
            Err(error) => {
                let kind = if error.kind == ErrorKind::InstallFailed {
                    error
                        .details
                        .as_ref()
                        .and_then(|details| details.get("stage"))
                        .and_then(Value::as_str)
                        .map(|stage| apply_error_kind(stage, None))
                        .unwrap_or("other")
                } else {
                    "other"
                };
                record_apply_error(control, &plugin.plugin_key, kind, &error.message);
                Err(error)
            }
        }
    }

    /// Dependency-first update-all over every compatible candidate; incompatible rows are
    /// reported as `skipped`; a failure does not stop the remaining plugins.
    pub async fn update_all(&self) -> Result<Value, RouterError> {
        let control = self.control().ok_or_else(update_disabled)?;
        if !self.enabled() {
            return Err(update_disabled());
        }
        if self.update_all_in_flight.swap(true, AtomicOrdering::AcqRel) {
            return Err(conflict(
                "update_all_in_progress",
                "a plugin update-all is already in progress",
            ));
        }
        let _flag = FlagGuard(&self.update_all_in_flight);
        self.run_update_all(&control).await
    }

    async fn run_update_all(&self, control: &Arc<Control>) -> Result<Value, RouterError> {
        let rows = control.db.all_plugin_updates().map_err(store_internal)?;
        let plugins = control.db.list_plugins().map_err(store_internal)?;
        let plugin_map: HashMap<&str, &PluginRow> = plugins
            .iter()
            .map(|plugin| (plugin.plugin_key.as_str(), plugin))
            .collect();
        let mut compatible_keys: Vec<String> = Vec::new();
        let mut incompatible: Vec<PluginUpdateRow> = Vec::new();
        for row in &rows {
            if plugin_map.contains_key(row.plugin_key.as_str()) {
                if row.compatible {
                    compatible_keys.push(row.plugin_key.clone());
                } else {
                    incompatible.push(row.clone());
                }
            }
        }
        let order = topo_order(&compatible_keys, &plugins);
        let mut results: Vec<Value> = Vec::new();
        let mut updated_count = 0usize;
        let mut failed_count = 0usize;
        for key in order {
            let Some(row) = control.db.get_plugin_update(&key).map_err(store_internal)? else {
                continue;
            };
            let Some(plugin) = control.db.get_plugin(&key).map_err(store_internal)? else {
                continue;
            };
            let from_version = plugin.version.clone();
            let to_version = row.available_version.clone();
            match self.update_plugin_key(control, &key).await {
                Ok(value) => {
                    updated_count += 1;
                    results.push(json!({
                        "plugin_key": key,
                        "plugin_id": value["id"],
                        "status": "updated",
                        "from_version": from_version,
                        "to_version": value["version"],
                        "reason": null,
                        "error": null,
                    }));
                }
                Err(error) => {
                    let reason = error
                        .details
                        .as_ref()
                        .and_then(|details| details.get("reason"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    match reason.as_deref() {
                        Some("incompatible") | Some("update_in_progress") => {
                            results.push(json!({
                                "plugin_key": key,
                                "plugin_id": plugin.id,
                                "status": "skipped",
                                "from_version": from_version,
                                "to_version": to_version,
                                "reason": reason,
                                "error": null,
                            }));
                        }
                        Some("no_update") => {
                            results.push(json!({
                                "plugin_key": key,
                                "plugin_id": plugin.id,
                                "status": "skipped",
                                "from_version": from_version,
                                "to_version": to_version,
                                "reason": null,
                                "error": null,
                            }));
                        }
                        _ => {
                            failed_count += 1;
                            results.push(json!({
                                "plugin_key": key,
                                "plugin_id": plugin.id,
                                "status": "failed",
                                "from_version": from_version,
                                "to_version": to_version,
                                "reason": null,
                                "error": {
                                    "code": error.code,
                                    "message": error.message,
                                    "details": error.details,
                                },
                            }));
                        }
                    }
                }
            }
        }
        incompatible.sort_by(|a, b| a.plugin_key.cmp(&b.plugin_key));
        for row in incompatible {
            let Some(plugin) = plugin_map.get(row.plugin_key.as_str()) else {
                continue;
            };
            results.push(json!({
                "plugin_key": row.plugin_key,
                "plugin_id": plugin.id,
                "status": "skipped",
                "from_version": plugin.version,
                "to_version": row.available_version,
                "reason": "incompatible",
                "error": null,
            }));
        }
        Ok(json!({
            "results": results,
            "updated_count": updated_count,
            "failed_count": failed_count,
        }))
    }

    /// Spawns the background plugin update loop: first check `90 s + 0–90 s` jitter,
    /// period `plugin_check_interval_s + 0–1800 s` jitter, persisted failure backoff
    /// (`1 h → 24 h ±10 %`); idle when `enabled = false` or `plugin_check_interval_s = 0`.
    pub fn spawn_loop(
        self: Arc<Self>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            if !self.enabled() || self.interval_s <= 0 {
                wait_shutdown(&mut shutdown_rx).await;
                return;
            }
            let first_jitter = (atomic_router_update::random_unit() * 90.0) as u64;
            if sleep_or_shutdown(
                atomic_router_update::r#loop::initial_delay(first_jitter),
                &mut shutdown_rx,
            )
            .await
            {
                return;
            }
            loop {
                self.check_now(false).await;
                let next = self
                    .control()
                    .and_then(|control| control.db.get_plugin_update_meta().ok())
                    .and_then(|meta| meta.next_check_at);
                let jitter = (atomic_router_update::random_unit() * 1800.0) as u64;
                let wait = atomic_router_update::next_wait_at(
                    next,
                    unix_ms_now(),
                    self.interval_s.max(0) as u64,
                    jitter,
                );
                if sleep_or_shutdown(wait, &mut shutdown_rx).await {
                    return;
                }
            }
        })
    }
}

fn cached_view_empty() -> Value {
    json!({
        "enabled": false,
        "checked_at": null,
        "last_success_at": null,
        "next_check_at": null,
        "last_error": null,
        "available_count": 0,
        "incompatible_count": 0,
        "items": [],
    })
}

/// RAII single-flight flag guard: a dropped request future still resets the flag (C2).
struct FlagGuard<'a>(&'a AtomicBool);

impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, AtomicOrdering::Release);
    }
}

struct UpdatingGuard<'a> {
    updates: &'a PluginUpdates,
    key: String,
}

impl Drop for UpdatingGuard<'_> {
    fn drop(&mut self) {
        let mut updating = self
            .updates
            .updating
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        updating.remove(&self.key);
    }
}

fn record_apply_error(control: &Control, key: &str, kind: &str, message: &str) {
    let payload = json!({
        "at": iso(now_ms()),
        "kind": kind,
        "message": message,
    })
    .to_string();
    if let Err(error) = control.db.set_plugin_update_error(key, Some(&payload)) {
        tracing::warn!(error = %error, "plugin update last_error write failed");
    }
}

fn incompatible_error(key: &str, row: &PluginUpdateRow) -> RouterError {
    let version = &row.available_version;
    let (message, requires_contract, requires_router) = match row.incompatibility.as_deref() {
        Some("contract_mismatch") => (
            format!(
                "{key} update {version} requires provider contract {}; the running router provides {CONTRACT}",
                row.contract.as_deref().unwrap_or("")
            ),
            row.contract.clone(),
            row.requires_router.clone(),
        ),
        Some("router_too_old") => (
            format!(
                "{key} update {version} requires router >= {} (running {})",
                row.requires_router.as_deref().unwrap_or(""),
                atomic_router_update::current_version()
            ),
            row.contract.clone(),
            row.requires_router.clone(),
        ),
        _ => (
            format!("{key} update {version} is not compatible with this router"),
            row.contract.clone(),
            row.requires_router.clone(),
        ),
    };
    RouterError::new(ErrorKind::Conflict, message).with_details(json!({
        "reason": "incompatible",
        "requires_contract": requires_contract,
        "requires_router": requires_router,
    }))
}

fn registry_row(
    plugin: &PluginRow,
    candidate: &RegistryCandidate,
    now: i64,
) -> Option<PluginUpdateRow> {
    if !is_newer(plugin.version.as_deref(), &candidate.version) {
        return None;
    }
    let source_key = naming::parse_github_id(&candidate.source)
        .map(|(org, repo, _, asset)| format!("github:{org}/{repo}:{asset}"));
    if source_key.as_deref() != Some(plugin.plugin_key.as_str()) {
        // Cross-key candidate: the registry install `replace` path performs the move.
        return None;
    }
    let contract = candidate.contract.as_deref().map(|declared| {
        if declared.contains('@') {
            declared.to_string()
        } else {
            format!("atomic-router:provider@{declared}")
        }
    });
    let (compatible, incompatibility, requires_router) =
        compatibility(contract.as_deref(), candidate.min_router_version.as_deref());
    let requires_router = requires_router.or_else(|| candidate.min_router_version.clone());
    Some(PluginUpdateRow {
        plugin_key: plugin.plugin_key.clone(),
        available_version: candidate.version.clone(),
        source: candidate.source.clone(),
        contract,
        sha256: candidate.sha256.clone(),
        compatible,
        incompatibility: incompatibility.map(str::to_string),
        requires_router,
        origin: "registry".to_string(),
        registry: Some(candidate.registry.clone()),
        checked_at: now,
        last_error: None,
    })
}

fn github_row(
    plugin: &PluginRow,
    org: &str,
    repo: &str,
    asset: &str,
    tag: &str,
    now: i64,
) -> Option<PluginUpdateRow> {
    if !is_newer(plugin.version.as_deref(), tag) {
        return None;
    }
    Some(PluginUpdateRow {
        plugin_key: plugin.plugin_key.clone(),
        available_version: tag.to_string(),
        source: format!("github:{org}/{repo}:{tag}:{asset}"),
        contract: None,
        sha256: None,
        compatible: true,
        incompatibility: None,
        requires_router: None,
        origin: "github".to_string(),
        registry: None,
        checked_at: now,
        last_error: None,
    })
}

/// Dependency-first topological order over `plugin_key` (dependencies first, ties by
/// `plugin_key` ascending); a cycle falls back to `plugin_key` order for the remainder.
pub fn topo_order(keys: &[String], plugins: &[PluginRow]) -> Vec<String> {
    let key_set: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
    let mut deps: HashMap<&str, Vec<&str>> = HashMap::new();
    for key in keys {
        let mut list: Vec<&str> = Vec::new();
        if let Some(plugin) = plugins.iter().find(|plugin| &plugin.plugin_key == key) {
            for dep in &plugin.dependencies {
                if let Some(dep_key) = dependency_plugin_key(dep)
                    && let Some(found) = key_set.get(dep_key.as_str())
                    && *found != key.as_str()
                {
                    list.push(*found);
                }
            }
        }
        list.sort_unstable();
        list.dedup();
        deps.insert(key.as_str(), list);
    }
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for (key, key_deps) in &deps {
        for dep in key_deps {
            dependents.entry(dep).or_default().push(key);
        }
    }
    let mut ready: BTreeSet<&str> = keys
        .iter()
        .map(String::as_str)
        .filter(|key| deps.get(key).is_none_or(|list| list.is_empty()))
        .collect();
    let mut out: Vec<&str> = Vec::with_capacity(keys.len());
    let mut placed: HashSet<&str> = HashSet::new();
    while let Some(key) = ready.pop_first() {
        if !placed.insert(key) {
            continue;
        }
        out.push(key);
        if let Some(children) = dependents.get(key) {
            for child in children {
                if placed.contains(*child) {
                    continue;
                }
                let remaining = deps
                    .get(*child)
                    .map(|list| list.iter().filter(|dep| !placed.contains(**dep)).count())
                    .unwrap_or(0);
                if remaining == 0 {
                    ready.insert(*child);
                }
            }
        }
    }
    if out.len() < keys.len() {
        let mut rest: Vec<&str> = keys
            .iter()
            .map(String::as_str)
            .filter(|key| !placed.contains(*key))
            .collect();
        rest.sort_unstable();
        out.extend(rest);
    }
    out.into_iter().map(str::to_string).collect()
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsUpdatesArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsUpdatesCheckArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginUpdateArgs {
    #[arg(path)]
    pub plugin_id: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginsUpdateAllArgs {}

impl Control {
    #[admin_op(
        mcp = "admin_plugins_updates",
        method = "GET",
        path = "/plugins/updates"
    )]
    /// Lists cached plugin update candidates (newer versions, compatible or not) and the
    /// check schedule. Reads local state only (no network).
    async fn plugins_updates(&self, _args: PluginsUpdatesArgs) -> Result<Value, RouterError> {
        Ok(match &self.plugin_updates {
            Some(updates) => updates.updates(),
            None => cached_view_empty(),
        })
    }

    #[admin_op(
        mcp = "admin_plugins_updates_check",
        method = "POST",
        path = "/plugins/updates/check"
    )]
    /// Runs an immediate single-flight plugin update check against the registries (one
    /// conditional GET) and the GitHub release fallback. With updates disabled returns the
    /// cached view with enabled=false and no network.
    async fn plugins_updates_check(
        &self,
        _args: PluginsUpdatesCheckArgs,
    ) -> Result<Value, RouterError> {
        Ok(match &self.plugin_updates {
            Some(updates) => updates.check_now(true).await,
            None => cached_view_empty(),
        })
    }

    #[admin_op(
        mcp = "admin_plugins_update",
        method = "POST",
        path = "/plugins/{plugin_id}/update"
    )]
    /// Installs the cached newer compatible version of one plugin (same plugin key;
    /// settings, operator prices and data are preserved; the previous version is kept on
    /// failure). Returns the updated plugin.
    async fn plugins_update(&self, args: PluginUpdateArgs) -> Result<Value, RouterError> {
        let Some(updates) = &self.plugin_updates else {
            return Err(update_disabled());
        };
        updates.update_one(&args.plugin_id).await
    }

    #[admin_op(
        mcp = "admin_plugins_update_all",
        method = "POST",
        path = "/plugins/update-all"
    )]
    /// Applies every compatible cached plugin update in dependency-first order. Returns
    /// per-plugin outcomes; incompatible candidates are skipped and a failure does not
    /// stop the remaining plugins.
    async fn plugins_update_all(&self, _args: PluginsUpdateAllArgs) -> Result<Value, RouterError> {
        let Some(updates) = &self.plugin_updates else {
            return Err(update_disabled());
        };
        updates.update_all().await
    }
}

async fn wait_shutdown(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

async fn sleep_or_shutdown(duration: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    if *shutdown.borrow() {
        return true;
    }
    let sleep = tokio::time::sleep(duration);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return *shutdown.borrow(),
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_offers_only_newer() {
        assert!(is_newer(Some("v1.0.0"), "v1.2.0"));
        assert!(is_newer(Some("1.0.0"), "v1.0.1"));
        assert!(!is_newer(Some("v1.0.0"), "1.0.0-rc.1"));
        assert!(is_newer(Some("v1.0.0-rc.1"), "v1.0.0"));
        assert!(!is_newer(Some("v1.0.0"), "v1.0.0"));
        assert!(!is_newer(Some("v2.0.0"), "v1.9.9"));
        // Build metadata is ignored.
        assert!(!is_newer(Some("v1.0.0+build.5"), "v1.0.0+build.9"));
        // Non-semver / missing versions never offer an update.
        assert!(!is_newer(Some("nightly"), "v2.0.0"));
        assert!(!is_newer(None, "v2.0.0"));
        assert!(!is_newer(Some("v1.0.0"), "latest"));
    }

    #[test]
    fn compatibility_gate_checks_contract_and_min_router() {
        assert_eq!(compatibility(Some(CONTRACT), None), (true, None, None));
        assert_eq!(compatibility(None, None), (true, None, None));
        let (ok, reason, requires) = compatibility(Some("atomic-router:provider@0.1.0"), None);
        assert!(!ok);
        assert_eq!(reason, Some("contract_mismatch"));
        assert_eq!(requires, None);
        let (ok, reason, _) = compatibility(Some(CONTRACT), Some("0.0.1"));
        assert!(ok, "{reason:?}");
        let (ok, reason, requires) = compatibility(Some(CONTRACT), Some("99.0.0"));
        assert!(!ok);
        assert_eq!(reason, Some("router_too_old"));
        assert_eq!(requires.as_deref(), Some("99.0.0"));
        let (ok, reason, _) = compatibility(Some("atomic-router:provider@0.1.0"), Some("99.0.0"));
        assert!(!ok);
        assert_eq!(reason, Some("contract_mismatch"));
    }

    fn plugin_row(key: &str, deps: &[&str]) -> PluginRow {
        PluginRow {
            id: key.to_string(),
            plugin_key: key.to_string(),
            slug: key.replace(':', "_"),
            source: PluginSource::Github,
            source_ref: key.to_string(),
            version: Some("v1.0.0".to_string()),
            sha256: "ab".to_string(),
            status: atomic_router_shared::surface::PluginStatus::Active,
            status_error: None,
            contract: CONTRACT.to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: deps.iter().map(|dep| dep.to_string()).collect(),
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        }
    }

    #[test]
    fn topo_order_puts_dependencies_first_and_handles_cycles() {
        let a = "github:o/r:a.wasm".to_string();
        let b = "github:o/r:b.wasm".to_string();
        let c = "github:o/r:c.wasm".to_string();
        let plugins = vec![
            plugin_row(&a, &[]),
            plugin_row(&b, &[a.as_str()]),
            plugin_row(&c, &[b.as_str()]),
        ];
        let order = topo_order(&[c.clone(), b.clone(), a.clone()], &plugins);
        assert_eq!(order, vec![a.clone(), b.clone(), c.clone()]);
        // Ties by plugin_key.
        let x = "github:o/r:x.wasm".to_string();
        let y = "github:o/r:y.wasm".to_string();
        let order = topo_order(
            &[y.clone(), x.clone()],
            &[plugin_row(&x, &[]), plugin_row(&y, &[])],
        );
        assert_eq!(order, vec![x.clone(), y.clone()]);
        // Cycle falls back to plugin_key order.
        let p1 = plugin_row(&x, &[y.as_str()]);
        let p2 = plugin_row(&y, &[x.as_str()]);
        let order = topo_order(&[y.clone(), x.clone()], &[p1, p2]);
        assert_eq!(order, vec![x.clone(), y.clone()]);
        // Dangling dependency is ignored.
        let order = topo_order(
            std::slice::from_ref(&x),
            &[plugin_row(&x, &["local:missing"])],
        );
        assert_eq!(order, vec![x]);
    }

    #[test]
    fn flag_guard_resets_the_single_flight_flag_on_drop() {
        let flag = AtomicBool::new(true);
        {
            let _guard = FlagGuard(&flag);
            assert!(flag.load(AtomicOrdering::Acquire));
        }
        assert!(!flag.load(AtomicOrdering::Acquire));
    }

    #[test]
    fn registry_matching_prefers_key_then_unique_asset() {
        let candidate =
            |key: Option<&str>, asset: &str, source: &str, version: &str| RegistryCandidate {
                plugin_key: key.map(str::to_string),
                asset: asset.to_string(),
                version: version.to_string(),
                source: source.to_string(),
                contract: Some("0.4.0".to_string()),
                sha256: None,
                min_router_version: None,
                registry: "github:o/reg".to_string(),
            };
        let plugin = plugin_row("github:o/r:asset.wasm", &[]);
        // Registry contract "0.4.0" normalizes to the running contract.
        let c = candidate(None, "asset.wasm", "github:o/r:v2.0.0:asset.wasm", "v2.0.0");
        let row = registry_row(&plugin, &c, 10).expect("row");
        assert!(row.compatible);
        assert_eq!(row.contract.as_deref(), Some(CONTRACT));
        assert_eq!(row.origin, "registry");
        // Same version / older → no row.
        let same = candidate(None, "asset.wasm", "github:o/r:v1.0.0:asset.wasm", "v1.0.0");
        assert!(registry_row(&plugin, &same, 10).is_none());
        // Cross-key candidate is left to the registry replace path.
        let cross = candidate(
            Some("github:o/plugins:asset.wasm"),
            "asset.wasm",
            "github:o/plugins:v2.0.0:asset.wasm",
            "v2.0.0",
        );
        assert!(registry_row(&plugin, &cross, 10).is_none());
        // Incompatible contract is stored with compatible = false.
        let mut bad = c.clone();
        bad.contract = Some("0.1.0".to_string());
        let row = registry_row(&plugin, &bad, 10).expect("row");
        assert!(!row.compatible);
        assert_eq!(row.incompatibility.as_deref(), Some("contract_mismatch"));
        // candidate_key derives the key from the source when plugin_key is absent.
        assert_eq!(candidate_key(&c).as_deref(), Some("github:o/r:asset.wasm"));
        // GitHub fallback row is provisional (no contract, no sha256).
        let gh = github_row(&plugin, "o", "r", "asset.wasm", "v3.0.0", 5).expect("row");
        assert!(gh.compatible);
        assert_eq!(gh.origin, "github");
        assert!(gh.contract.is_none());
        assert_eq!(gh.source, "github:o/r:v3.0.0:asset.wasm");
        assert!(github_row(&plugin, "o", "r", "asset.wasm", "v1.0.0", 5).is_none());
    }
}
