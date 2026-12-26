//! Self-update admin ops (D247, spec/data-shapes.md §6 ops 21–24): `admin_update_info`,
//! `admin_update_check`, `admin_update_apply` (202), `admin_update_ignore`; the `update`
//! JSON field surfaced on `admin_connect_info` and `search_tool`; the `_meta` payload for
//! MCP `tools/call`; and the composition-root plugin refresher.

use std::sync::Arc;
use std::time::Duration;

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_update::{
    ApplyError, PluginRefreshError, PluginRefresher, UpdateInfo, UpdateStatus,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;

/// The `UpdateInfo` shape returned when no `UpdateService` is attached (tests, CLI-only
/// controls): disabled, idle, no latest/staged state (data-shapes §6).
pub fn default_update_info() -> Value {
    serde_json::to_value(UpdateInfo {
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        enabled: false,
        channel: "stable".to_string(),
        status: UpdateStatus::Idle,
        checked_at: None,
        last_success_at: None,
        latest: None,
        staged: false,
        download: None,
        ignored_version: None,
        applying: false,
        rolled_back: false,
        restart_required: false,
        last_error: None,
        plugin_error: None,
    })
    .unwrap_or(Value::Null)
}

fn version_error(version: &str) -> RouterError {
    RouterError::invalid_field(
        "version",
        format!("version must be a semver version, got {version:?}"),
    )
    .with_hint("use MAJOR.MINOR.PATCH, e.g. 0.5.0 (no leading \"v\")")
    .with_example("0.5.0")
    .with_docs(RouterError::DOCS_USAGE)
}

impl Control {
    fn update_info_json(&self) -> Value {
        match &self.update {
            Some(service) => serde_json::to_value(service.info()).unwrap_or(Value::Null),
            None => default_update_info(),
        }
    }

    fn admin_api_url(&self) -> String {
        format!(
            "{}/api/v1/admin",
            crate::connect::http_base(self.listen.admin)
        )
    }

    /// The `update` object appended to `search_tool` and `admin_connect_info` JSON
    /// (D247, data-shapes §7): `None` when no newer release is known.
    pub fn update_field(&self) -> Option<Value> {
        let service = self.update.as_ref()?;
        let info = service.info();
        let latest = info.latest?;
        Some(json!({
            "available": true,
            "current_version": info.current_version,
            "version": latest.version,
            "staged": info.staged,
            "release_url": latest.release_url,
            "admin_url": self.admin_api_url(),
        }))
    }

    /// The `_meta["io.atomic-router/update"]` value for successful MCP `tools/call`
    /// results (D247): `None` when up to date.
    pub fn update_meta(&self) -> Option<Value> {
        let service = self.update.as_ref()?;
        let info = service.info();
        let latest = info.latest?;
        Some(json!({
            "available": true,
            "version": latest.version,
            "staged": info.staged,
        }))
    }
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateInfoArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateCheckArgs {}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateApplyArgs {}

fn deserialize_present_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateIgnoreArgs {
    /// Version to ignore (`0.4.0` or `v0.4.0`); a newer version is offered again.
    /// `null` clears `ignored_version`.
    #[arg(body)]
    #[serde(default, deserialize_with = "deserialize_present_nullable_string")]
    pub version: Option<Option<String>>,
}

impl Control {
    #[admin_op(mcp = "admin_update_info", method = "GET", path = "/update")]
    /// Returns the router's update state: current version, enabled/channel, status, the
    /// latest newer release, staged/applying/rolled_back/restart_required flags and the
    /// last errors. Reads local state only (no network).
    async fn update_info(&self, _args: UpdateInfoArgs) -> Result<Value, RouterError> {
        Ok(self.update_info_json())
    }

    #[admin_op(mcp = "admin_update_check", method = "POST", path = "/update/check")]
    /// Runs an immediate single-flight update check (and downloads + stages a newer
    /// release). Returns the resulting update state; with updates disabled returns
    /// enabled=false and status=idle without network.
    async fn update_check(&self, _args: UpdateCheckArgs) -> Result<Value, RouterError> {
        let Some(service) = self.update.clone() else {
            return Ok(self.update_info_json());
        };
        let info = service.check_now().await;
        Ok(serde_json::to_value(info).unwrap_or(Value::Null))
    }

    #[admin_op(
        mcp = "admin_update_apply",
        method = "POST",
        path = "/update/apply",
        status = 202
    )]
    /// Applies the staged binary update: backs up the current binary, replaces it with
    /// the staged one and schedules a restart (~300 ms). Answers 202 {status:"applying",
    /// from_version, to_version, restart, restart_in_ms}; 409 conflict when no update is
    /// staged or the install path cannot be replaced.
    async fn update_apply(&self, _args: UpdateApplyArgs) -> Result<Value, RouterError> {
        let Some(service) = self.update.clone() else {
            return Err(RouterError::new(ErrorKind::Conflict, "no update is staged")
                .with_details(json!({ "reason": "update_not_staged" }))
                .with_hint(
                    "run admin_update_check and wait for the download, then retry admin_update_apply",
                )
                .with_docs(RouterError::DOCS_USAGE));
        };
        // L4: `[update] enabled = false` disables manual apply too.
        if !service.config().enabled {
            return Err(RouterError::new(
                ErrorKind::Conflict,
                "updates are disabled ([update] enabled = false)",
            )
            .with_details(json!({ "reason": "update_disabled" }))
            .with_hint("set [update] enabled = true in config.toml and restart")
            .with_docs(RouterError::DOCS_USAGE));
        }
        match service.apply().await {
            Ok(ack) => Ok(serde_json::to_value(ack).unwrap_or(Value::Null)),
            Err(ApplyError::Io(message)) => Err(RouterError::new(ErrorKind::Internal, message)),
            Err(error) => {
                let mut details = json!({ "reason": error.reason() });
                if let Some(path) = error.path() {
                    details["path"] = json!(path.display().to_string());
                }
                Err(RouterError::new(ErrorKind::Conflict, error.to_string()).with_details(details))
            }
        }
    }

    #[admin_op(mcp = "admin_update_ignore", method = "POST", path = "/update/ignore")]
    /// Ignores one exact version (it is no longer offered; a newer version is offered
    /// again), clears its latest/staged state and returns the resulting update info.
    /// Body {version}; a missing or malformed version is 400 invalid_request (field version).
    async fn update_ignore(&self, args: UpdateIgnoreArgs) -> Result<Value, RouterError> {
        let Some(service) = self.update.clone() else {
            let mut info = default_update_info();
            match args.version {
                Some(None) => return Ok(info),
                None => return Err(version_error("")),
                Some(Some(version)) => {
                    let Some(parsed) = atomic_router_update::parse_tag_version(version.trim())
                    else {
                        return Err(version_error(&version));
                    };
                    info["ignored_version"] = json!(parsed.to_string());
                    return Ok(info);
                }
            }
        };
        let info = match args.version {
            // `{"version": null}` clears `ignored_version`.
            Some(None) => service.clear_ignored(),
            // Missing `version` is still invalid_request with details.field = version.
            None => return Err(version_error("")),
            Some(Some(version)) => service.ignore(&version).await?,
        };
        Ok(serde_json::to_value(info).unwrap_or(Value::Null))
    }
}

