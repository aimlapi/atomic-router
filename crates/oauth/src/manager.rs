//! `OauthManager` (D271, D272): discovery, DCR, PKCE, state, `iss` validation, flows
//! (authorization-code, device-code, client-credentials), paste-redirect completion,
//! refresh single-flight with rotation, revocation, and host token resolution.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use atomic_router_config::schema::OauthConfig;
use atomic_router_provider_host::OauthTokens;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_store::Db;
use atomic_router_store::oauth::{OauthFlowRow, OauthGrantRow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{
    FLOW_AUTHORIZATION_CODE, FLOW_CLIENT_CREDENTIALS, FLOW_DEVICE_CODE, OauthBlock,
};
use crate::discovery::{self, Resolved};
use crate::flow::{
    CallbackParams, DeviceAuthorization, FLOW_PRUNE_MS, TokenResponse, apply_client_auth,
    authorization_url, expires_at_from, grant_expires_at, parse_callback, sanitize_error,
};
use crate::opener::{BrowserOpener, disabled_by_env};
use crate::pkce::{challenge_s256, flow_id, generate_state, generate_verifier};
use crate::register::register_client;

const DEVICE_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// `OauthStatus` wire shape (data-shapes §6, D272): never any token.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OauthStatus {
    pub configured: bool,
    pub connected: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<OauthFlowInfo>,
}

/// Pending flow info embedded in `OauthStatus`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OauthFlowInfo {
    pub flow_id: String,
    pub flow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_uri_complete: Option<String>,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_s: Option<i64>,
}

/// `admin_plugin_oauth_start` body (all fields optional).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StartArgs {
    #[serde(default)]
    pub flow: Option<String>,
    #[serde(default)]
    pub open_browser: Option<bool>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
}

/// `OauthStartResult` wire shape.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OauthStartResult {
    pub flow_id: String,
    pub flow: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_opened: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_uri_complete: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_s: Option<i64>,
    pub expires_at: i64,
}

/// The rendered callback outcome: HTTP status + HTML body (no token material).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackOutcome {
    pub status: u16,
    pub html: String,
    /// Plugin whose flow completed (D300: the caller wakes the catalog sync on success).
    pub plugin_key: Option<String>,
}

#[derive(Debug)]
struct FlowFailure {
    reason: &'static str,
    message: String,
    provider: bool,
}

impl FlowFailure {
    fn invalid(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            provider: false,
        }
    }

    fn provider(message: impl Into<String>) -> Self {
        Self {
            reason: "exchange_failed",
            message: message.into(),
            provider: true,
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("oauth store: {error}"))
}

fn invalid(reason: &'static str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_details(json!({"reason": reason}))
}

fn upstream(reason: &str, message: impl Into<String>) -> RouterError {
    RouterError::provider_error(502, "provider_error", message)
        .with_details(json!({"reason": reason}))
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_page(title: &str, message: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body><h1>{}</h1><p>{}</p></body></html>",
        html_escape(title),
        html_escape(title),
        html_escape(message)
    )
}

type GrantLocks = Mutex<HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>>;

/// Host OAuth manager (D271). Cheap to share behind `Arc`; all state is in SQLite plus the
/// per-grant single-flight lock map.
pub struct OauthManager {
    db: Arc<Db>,
    http: reqwest::Client,
    cfg: OauthConfig,
    opener: Arc<dyn BrowserOpener>,
    locks: GrantLocks,
    setting_names_cache: Mutex<HashMap<String, (u64, Vec<String>)>>,
}

impl OauthManager {
    pub fn new(
        db: Arc<Db>,
        http: reqwest::Client,
        cfg: OauthConfig,
        opener: Arc<dyn BrowserOpener>,
    ) -> Self {
        Self {
            db,
            http,
            cfg,
            opener,
            locks: Mutex::new(HashMap::new()),
            setting_names_cache: Mutex::new(HashMap::new()),
        }
    }

    fn refresh_skew_ms(&self) -> i64 {
        self.cfg.refresh_skew_s.max(0) * 1000
    }

    fn flow_timeout_ms(&self) -> i64 {
        self.cfg.flow_timeout_s.max(1) * 1000
    }

