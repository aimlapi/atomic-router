//! OAuth admin operations (D271, D272): ops 36–39 (`admin_plugin_oauth_start`,
//! `admin_plugin_oauth_status`, `admin_plugin_oauth_complete`,
//! `admin_plugin_oauth_disconnect`) and the unauthenticated admin-listener callback
//! entry point. Tokens are never returned or logged.

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_oauth::{CallbackOutcome, OauthManager, StartArgs};
use atomic_router_provider_host::DescribeResult;
use atomic_router_shared::error::{ErrorKind, RouterError};
use serde::Deserialize;
use serde_json::Value;

use crate::Control;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn oauth_manager(control: &Control) -> Result<&std::sync::Arc<OauthManager>, RouterError> {
    control
        .oauth
        .as_ref()
        .ok_or_else(|| RouterError::new(ErrorKind::Internal, "oauth manager is not configured"))
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OauthPluginArgs {
    #[arg(path)]
    pub plugin_id: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OauthStartArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(body)]
    pub flow: Option<String>,
    #[arg(body)]
    pub open_browser: Option<bool>,
    #[arg(body)]
    pub scopes: Option<Vec<String>>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OauthCompleteArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(body)]
    pub redirect_url: String,
}

impl Control {
    /// Describes the plugin module and remembers its descriptor `oauth` block (if any).
    async fn remember_plugin_oauth(
        &self,
        plugin: &atomic_router_store::rows::PluginRow,
    ) -> Result<bool, RouterError> {
        let module_path = self
            .managed_dir
            .join("plugins")
            .join(&plugin.slug)
            .join("module.wasm");
        let data_dir = atomic_router_provider_host::data_dir(&self.managed_dir, &plugin.slug);
        let wasm = self
            .host
            .load_module_async(&plugin.plugin_key, &module_path)
            .await
            .map_err(|error| RouterError::new(ErrorKind::InstallFailed, error))?;
        let described = self
            .host
            .describe(&plugin.plugin_key, &wasm.bytes, &data_dir, &plugin.hosts)
            .await
            .map_err(|error| RouterError::new(ErrorKind::ProviderError, error.to_string()))?;
        let descriptor = match described {
            DescribeResult::Descriptor(descriptor) => descriptor,
            DescribeResult::Incompatible { message, .. } => {
                return Err(RouterError::new(ErrorKind::InvalidRequest, message));
            }
        };
        let oauth = descriptor.get("oauth").filter(|value| !value.is_null());
        let Some(oauth) = oauth else {
            return Ok(false);
        };
        if let Some(manager) = &self.oauth {
            manager
                .remember_config(&plugin.plugin_key, &oauth.to_string())
                .map_err(store_internal)?;
        }
        Ok(true)
    }

    /// Remembers (or clears) a freshly installed/updated plugin's descriptor `oauth`
    /// block so `status`/`disconnect` never read a stale remembered config (C10).
    pub(crate) fn remember_install_oauth(
        &self,
        plugin_key: &str,
        descriptor: &Value,
    ) -> Result<(), RouterError> {
        let Some(manager) = &self.oauth else {
            return Ok(());
        };
        match descriptor.get("oauth").filter(|value| !value.is_null()) {
            Some(oauth) => manager
                .remember_config(plugin_key, &oauth.to_string())
                .map_err(store_internal),
            None => manager.clear_config(plugin_key).map_err(store_internal),
        }
    }

    #[admin_op(
        mcp = "admin_plugin_oauth_start",
        method = "POST",
        path = "/plugins/{plugin_id}/oauth/start"
    )]
    /// Starts a host-managed OAuth flow for a plugin (authorization_code, device_code or client_credentials); returns the authorization URL (always) and opens the browser when allowed.
    async fn plugin_oauth_start(&self, args: OauthStartArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let manager = oauth_manager(self)?;
        if !self.remember_plugin_oauth(&plugin).await? {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "plugin declares no oauth configuration",
            )
            .with_field("plugin_id")
            .with_hint("pick a plugin whose Settings tab shows Connect (it declares an oauth setting)")
            .with_docs("https://github.com/aimlapi/atomic-router/blob/main/docs/usage.md#17-oauth-connections"));
        }
        let started = manager
            .start(
                &plugin.plugin_key,
                StartArgs {
                    flow: args.flow,
                    open_browser: args.open_browser,
                    scopes: args.scopes,
                },
            )
            .await?;
        serde_json::to_value(started)
            .map_err(|error| RouterError::new(ErrorKind::Internal, error.to_string()))
    }

    #[admin_op(
        mcp = "admin_plugin_oauth_status",
        method = "GET",
        path = "/plugins/{plugin_id}/oauth"
    )]
    /// Returns the plugin's OAuth connection status (never tokens); performs a lazy device-code poll when due.
    async fn plugin_oauth_status(&self, args: OauthPluginArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let manager = oauth_manager(self)?;
        let status = manager.status(&plugin.plugin_key).await?;
        serde_json::to_value(status)
            .map_err(|error| RouterError::new(ErrorKind::Internal, error.to_string()))
    }

    #[admin_op(
        mcp = "admin_plugin_oauth_complete",
        method = "POST",
        path = "/plugins/{plugin_id}/oauth/complete"
    )]
    /// Completes a pending authorization-code flow from a pasted redirect URL (same validation as the loopback callback).
    async fn plugin_oauth_complete(&self, args: OauthCompleteArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let manager = oauth_manager(self)?;
        let status = manager
            .complete_redirect_url(&plugin.plugin_key, &args.redirect_url)
            .await?;
        serde_json::to_value(status)
            .map_err(|error| RouterError::new(ErrorKind::Internal, error.to_string()))
    }

    #[admin_op(
        mcp = "admin_plugin_oauth_disconnect",
        method = "DELETE",
        path = "/plugins/{plugin_id}/oauth"
    )]
    /// Disconnects the plugin's OAuth account: best-effort revocation, grant and pending flow deletion (idempotent).
    async fn plugin_oauth_disconnect(&self, args: OauthPluginArgs) -> Result<Value, RouterError> {
        let plugin = self.resolve_plugin_ref(&args.plugin_id)?;
        let manager = oauth_manager(self)?;
        let removed = manager.disconnect(&plugin.plugin_key).await?;
        Ok(serde_json::json!({"removed": removed}))
    }

    /// `GET /oauth/callback` on the admin listener (no bearer): renders the HTML outcome for
    /// the pending authorization-code flow bound to `state`. Never token material.
    pub async fn oauth_callback(&self, query: &str) -> CallbackOutcome {
        match &self.oauth {
            Some(manager) => manager.complete_callback(query).await,
            None => CallbackOutcome {
                status: 404,
                html: "<!doctype html><html><body><h1>Sign-in not in progress</h1><p>OAuth is not configured.</p></body></html>".to_string(),
            },
        }
    }
}