/// The composition-root [`PluginRefresher`] (D247): reinstalls installed default provider
/// plugins whose `source_ref` is pinned to the old release tag from the new tag through
/// the same GitHub fetch + `Control::install_bytes` path as boot installs.
pub struct ControlPluginRefresher {
    control: Arc<Control>,
    repo: String,
}

impl ControlPluginRefresher {
    pub fn new(control: Arc<Control>, repo: String) -> Self {
        Self { control, repo }
    }
}

impl PluginRefresher for ControlPluginRefresher {
    fn reinstall_default_plugins(&self, from_tag: &str, to_tag: &str) -> Vec<PluginRefreshError> {
        let plugins = match self.control.db.list_plugins() {
            Ok(plugins) => plugins,
            Err(error) => {
                return vec![PluginRefreshError {
                    plugin_key: "*".to_string(),
                    message: format!("list plugins: {error}"),
                }];
            }
        };
        let candidates =
            atomic_router_update::refresh_candidates(&plugins, &self.repo, from_tag, to_tag);
        let mut errors = Vec::new();
        for candidate in candidates {
            let control = self.control.clone();
            let source_ref = candidate.target_source_ref.clone();
            let result =
                block_on_future(async move { fetch_and_install(&control, &source_ref).await });
            match result {
                Ok(Ok(())) => {}
                Ok(Err(message)) => errors.push(PluginRefreshError {
                    plugin_key: candidate.plugin_key,
                    message,
                }),
                Err(message) => errors.push(PluginRefreshError {
                    plugin_key: candidate.plugin_key,
                    message,
                }),
            }
        }
        errors
    }
}

async fn fetch_and_install(control: &Arc<Control>, source_ref: &str) -> Result<(), String> {
    let (org, repo, tag, asset) = atomic_router_shared::naming::parse_github_id(source_ref)
        .ok_or_else(|| format!("invalid github plugin id {source_ref:?}"))?;
    let url = format!(
        "{}/{org}/{repo}/releases/download/{tag}/{asset}",
        crate::plugins::github_base_url()
    );
    let budget = Duration::from_millis(control.host.config().install_ms.max(1));
    let response =
        crate::plugins::github_fetch(&url, budget, control.max_plugin_bytes as usize).await?;
    if !(200..300).contains(&response.status) {
        return Err(crate::plugins::github_status_message(&url, response.status));
    }
    control
        .install_bytes(source_ref, response.body, budget)
        .await
        .map(|_| ())
        .map_err(|error| error.message)
}

/// Runs `future` to completion from a synchronous caller (`mark_ready` on the multi-thread
/// runtime; a private runtime on a current-thread / non-tokio caller).
fn block_on_future<F>(future: F) -> Result<F::Output, String>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle)
            if matches!(
                handle.runtime_flavor(),
                tokio::runtime::RuntimeFlavor::MultiThread
            ) =>
        {
            Ok(tokio::task::block_in_place(|| handle.block_on(future)))
        }
        Ok(_) => std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let output = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|error| error.to_string())?
                        .block_on(future);
                    Ok(output)
                })
                .join()
                .map_err(|_| "plugin refresh thread panicked".to_string())?
        }),
        Err(_) => {
            let output = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())?
                .block_on(future);
            Ok(output)
        }
    }
}