    fn lock_for(&self, plugin_key: &str, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Prune idle entries (only the map holds the Arc) so the map stays bounded (S11).
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        locks
            .entry((plugin_key.to_string(), name.to_string()))
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// The remembered descriptor `oauth` block, if any (D300: `remember_plugin_oauth`
    /// prefers it over re-describing the wasm).
    pub fn remembered_config(&self, plugin_key: &str) -> Result<Option<OauthBlock>, RouterError> {
        self.load_block(plugin_key)
    }

    /// Remembers the plugin's descriptor `oauth` block (from `describe()`).
    pub fn remember_config(&self, plugin_key: &str, oauth_json: &str) -> Result<(), RouterError> {
        self.db
            .remember_oauth_config(plugin_key, oauth_json, now_ms())
            .map_err(internal)
    }

    /// Clears the remembered descriptor `oauth` block (descriptor no longer declares one).
    pub fn clear_config(&self, plugin_key: &str) -> Result<(), RouterError> {
        self.db.clear_oauth_config(plugin_key).map_err(internal)
    }

    /// Host allowlist for `GET /oauth/callback` (S6): loopback hosts plus the configured
    /// `[oauth] redirect_uri` host.
    pub fn callback_host_allowed(&self, host: &str) -> bool {
        let hostname = host
            .trim()
            .rsplit_once(':')
            .map(|(name, port)| {
                if port.chars().all(|c| c.is_ascii_digit()) {
                    name
                } else {
                    host.trim()
                }
            })
            .unwrap_or(host.trim())
            .trim_start_matches('[')
            .trim_end_matches(']');
        if matches!(hostname, "localhost" | "127.0.0.1" | "::1") {
            return true;
        }
        if self.cfg.redirect_uri.is_empty() {
            return false;
        }
        url::Url::parse(&self.cfg.redirect_uri)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .is_some_and(|allowed| allowed == hostname)
    }

    fn load_block(&self, plugin_key: &str) -> Result<Option<OauthBlock>, RouterError> {
        let stored = self.db.oauth_config(plugin_key).map_err(internal)?;
        match stored {
            Some(json) => OauthBlock::parse(&json)
                .map(Some)
                .map_err(|error| RouterError::new(ErrorKind::InvalidRequest, error)),
            None => Ok(None),
        }
    }

    fn setting_names(&self, plugin_key: &str) -> Result<Vec<String>, RouterError> {
        let generation = self.db.catalog_generation();
        if let Some((cached_generation, names)) = self
            .setting_names_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(plugin_key)
            .cloned()
            && cached_generation == generation
        {
            return Ok(names);
        }
        let names = self.db.oauth_setting_names(plugin_key).map_err(internal)?;
        self.setting_names_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(plugin_key.to_string(), (generation, names.clone()));
        Ok(names)
    }

    /// The oauth setting name for the plugin (`oauth.name` when remembered, else the
    /// declared kind-`oauth` setting).
    fn primary_name(
        &self,
        plugin_key: &str,
        block: Option<&OauthBlock>,
    ) -> Result<Option<String>, RouterError> {
        if let Some(block) = block {
            return Ok(Some(block.name.clone()));
        }
        Ok(self.setting_names(plugin_key)?.into_iter().next())
    }

    /// `admin_plugin_oauth_status` (op 37): never any token; lazy device poll. Reads are
    /// lock-free; the per-`(plugin, name)` lock is taken only for a due device-code poll
    /// or a single-flight refresh attempt, and a refresh never queues a poll behind the
    /// 15 s token exchange (D300).
    pub async fn status(&self, plugin_key: &str) -> Result<OauthStatus, RouterError> {
        let block = self.load_block(plugin_key)?;
        let name = self.primary_name(plugin_key, block.as_ref())?;
        let Some(name) = name else {
            return Ok(OauthStatus {
                configured: false,
                connected: false,
                status: "disconnected".to_string(),
                ..OauthStatus::default()
            });
        };
        // Lazy device-code poll when due, single-flighted per (plugin, name) (S7).
        let latest = self
            .db
            .latest_oauth_flow(plugin_key, &name)
            .map_err(internal)?;
        if let Some(flow) = latest.as_ref()
            && flow.status == "pending"
            && flow.flow == FLOW_DEVICE_CODE
            && flow.next_poll_at.is_some_and(|next| next <= now_ms())
        {
            let lock = self.lock_for(plugin_key, &name);
            let _guard = lock.lock().await;
            if let Some(mut flow) = self
                .db
                .latest_oauth_flow(plugin_key, &name)
                .map_err(internal)?
                && flow.status == "pending"
                && flow.flow == FLOW_DEVICE_CODE
                && flow.next_poll_at.is_some_and(|next| next <= now_ms())
            {
                self.poll_device(&mut flow, block.as_ref()).await;
            }
        }
        let now = now_ms();
        let grant = self
            .db
            .get_oauth_grant(plugin_key, &name)
            .map_err(internal)?;
        let latest = self
            .db
            .latest_oauth_flow(plugin_key, &name)
            .map_err(internal)?;
        let mut expired_flow: Option<OauthFlowRow> = None;
        if let Some(flow) = latest.as_ref().filter(|flow| flow.status == "pending") {
            if now > flow.expires_at {
                let mut expired = flow.clone();
                expired.status = "expired".to_string();
                expired.error = Some("expired".to_string());
                let _ = self.db.update_oauth_flow(&expired);
                // D300: an expired pending flow must not hide a still-connected grant —
                // fall through to the grant branch.
                expired_flow = Some(expired);
            } else {
                // D336: a pending flow never hides an existing valid grant — report
                // `connected: true` with `status: "pending"` while the new flow runs.
                if let Some(existing) = grant.as_ref()
                    && existing.status == "connected"
                {
                    let usable = existing.expires_at.is_none_or(|expires_at| {
                        expires_at.saturating_sub(now) > self.refresh_skew_ms()
                    });
                    if usable {
                        let mut status = connected_status(existing);
                        status.status = "pending".to_string();
                        status.flow = Some(flow_info(flow));
                        return Ok(status);
                    }
                    if existing.refresh_token.is_some() || existing.client_secret.is_some() {
                        let lock = self.lock_for(plugin_key, &name);
                        if let Ok(_guard) = lock.try_lock() {
                            let _ = self.refresh_grant_locked(existing, block.as_ref()).await;
                        }
                        let refreshed = self
                            .db
                            .get_oauth_grant(plugin_key, &name)
                            .map_err(internal)?
                            .unwrap_or_else(|| existing.clone());
                        let usable_now = refreshed.status == "connected"
                            && refreshed.expires_at.is_none_or(|expires_at| {
                                expires_at.saturating_sub(now_ms()) > self.refresh_skew_ms()
                            });
                        if usable_now {
                            let mut status = connected_status(&refreshed);
                            status.status = "pending".to_string();
                            status.flow = Some(flow_info(flow));
                            return Ok(status);
                        }
                    }
                }
                return Ok(OauthStatus {
                    configured: true,
                    connected: false,
                    status: "pending".to_string(),
                    issuer: flow.issuer.clone(),
                    client_id: Some(flow.client_id.clone()),
                    redirect_uri: flow.redirect_uri.clone(),
                    flow: Some(flow_info(flow)),
                    ..OauthStatus::default()
                });
            }
        }
        if let Some(grant) = grant {
            if grant.status == "connected" {
                let usable = grant.expires_at.is_none_or(|expires_at| {
                    expires_at.saturating_sub(now) > self.refresh_skew_ms()
                });
                if usable {
                    return Ok(connected_status(&grant));
                }
                // Expired (or inside the refresh skew): never report it as connected.
                if grant.refresh_token.is_none() && grant.client_secret.is_none() {
                    let _ = self.mark_needs_reauth(
                        &grant,
                        "access token expired and no refresh token is available",
                    );
                    let updated = self
                        .db
                        .get_oauth_grant(plugin_key, &name)
                        .map_err(internal)?
                        .unwrap_or(grant);
                    return Ok(needs_reauth_status(&updated));
                }
                // Single-flight refresh, bounded by the 15 s HTTP timeout; try_lock so a
                // concurrent poll never queues behind a token exchange (D300).
                let lock = self.lock_for(plugin_key, &name);
                if let Ok(_guard) = lock.try_lock()
                    && let Some(current) = self
                        .db
                        .get_oauth_grant(plugin_key, &name)
                        .map_err(internal)?
                    && current.status == "connected"
                    && current.expires_at.is_some_and(|expires_at| {
                        expires_at.saturating_sub(now) <= self.refresh_skew_ms()
                    })
                {
                    let _ = self.refresh_grant_locked(&current, block.as_ref()).await;
                }
                let refreshed = self
                    .db
                    .get_oauth_grant(plugin_key, &name)
                    .map_err(internal)?
                    .unwrap_or(grant);
                if refreshed.status == "needs_reauth" {
                    return Ok(needs_reauth_status(&refreshed));
                }
                let usable_now = refreshed.expires_at.is_none_or(|expires_at| {
                    expires_at.saturating_sub(now_ms()) > self.refresh_skew_ms()
                });
                if refreshed.status == "connected" && usable_now {
                    return Ok(connected_status(&refreshed));
                }
                return Ok(expired_grant_status(&refreshed));
            }
            if grant.status == "needs_reauth" {
                return Ok(needs_reauth_status(&grant));
            }
        }
        if let Some(flow) = expired_flow {
            return Ok(OauthStatus {
                configured: true,
                connected: false,
                status: "expired".to_string(),
                issuer: flow.issuer.clone(),
                client_id: Some(flow.client_id.clone()),
                redirect_uri: flow.redirect_uri.clone(),
                last_error: flow.error.clone(),
                flow: Some(flow_info(&flow)),
                ..OauthStatus::default()
            });
        }
        if let Some(flow) = latest
            && matches!(flow.status.as_str(), "failed" | "expired")
        {
            return Ok(OauthStatus {
                configured: true,
                connected: false,
                status: flow.status.clone(),
                issuer: flow.issuer.clone(),
                client_id: Some(flow.client_id.clone()),
                redirect_uri: flow.redirect_uri.clone(),
                last_error: flow.error.clone(),
                flow: None,
                ..OauthStatus::default()
            });
        }
        Ok(OauthStatus {
            configured: true,
            connected: false,
            status: "disconnected".to_string(),
            ..OauthStatus::default()
        })
    }

    fn secret_setting(&self, plugin_key: &str, name: &str) -> Result<Option<String>, RouterError> {
        let row = self.db.get_setting(plugin_key, name).map_err(internal)?;
        Ok(row
            .and_then(|row| row.value)
            .filter(|value| !value.is_empty()))
    }

    fn client_secret_for(
        &self,
        plugin_key: &str,
        block: &OauthBlock,
    ) -> Result<Option<String>, RouterError> {
        if block.client_auth == "none" {
            return Ok(None);
        }
        let Some(setting) = block.client_secret_setting.as_deref() else {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "client_auth requires client_secret_setting",
            )
            .with_field("client_secret_setting"));
        };
        let secret = self.secret_setting(plugin_key, setting)?.ok_or_else(|| {
            RouterError::new(
                ErrorKind::InvalidRequest,
                format!("client secret setting `{setting}` is not set"),
            )
            .with_field("client_secret_setting")
        })?;
        Ok(Some(secret))
    }

    /// Resolves the redirect URI: descriptor override wins, else `[oauth] redirect_uri`
    /// (already resolved to the bound admin listener at boot).
    fn redirect_uri(&self, block: &OauthBlock) -> Result<String, RouterError> {
        let redirect = block
            .redirect_uri
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.cfg.redirect_uri.clone());
        if redirect.is_empty() || !discovery::endpoint_url_ok(&redirect) {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("invalid OAuth redirect URI {redirect:?}"),
            ));
        }
        Ok(redirect)
    }

    /// `admin_plugin_oauth_start` (op 36).
    pub async fn start(
        &self,
        plugin_key: &str,
        args: StartArgs,
    ) -> Result<OauthStartResult, RouterError> {
        let block = self.load_block(plugin_key)?.ok_or_else(|| {
            RouterError::new(
                ErrorKind::InvalidRequest,
                "plugin declares no oauth configuration",
            )
        })?;
        let flow = args
            .flow
            .clone()
            .filter(|flow| !flow.is_empty())
            .unwrap_or_else(|| block.flow.clone());
        if !matches!(
            flow.as_str(),
            FLOW_AUTHORIZATION_CODE | FLOW_DEVICE_CODE | FLOW_CLIENT_CREDENTIALS
        ) {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("unsupported oauth flow {flow:?}"),
            )
            .with_field("flow"));
        }
        if flow != block.flow
            && !(flow == FLOW_DEVICE_CODE && block.flow == FLOW_AUTHORIZATION_CODE)
        {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!(
                    "flow {flow:?} is not supported by this plugin (declared {:?})",
                    block.flow
                ),
            )
            .with_field("flow"));
        }
        let scopes = match &args.scopes {
            Some(requested) => {
                for scope in requested {
                    if !block.scopes.iter().any(|declared| declared == scope) {
                        return Err(RouterError::new(
                            ErrorKind::InvalidRequest,
                            format!("scope {scope:?} is not declared by the plugin"),
                        )
                        .with_field("scopes"));
                    }
                }
                requested.clone()
            }
            None => block.scopes.clone(),
        };
        let scope = scopes.join(" ");
        if !matches!(
            block.client_auth.as_str(),
            "none" | "client_secret_post" | "client_secret_basic"
        ) {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("unsupported client_auth {:?}", block.client_auth),
            ));
        }
        let redirect_uri = self.redirect_uri(&block)?;
        // D300: serialize concurrent starts (double click / two tabs) on the
        // per-(plugin, name) lock across delete-pending + DCR + insert.
        let start_lock = self.lock_for(plugin_key, &block.name);
        let _start_guard = start_lock.lock().await;
        let resolved = discovery::resolve(&self.http, &block)
            .await
            .map_err(|error| upstream("discovery", error))?;
        if flow == FLOW_DEVICE_CODE && resolved.device_authorization_endpoint.is_none() {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "device_code flow requires a device_authorization_endpoint (configured or discovered)",
            ));
        }
        if block.client_auth == "client_secret_basic"
            && let Some(methods) = &resolved.token_endpoint_auth_methods
            && !methods.iter().any(|method| method == "client_secret_basic")
        {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "authorization server does not support client_secret_basic",
            ));
        }
        let client_secret = self.client_secret_for(plugin_key, &block)?;
        let now = now_ms();
        let _ = self.db.prune_oauth_flows(now - FLOW_PRUNE_MS);
        // Keep the newest flow row as a durable registered-client cache (S9): remember
        // its client_id before a new start supersedes pending rows.
        let cached_flow = self
            .db
            .latest_oauth_flow(plugin_key, &block.name)
            .map_err(internal)?;
        let _ = self.db.delete_pending_oauth_flows(plugin_key, &block.name);

        // Client id: descriptor client_id → stored grant client_id (same issuer + redirect)
        // → latest flow client_id (same issuer + redirect) → DCR.
        let existing_grant = self
            .db
            .get_oauth_grant(plugin_key, &block.name)
            .map_err(internal)?;
        let client_id = if let Some(client_id) = block.client_id.clone().filter(|id| !id.is_empty())
        {
            client_id
        } else if let Some(grant) = existing_grant
            .as_ref()
            .filter(|grant| grant.issuer == resolved.issuer && grant.redirect_uri == redirect_uri)
        {
            grant.client_id.clone()
        } else if let Some(flow) = cached_flow.as_ref().filter(|flow| {
            existing_grant.as_ref().is_none_or(|grant| {
                grant.issuer == resolved.issuer && grant.redirect_uri == redirect_uri
            }) && flow.issuer == resolved.issuer
                && flow.redirect_uri.as_deref() == Some(redirect_uri.as_str())
                && !flow.client_id.is_empty()
        }) {
            flow.client_id.clone()
        } else {
            if flow == FLOW_CLIENT_CREDENTIALS {
                return Err(RouterError::new(
                    ErrorKind::InvalidRequest,
                    "client_credentials flow requires client_id",
                ));
            }
            // D300: DCR registers a public client; a non-`none` client_auth needs a
            // pre-registered client_id + client_secret_setting.
            if block.client_auth != "none" {
                return Err(RouterError::new(
                    ErrorKind::InvalidRequest,
                    format!(
                        "client_auth {:?} requires a declared client_id (dynamic client registration registers a public client)",
                        block.client_auth
                    ),
                )
                .with_field("client_id"));
            }
            let Some(endpoint) = resolved.registration_endpoint.as_deref() else {
                return Err(upstream(
                    "discovery",
                    "authorization server has no registration_endpoint and the plugin declares no client_id",
                ));
            };
            register_client(
                &self.http,
                endpoint,
                &redirect_uri,
                &scope,
                &block.client_auth,
            )
            .await
            .map_err(|error| upstream("registration", error))?
        };
        if flow == FLOW_CLIENT_CREDENTIALS {
            return self
                .start_client_credentials(
                    plugin_key,
                    &block,
                    &resolved,
                    &scope,
                    &redirect_uri,
                    &client_id,
                    client_secret.as_deref(),
                    now,
                )
                .await;
        }
        if flow == FLOW_DEVICE_CODE {
            return self
                .start_device(
                    plugin_key,
                    &block,
                    &resolved,
                    &scope,
                    &redirect_uri,
                    &client_id,
                    client_secret.as_deref(),
                    now,
                )
                .await;
        }
        // Authorization code + PKCE S256.
        let Some(authorization_endpoint) = resolved.authorization_endpoint.as_deref() else {
            return Err(upstream(
                "discovery",
                "authorization server metadata has no authorization_endpoint",
            ));
        };
        let state = generate_state();
        let verifier = generate_verifier();
        let challenge = challenge_s256(&verifier);
        let url = authorization_url(
            authorization_endpoint,
            &client_id,
            &redirect_uri,
            &scope,
            &state,
            &challenge,
            block.resource.as_deref(),
            &block.extra_authorize_params,
        )
        .map_err(|error| RouterError::new(ErrorKind::InvalidRequest, error))?;
        let id = flow_id();
        let expires_at = now + self.flow_timeout_ms();
        let row = OauthFlowRow {
            flow_id: id.clone(),
            plugin_key: plugin_key.to_string(),
            name: block.name.clone(),
            flow: FLOW_AUTHORIZATION_CODE.to_string(),
            state: Some(state),
            code_verifier: Some(verifier),
            redirect_uri: Some(redirect_uri.clone()),
            authorization_url: Some(url.clone()),
            issuer: resolved.issuer.clone(),
            token_endpoint: resolved.token_endpoint.clone(),
            revocation_endpoint: resolved.revocation_endpoint.clone(),
            client_id: client_id.clone(),
            client_secret: client_secret.clone(),
            resource: block.resource.clone(),
            scope: Some(scope.clone()),
            device_code: None,
            user_code: None,
            verification_uri: None,
            interval_s: None,
            created_at: now,
            expires_at,
            status: "pending".to_string(),
            next_poll_at: None,
            error: None,
        };
        self.db.insert_oauth_flow(&row).map_err(internal)?;
        let browser_opened = self.maybe_open(args.open_browser.unwrap_or(true), &url);
        Ok(OauthStartResult {
            flow_id: id,
            flow: FLOW_AUTHORIZATION_CODE.to_string(),
            status: "pending".to_string(),
            authorization_url: Some(url),
            redirect_uri: Some(redirect_uri),
            browser_opened: Some(browser_opened),
            expires_at,
            ..OauthStartResult::default()
        })
    }

    fn maybe_open(&self, requested: bool, url: &str) -> bool {
        if !requested || !self.cfg.open_browser || disabled_by_env() {
            return false;
        }
        let opened = self.opener.open(url);
        if !opened {
            tracing::debug!(
                url,
                "oauth browser launch failed; open the authorization URL manually"
            );
        }
        opened
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_client_credentials(
        &self,
        plugin_key: &str,
        block: &OauthBlock,
        resolved: &Resolved,
        scope: &str,
        redirect_uri: &str,
        client_id: &str,
        client_secret: Option<&str>,
        now: i64,
    ) -> Result<OauthStartResult, RouterError> {
        if block.client_auth == "none" || client_secret.is_none() {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "client_credentials flow requires a client auth and client secret",
            ));
        }
        let (status, response) = self
            .token_request(
                &resolved.token_endpoint,
                &[
                    (
                        "grant_type".to_string(),
                        FLOW_CLIENT_CREDENTIALS.to_string(),
                    ),
                    ("scope".to_string(), scope.to_string()),
                ],
                block.resource.as_deref(),
                client_id,
                client_secret,
                &block.client_auth,
            )
            .await
            .map_err(|error| upstream("token", error))?;
        if !(200..300).contains(&status) || response.access_token.is_none() {
            return Err(upstream("token", token_error_message(status, &response)));
        }
        let expires_at = grant_expires_at(now, response.expires_in, true);
        let grant = OauthGrantRow {
            plugin_key: plugin_key.to_string(),
            name: block.name.clone(),
            issuer: resolved.issuer.clone(),
            token_endpoint: resolved.token_endpoint.clone(),
            revocation_endpoint: resolved.revocation_endpoint.clone(),
            registration_endpoint: resolved.registration_endpoint.clone(),
            client_id: client_id.to_string(),
            client_secret: client_secret.map(str::to_string),
            redirect_uri: redirect_uri.to_string(),
            resource: block.resource.clone(),
            scope: response.scope.clone().or_else(|| Some(scope.to_string())),
            token_type: response
                .token_type
                .clone()
                .unwrap_or_else(|| "Bearer".to_string()),
            access_token: response.access_token.clone(),
            refresh_token: response.refresh_token.clone(),
            expires_at,
            status: "connected".to_string(),
            connected_at: now,
            updated_at: now,
            last_error: None,
        };
        self.db.upsert_oauth_grant(&grant).map_err(internal)?;
        Ok(OauthStartResult {
            flow_id: flow_id(),
            flow: FLOW_CLIENT_CREDENTIALS.to_string(),
            status: "connected".to_string(),
            redirect_uri: Some(redirect_uri.to_string()),
            expires_at: expires_at.unwrap_or(0),
            ..OauthStartResult::default()
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_device(
        &self,
        plugin_key: &str,
        block: &OauthBlock,
        resolved: &Resolved,
        scope: &str,
        redirect_uri: &str,
        client_id: &str,
        client_secret: Option<&str>,
        now: i64,
    ) -> Result<OauthStartResult, RouterError> {
        let Some(device_endpoint) = resolved.device_authorization_endpoint.as_deref() else {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "device_code flow requires a device_authorization_endpoint",
            ));
        };
        let mut form = vec![
            ("client_id".to_string(), client_id.to_string()),
            ("scope".to_string(), scope.to_string()),
        ];
        if let Some(resource) = block.resource.as_deref().filter(|value| !value.is_empty()) {
            form.push(("resource".to_string(), resource.to_string()));
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            client_id,
            client_secret,
            &block.client_auth,
        );
        let outcome = crate::http::post_form(&self.http, device_endpoint, &form, &headers)
            .await
            .map_err(|error| upstream("device_authorization", error))?;
        if outcome.status != 200 {
            return Err(upstream(
                "device_authorization",
                format!(
                    "device authorization failed: HTTP {} {}",
                    outcome.status,
                    sanitize_error(&outcome.body_text())
                ),
            ));
        }
        let mut device: DeviceAuthorization = serde_json::from_slice(&outcome.body)
            .map_err(|error| upstream("device_authorization", format!("invalid JSON: {error}")))?;
        device.bound();
        if let Some(error) = &device.error {
            return Err(upstream(
                "device_authorization",
                device
                    .error_description
                    .clone()
                    .unwrap_or_else(|| error.clone()),
            ));
        }
        if device.device_code.is_empty() || device.user_code.is_empty() {
            return Err(upstream(
                "device_authorization",
                "device authorization response has no device_code/user_code",
            ));
        }
        let interval_s = device.interval.unwrap_or(5).clamp(1, 300);
        let expires_at =
            expires_at_from(now, Some(device.expires_in.unwrap_or(900).clamp(1, 3600)))
                .unwrap_or(now);
        let id = flow_id();
        let row = OauthFlowRow {
            flow_id: id.clone(),
            plugin_key: plugin_key.to_string(),
            name: block.name.clone(),
            flow: FLOW_DEVICE_CODE.to_string(),
            state: None,
            code_verifier: None,
            redirect_uri: Some(redirect_uri.to_string()),
            authorization_url: device.verification_uri_complete.clone(),
            issuer: resolved.issuer.clone(),
            token_endpoint: resolved.token_endpoint.clone(),
            revocation_endpoint: resolved.revocation_endpoint.clone(),
            client_id: client_id.to_string(),
            client_secret: client_secret.map(str::to_string),
            resource: block.resource.clone(),
            scope: Some(scope.to_string()),
            device_code: Some(device.device_code.clone()),
            user_code: Some(device.user_code.clone()),
            verification_uri: Some(device.verification_uri.clone()),
            interval_s: Some(interval_s),
            created_at: now,
            expires_at,
            status: "pending".to_string(),
            next_poll_at: Some(now + interval_s * 1000),
            error: None,
        };
        self.db.insert_oauth_flow(&row).map_err(internal)?;
        Ok(OauthStartResult {
            flow_id: id,
            flow: FLOW_DEVICE_CODE.to_string(),
            status: "pending".to_string(),
            redirect_uri: Some(redirect_uri.to_string()),
            browser_opened: Some(false),
            user_code: Some(device.user_code.clone()),
            verification_uri: Some(device.verification_uri.clone()),
            verification_uri_complete: device.verification_uri_complete.clone(),
            interval_s: Some(interval_s),
            expires_at,
            ..OauthStartResult::default()
        })
    }

    /// Sends a token-endpoint form request, applying client auth.
    async fn token_request(
        &self,
        token_endpoint: &str,
        form: &[(String, String)],
        resource: Option<&str>,
        client_id: &str,
        client_secret: Option<&str>,
        client_auth: &str,
    ) -> Result<(u16, TokenResponse), String> {
        let mut form: Vec<(String, String)> = form.to_vec();
        if let Some(resource) = resource.filter(|value| !value.is_empty())
            && !form.iter().any(|(key, _)| key == "resource")
        {
            form.push(("resource".to_string(), resource.to_string()));
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            client_id,
            client_secret,
            client_auth,
        );
        let outcome = crate::http::post_form(&self.http, token_endpoint, &form, &headers).await?;
        let mut response =
            serde_json::from_slice::<TokenResponse>(&outcome.body).unwrap_or_else(|_| {
                TokenResponse {
                    error: Some("invalid_response".to_string()),
                    error_description: Some(sanitize_error(&outcome.body_text())),
                    ..TokenResponse::default()
                }
            });
        response.bound();
        Ok((outcome.status, response))
    }

    async fn poll_device(&self, flow: &mut OauthFlowRow, block: Option<&OauthBlock>) {
        let now = now_ms();
        if now > flow.expires_at {
            flow.status = "expired".to_string();
            flow.error = Some("expired".to_string());
            let _ = self.db.update_oauth_flow(flow);
            return;
        }
        let Some(device_code) = flow.device_code.clone() else {
            return;
        };
        let mut form = vec![
            ("grant_type".to_string(), DEVICE_GRANT_TYPE.to_string()),
            ("device_code".to_string(), device_code),
            ("client_id".to_string(), flow.client_id.clone()),
        ];
        if let Some(resource) = flow.resource.as_deref().filter(|value| !value.is_empty()) {
            form.push(("resource".to_string(), resource.to_string()));
        }
        let client_auth = block
            .map(|block| block.client_auth.as_str())
            .unwrap_or("none");
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            &flow.client_id,
            flow.client_secret.as_deref(),
            client_auth,
        );
        let Ok(outcome) =
            crate::http::post_form(&self.http, &flow.token_endpoint, &form, &headers).await
        else {
            flow.next_poll_at =
                Some(now.saturating_add(flow.interval_s.unwrap_or(5).clamp(1, 300) * 1000));
            let _ = self.db.update_oauth_flow(flow);
            return;
        };
        let mut response =
            serde_json::from_slice::<TokenResponse>(&outcome.body).unwrap_or_default();
        response.bound();
        if let Some(error) = response.error.as_deref() {
            match error {
                "authorization_pending" => {
                    flow.next_poll_at =
                        Some(now.saturating_add(flow.interval_s.unwrap_or(5).clamp(1, 300) * 1000));
                }
                "slow_down" => {
                    let interval = (flow.interval_s.unwrap_or(5).clamp(1, 300) + 5).min(300);
                    flow.interval_s = Some(interval);
                    flow.next_poll_at = Some(now.saturating_add(interval * 1000));
                }
                other => {
                    flow.status = "failed".to_string();
                    flow.error = Some(sanitize_error(
                        response.error_description.as_deref().unwrap_or(other),
                    ));
                }
            }
            let _ = self.db.update_oauth_flow(flow);
            return;
        }
        if !(200..300).contains(&outcome.status) || response.access_token.is_none() {
            flow.next_poll_at =
                Some(now.saturating_add(flow.interval_s.unwrap_or(5).clamp(1, 300) * 1000));
            let _ = self.db.update_oauth_flow(flow);
            return;
        }
        let expires_at = grant_expires_at(
            now,
            response.expires_in,
            response.refresh_token.is_some() || flow.client_secret.is_some(),
        );
        let grant = OauthGrantRow {
            plugin_key: flow.plugin_key.clone(),
            name: flow.name.clone(),
            issuer: flow.issuer.clone(),
            token_endpoint: flow.token_endpoint.clone(),
            revocation_endpoint: flow.revocation_endpoint.clone(),
            registration_endpoint: block.and_then(|block| block.registration_endpoint.clone()),
            client_id: flow.client_id.clone(),
            client_secret: flow.client_secret.clone(),
            redirect_uri: flow.redirect_uri.clone().unwrap_or_default(),
            resource: flow.resource.clone(),
            scope: response.scope.clone().or_else(|| flow.scope.clone()),
            token_type: response
                .token_type
                .clone()
                .unwrap_or_else(|| "Bearer".to_string()),
            access_token: response.access_token.clone(),
            refresh_token: response.refresh_token.clone(),
            expires_at,
            status: "connected".to_string(),
            connected_at: now,
            updated_at: now,
            last_error: None,
        };
        if self.db.upsert_oauth_grant(&grant).is_ok() {
            flow.status = "connected".to_string();
            flow.error = None;
            flow.next_poll_at = None;
            let _ = self.db.update_oauth_flow(flow);
        }
    }

    /// Validates `iss` (RFC 9207) for a flow: a present `iss` must equal the recorded
    /// issuer; when the AS advertises `authorization_response_iss_parameter_supported`
    /// (discovered metadata), a missing `iss` is rejected too.
    async fn validate_iss(
        &self,
        flow: &OauthFlowRow,
        params: &CallbackParams,
    ) -> Result<(), FlowFailure> {
        let Some(expected) = flow.issuer.as_deref() else {
            // Static endpoints with no declared issuer: a present `iss` cannot be checked,
            // so reject it rather than silently ignoring it (S12).
            if let Some(iss) = params.iss.as_deref() {
                return Err(FlowFailure::invalid(
                    "iss",
                    format!(
                        "authorization response includes iss {iss}, but the plugin declares no issuer"
                    ),
                ));
            }
            return Ok(());
        };
        if let Some(iss) = params.iss.as_deref() {
            if iss != expected {
                return Err(FlowFailure::invalid(
                    "iss",
                    format!(
                        "authorization response issuer mismatch: expected {expected}, got {iss}"
                    ),
                ));
            }
            return Ok(());
        }
        // No `iss` in the response: required only when metadata advertises it.
        let required = match discovery::fetch_as_metadata(&self.http, expected).await {
            Ok((resolved, _)) => resolved.iss_required,
            Err(_) => false,
        };
        if required {
            return Err(FlowFailure::invalid(
                "iss",
                "authorization response is missing the required `iss` parameter",
            ));
        }
        Ok(())
    }

    async fn finish_flow(
        &self,
        flow: &mut OauthFlowRow,
        params: &CallbackParams,
    ) -> Result<(), FlowFailure> {
        if let Err(failure) = self.validate_iss(flow, params).await {
            flow.status = "failed".to_string();
            flow.error = Some(sanitize_error(&failure.message));
            let _ = self.db.update_oauth_flow(flow);
            return Err(failure);
        }
        if let Some(error) = params.error.as_deref() {
            let message = params
                .error_description
                .clone()
                .unwrap_or_else(|| error.to_string());
            flow.status = "failed".to_string();
            flow.error = Some(sanitize_error(&message));
            let _ = self.db.update_oauth_flow(flow);
            return Err(FlowFailure::invalid(
                "denied",
                format!("authorization failed: {message}"),
            ));
        }
        let Some(code) = params.code.clone() else {
            flow.status = "failed".to_string();
            flow.error = Some("callback has no code".to_string());
            let _ = self.db.update_oauth_flow(flow);
            return Err(FlowFailure::invalid(
                "exchange_failed",
                "authorization response has no code",
            ));
        };
        let block = self.load_block(&flow.plugin_key).ok().flatten();
        let client_auth = block
            .as_ref()
            .map(|block| block.client_auth.as_str())
            .unwrap_or("none");
        let mut form = vec![
            (
                "grant_type".to_string(),
                FLOW_AUTHORIZATION_CODE.to_string(),
            ),
            ("code".to_string(), code),
            (
                "redirect_uri".to_string(),
                flow.redirect_uri.clone().unwrap_or_default(),
            ),
            ("client_id".to_string(), flow.client_id.clone()),
        ];
        if let Some(verifier) = flow.code_verifier.as_deref() {
            form.push(("code_verifier".to_string(), verifier.to_string()));
        }
        if let Some(resource) = flow.resource.as_deref().filter(|value| !value.is_empty()) {
            form.push(("resource".to_string(), resource.to_string()));
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            &flow.client_id,
            flow.client_secret.as_deref(),
            client_auth,
        );
        let now = now_ms();
        let outcome = crate::http::post_form(&self.http, &flow.token_endpoint, &form, &headers)
            .await
            .map_err(|error| {
                flow.status = "failed".to_string();
                flow.error = Some(sanitize_error(&error));
                let _ = self.db.update_oauth_flow(flow);
                FlowFailure::provider(error)
            })?;
        let mut response =
            serde_json::from_slice::<TokenResponse>(&outcome.body).unwrap_or_default();
        response.bound();
        if !(200..300).contains(&outcome.status)
            || response.error.is_some()
            || response.access_token.is_none()
        {
            let message = token_error_message(outcome.status, &response);
            flow.status = "failed".to_string();
            flow.error = Some(sanitize_error(&message));
            let _ = self.db.update_oauth_flow(flow);
            return Err(FlowFailure::provider(message));
        }
        let expires_at = grant_expires_at(
            now,
            response.expires_in,
            response.refresh_token.is_some() || flow.client_secret.is_some(),
        );
        let grant = OauthGrantRow {
            plugin_key: flow.plugin_key.clone(),
            name: flow.name.clone(),
            issuer: flow.issuer.clone(),
            token_endpoint: flow.token_endpoint.clone(),
            revocation_endpoint: flow.revocation_endpoint.clone(),
            registration_endpoint: block
                .as_ref()
                .and_then(|block| block.registration_endpoint.clone()),
            client_id: flow.client_id.clone(),
            client_secret: flow.client_secret.clone(),
            redirect_uri: flow.redirect_uri.clone().unwrap_or_default(),
            resource: flow.resource.clone(),
            scope: response.scope.clone().or_else(|| flow.scope.clone()),
            token_type: response
                .token_type
                .clone()
                .unwrap_or_else(|| "Bearer".to_string()),
            access_token: response.access_token.clone(),
            refresh_token: response.refresh_token.clone(),
            expires_at,
            status: "connected".to_string(),
            connected_at: now,
            updated_at: now,
            last_error: None,
        };
        self.db
            .upsert_oauth_grant(&grant)
            .map_err(|error| FlowFailure::provider(error.to_string()))?;
        flow.status = "connected".to_string();
        flow.error = None;
        let _ = self.db.update_oauth_flow(flow);
        Ok(())
    }

    /// `GET /oauth/callback`: renders the HTML outcome (200 success, 400 failure, 404
    /// unknown state). Never token material.
    pub async fn complete_callback(&self, query: &str) -> CallbackOutcome {
        let params = parse_callback(query);
        if let Some(key) = params.invalid_request.clone() {
            return CallbackOutcome {
                status: 400,
                html: html_page(
                    "Sign-in failed",
                    &format!("Duplicate `{key}` parameter in the authorization response."),
                ),
                plugin_key: None,
            };
        }
        let Some(state) = params.state.clone() else {
            return CallbackOutcome {
                status: 404,
                html: html_page(
                    "Sign-in not in progress",
                    "No authorization state was supplied.",
                ),
                plugin_key: None,
            };
        };
        let flow = match self.db.get_oauth_flow_by_state(&state) {
            Ok(Some(flow)) => flow,
            _ => {
                return CallbackOutcome {
                    status: 404,
                    html: html_page(
                        "Sign-in not in progress",
                        "This authorization state is unknown or was already used.",
                    ),
                    plugin_key: None,
                };
            }
        };
        let lock = self.lock_for(&flow.plugin_key, &flow.name);
        let _guard = lock.lock().await;
        let mut flow = match self.db.get_oauth_flow_by_state(&state) {
            Ok(Some(flow)) => flow,
            _ => {
                return CallbackOutcome {
                    status: 404,
                    html: html_page(
                        "Sign-in not in progress",
                        "This authorization state is unknown or was already used.",
                    ),
                    plugin_key: None,
                };
            }
        };
        if flow.status != "pending" {
            let message = if flow.status == "expired" {
                "This authorization request expired."
            } else {
                "This authorization request is no longer pending."
            };
            return CallbackOutcome {
                status: 400,
                html: html_page("Sign-in failed", message),
                plugin_key: None,
            };
        }
        if now_ms() > flow.expires_at {
            flow.status = "expired".to_string();
            flow.error = Some("expired".to_string());
            let _ = self.db.update_oauth_flow(&flow);
            return CallbackOutcome {
                status: 400,
                html: html_page("Sign-in failed", "This authorization request expired."),
                plugin_key: None,
            };
        }
        match self.finish_flow(&mut flow, &params).await {
            Ok(()) => CallbackOutcome {
                status: 200,
                html: html_page(
                    "Connected",
                    "Your account is connected — you can close this tab.",
                ),
                plugin_key: Some(flow.plugin_key.clone()),
            },
            Err(failure) => CallbackOutcome {
                status: 400,
                html: html_page("Sign-in failed", &failure.message),
                plugin_key: None,
            },
        }
    }

    /// `admin_plugin_oauth_complete` (op 38): paste-redirect completion.
    pub async fn complete_redirect_url(
        &self,
        plugin_key: &str,
        redirect_url: &str,
    ) -> Result<OauthStatus, RouterError> {
        let params = parse_callback(redirect_url);
        if let Some(key) = params.invalid_request.clone() {
            return Err(invalid(
                "invalid_request",
                format!("duplicate `{key}` parameter in the redirect URL"),
            ));
        }
        let Some(state) = params.state.clone() else {
            return Err(invalid("state", "redirect URL has no state parameter"));
        };
        let Some(initial) = self.db.get_oauth_flow_by_state(&state).map_err(internal)? else {
            return Err(invalid("state", "unknown authorization state"));
        };
        if initial.plugin_key != plugin_key {
            return Err(invalid(
                "state",
                "authorization state belongs to another plugin",
            ));
        }
        let lock = self.lock_for(&initial.plugin_key, &initial.name);
        let _guard = lock.lock().await;
        let Some(mut flow) = self.db.get_oauth_flow_by_state(&state).map_err(internal)? else {
            return Err(invalid("state", "unknown authorization state"));
        };
        if flow.plugin_key != plugin_key {
            return Err(invalid(
                "state",
                "authorization state belongs to another plugin",
            ));
        }
        if flow.status != "pending" {
            let reason = if flow.status == "expired" {
                "expired"
            } else {
                "state"
            };
            return Err(invalid(reason, "authorization flow is not pending"));
        }
        if now_ms() > flow.expires_at {
            flow.status = "expired".to_string();
            flow.error = Some("expired".to_string());
            let _ = self.db.update_oauth_flow(&flow);
            return Err(invalid("expired", "authorization flow expired"));
        }
        let result = self.finish_flow(&mut flow, &params).await;
        drop(_guard);
        match result {
            Ok(()) => self.status(plugin_key).await,
            Err(failure) if failure.provider => Err(upstream(
                "exchange_failed",
                format!("token exchange failed: {}", failure.message),
            )),
            Err(failure) => Err(invalid(failure.reason, failure.message)),
        }
    }

    /// `admin_plugin_oauth_disconnect` (op 39): best-effort RFC 7009 revocation, grant and
    /// pending flow deletion; idempotent `false` when nothing was connected.
    pub async fn disconnect(&self, plugin_key: &str) -> Result<bool, RouterError> {
        let block = self.load_block(plugin_key).ok().flatten();
        let mut names = self.setting_names(plugin_key)?;
        if let Some(block) = &block
            && !names.contains(&block.name)
        {
            names.push(block.name.clone());
        }
        let mut removed = false;
        for name in names {
            // D300: hold the per-(plugin, name) lock across read/revoke/delete and
            // re-read the grant under it so an in-flight refresh/finish_flow cannot
            // re-upsert a grant after disconnect.
            let lock = self.lock_for(plugin_key, &name);
            let _guard = lock.lock().await;
            let Some(grant) = self
                .db
                .get_oauth_grant(plugin_key, &name)
                .map_err(internal)?
            else {
                continue;
            };
            removed = true;
            if let Some(endpoint) = grant.revocation_endpoint.as_deref() {
                let token = grant
                    .refresh_token
                    .clone()
                    .or_else(|| grant.access_token.clone())
                    .unwrap_or_default();
                let mut form = vec![
                    ("token".to_string(), token),
                    ("client_id".to_string(), grant.client_id.clone()),
                    ("token_type_hint".to_string(), "refresh_token".to_string()),
                ];
                let client_auth = block
                    .as_ref()
                    .map(|block| block.client_auth.as_str())
                    .unwrap_or("none");
                let mut headers: Vec<(String, String)> = Vec::new();
                apply_client_auth(
                    &mut form,
                    &mut headers,
                    &grant.client_id,
                    grant.client_secret.as_deref(),
                    client_auth,
                );
                if let Err(error) =
                    crate::http::post_form(&self.http, endpoint, &form, &headers).await
                {
                    tracing::info!(error = %error, "oauth revocation request failed (best effort)");
                }
            }
            self.db
                .delete_oauth_grant_named(plugin_key, &name)
                .map_err(internal)?;
            if let Some(mut flow) = self
                .db
                .latest_oauth_flow(plugin_key, &name)
                .map_err(internal)?
                && flow.status == "pending"
            {
                flow.status = "disconnected".to_string();
                flow.error = None;
                let _ = self.db.update_oauth_flow(&flow);
            }
            let _ = self.db.delete_oauth_flows_except_latest(plugin_key, &name);
        }
        Ok(removed)
    }

    /// `admin_plugin_oauth_cancel` (op 40, D336): cancels every pending flow for the
    /// plugin without touching an existing grant; idempotent `false` when none is pending.
    pub async fn cancel(&self, plugin_key: &str) -> Result<bool, RouterError> {
        let block = self.load_block(plugin_key).ok().flatten();
        let mut names = self.setting_names(plugin_key)?;
        if let Some(block) = &block
            && !names.contains(&block.name)
        {
            names.push(block.name.clone());
        }
        let mut cancelled = false;
        for name in names {
            let lock = self.lock_for(plugin_key, &name);
            let _guard = lock.lock().await;
            let pending = self
                .db
                .latest_oauth_flow(plugin_key, &name)
                .map_err(internal)?
                .filter(|flow| flow.status == "pending");
            if let Some(mut flow) = pending {
                flow.status = "cancelled".to_string();
                flow.error = None;
                self.db.update_oauth_flow(&flow).map_err(internal)?;
                cancelled = true;
            }
        }
        Ok(cancelled)
    }

    /// Prunes flow rows older than 1 h (boot and every start).
    pub fn startup_prune(&self) {
        let _ = self.db.prune_oauth_flows(now_ms() - FLOW_PRUNE_MS);
    }

    async fn refresh_grant(&self, plugin_key: &str, name: &str) -> Option<String> {
        let lock = self.lock_for(plugin_key, name);
        let _guard = lock.lock().await;
        let grant = self.db.get_oauth_grant(plugin_key, name).ok().flatten()?;
        let block = self.load_block(plugin_key).ok().flatten();
        self.refresh_grant_locked(&grant, block.as_ref()).await
    }

    /// Refreshes `grant` while the caller holds the per-`(plugin, name)` lock: rotates
    /// tokens on success, marks `needs_reauth` on invalid_grant/invalid_client/401, and
    /// persists a sanitized `last_error` on a transient failure (D300).
    async fn refresh_grant_locked(
        &self,
        grant: &OauthGrantRow,
        block: Option<&OauthBlock>,
    ) -> Option<String> {
        if grant.status != "connected" {
            return None;
        }
        let now = now_ms();
        if let Some(token) = grant.access_token.as_deref()
            && grant
                .expires_at
                .is_none_or(|expires_at| expires_at.saturating_sub(now) > self.refresh_skew_ms())
        {
            return Some(token.to_string());
        }
        let client_auth = block
            .map(|block| block.client_auth.as_str())
            .unwrap_or("none");
        let outcome = if let Some(refresh_token) = grant.refresh_token.clone() {
            self.token_request(
                &grant.token_endpoint,
                &[
                    ("grant_type".to_string(), "refresh_token".to_string()),
                    ("refresh_token".to_string(), refresh_token),
                    ("client_id".to_string(), grant.client_id.clone()),
                ],
                grant.resource.as_deref(),
                &grant.client_id,
                grant.client_secret.as_deref(),
                client_auth,
            )
            .await
        } else if grant.client_secret.is_some() {
            self.token_request(
                &grant.token_endpoint,
                &[
                    (
                        "grant_type".to_string(),
                        FLOW_CLIENT_CREDENTIALS.to_string(),
                    ),
                    ("scope".to_string(), grant.scope.clone().unwrap_or_default()),
                ],
                grant.resource.as_deref(),
                &grant.client_id,
                grant.client_secret.as_deref(),
                if client_auth == "none" {
                    "client_secret_post"
                } else {
                    client_auth
                },
            )
            .await
        } else {
            self.mark_needs_reauth(grant, "no refresh token available")
                .ok()?;
            return None;
        };
        let (status, response) = match outcome {
            Ok(pair) => pair,
            Err(error) => {
                // D300: transient (network) failure persists a sanitized last_error and
                // keeps the grant for the next refresh attempt.
                self.record_refresh_error(grant, &format!("token refresh failed: {error}"));
                return grant
                    .access_token
                    .clone()
                    .filter(|_| grant.expires_at.is_none_or(|expires_at| expires_at > now));
            }
        };
        if (200..300).contains(&status)
            && response.error.is_none()
            && response.access_token.is_some()
        {
            let now = now_ms();
            let mut updated = grant.clone();
            updated.access_token = response.access_token.clone();
            if let Some(refresh_token) = response.refresh_token.clone() {
                updated.refresh_token = Some(refresh_token);
            }
            updated.expires_at = grant_expires_at(now, response.expires_in, true);
            if let Some(scope) = response.scope.clone() {
                updated.scope = Some(scope);
            }
            if let Some(token_type) = response.token_type.clone() {
                updated.token_type = token_type;
            }
            updated.updated_at = now;
            updated.last_error = None;
            if self.db.upsert_oauth_grant(&updated).is_err() {
                return None;
            }
            return updated.access_token;
        }
        if status == 401
            || matches!(
                response.error.as_deref(),
                Some("invalid_grant" | "invalid_client" | "invalid_token")
            )
            || status == 400 && response.error.is_none()
        {
            let message = token_error_message(status, &response);
            let _ = self.mark_needs_reauth(grant, &message);
            return None;
        }
        // Transient (5xx / invalid_response): persist the error, keep the grant; return
        // the existing token only when it is still unexpired.
        let message = token_error_message(status, &response);
        self.record_refresh_error(grant, &message);
        grant
            .access_token
            .clone()
            .filter(|_| grant.expires_at.is_none_or(|expires_at| expires_at > now))
    }

    /// Persists a sanitized `last_error` on the grant without changing its status (D300).
    fn record_refresh_error(&self, grant: &OauthGrantRow, message: &str) {
        let mut updated = grant.clone();
        updated.last_error = Some(sanitize_error(message));
        updated.updated_at = now_ms();
        let _ = self.db.upsert_oauth_grant(&updated);
    }

    fn mark_needs_reauth(
        &self,
        grant: &OauthGrantRow,
        message: &str,
    ) -> Result<(), atomic_router_store::StoreError> {
        let mut updated = grant.clone();
        updated.status = "needs_reauth".to_string();
        updated.last_error = Some(sanitize_error(message));
        updated.updated_at = now_ms();
        self.db.upsert_oauth_grant(&updated)
    }
}

fn connected_status(grant: &OauthGrantRow) -> OauthStatus {
    OauthStatus {
        configured: true,
        connected: true,
        status: "connected".to_string(),
        scope: grant.scope.clone(),
        token_type: Some(grant.token_type.clone()),
        expires_at: grant.expires_at,
        connected_at: Some(grant.connected_at),
        issuer: grant.issuer.clone(),
        client_id: Some(grant.client_id.clone()),
        redirect_uri: Some(grant.redirect_uri.clone()),
        last_error: grant.last_error.clone(),
        flow: None,
    }
}

fn needs_reauth_status(grant: &OauthGrantRow) -> OauthStatus {
    OauthStatus {
        configured: true,
        connected: false,
        status: "needs_reauth".to_string(),
        scope: grant.scope.clone(),
        token_type: None,
        expires_at: grant.expires_at,
        connected_at: Some(grant.connected_at),
        issuer: grant.issuer.clone(),
        client_id: Some(grant.client_id.clone()),
        redirect_uri: Some(grant.redirect_uri.clone()),
        last_error: grant.last_error.clone(),
        flow: None,
    }
}

/// A connected grant whose access token is expired and could not be refreshed: not
/// `connected`, surfaced with `expired` and `last_error` (D300).
fn expired_grant_status(grant: &OauthGrantRow) -> OauthStatus {
    OauthStatus {
        configured: true,
        connected: false,
        status: "expired".to_string(),
        scope: grant.scope.clone(),
        token_type: Some(grant.token_type.clone()),
        expires_at: grant.expires_at,
        connected_at: Some(grant.connected_at),
        issuer: grant.issuer.clone(),
        client_id: Some(grant.client_id.clone()),
        redirect_uri: Some(grant.redirect_uri.clone()),
        last_error: grant.last_error.clone(),
        flow: None,
    }
}

fn token_error_message(status: u16, response: &TokenResponse) -> String {
    let error = response.error.as_deref().unwrap_or("token_request_failed");
    match response.error_description.as_deref() {
        Some(description) if !description.is_empty() => {
            let description = sanitize_error(description);
            format!("token endpoint error ({status}): {error}: {description}")
        }
        _ => format!("token endpoint error ({status}): {error}"),
    }
}

fn flow_info(flow: &OauthFlowRow) -> OauthFlowInfo {
    let device = flow.flow == FLOW_DEVICE_CODE;
    OauthFlowInfo {
        flow_id: flow.flow_id.clone(),
        flow: flow.flow.clone(),
        authorization_url: if device {
            None
        } else {
            flow.authorization_url.clone()
        },
        user_code: flow.user_code.clone(),
        verification_uri: flow.verification_uri.clone(),
        verification_uri_complete: if device {
            flow.authorization_url.clone()
        } else {
            None
        },
        expires_at: flow.expires_at,
        interval_s: flow.interval_s,
    }
}

impl OauthTokens for OauthManager {
    fn resolve<'a>(
        &'a self,
        plugin_key: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = BTreeMap<String, String>> + Send + 'a>>
    {
        Box::pin(async move {
            let mut tokens = BTreeMap::new();
            let Ok(names) = self.setting_names(plugin_key) else {
                return tokens;
            };
            for name in names {
                let grant = self.db.get_oauth_grant(plugin_key, &name).ok().flatten();
                let Some(grant) = grant else { continue };
                if grant.status != "connected" {
                    continue;
                }
                let now = now_ms();
                if let Some(token) = grant.access_token.as_deref()
                    && grant.expires_at.is_none_or(|expires_at| {
                        expires_at.saturating_sub(now) > self.refresh_skew_ms()
                    })
                {
                    tokens.insert(name, token.to_string());
                    continue;
                }
                if let Some(token) = self.refresh_grant(plugin_key, &name).await {
                    tokens.insert(name, token);
                }
            }
            tokens
        })
    }
}

/// Used by tests and callers that need the JSON view of a status.
pub fn status_json(status: &OauthStatus) -> Value {
    serde_json::to_value(status).unwrap_or(Value::Null)
}
