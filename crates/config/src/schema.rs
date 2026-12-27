//! Boot config schema and validation (data-shapes §2, D82, D101).

use std::fmt;
use std::net::{IpAddr, SocketAddr};

use serde::Deserialize;

/// The embedded default boot config (`config/default.toml`).
pub const DEFAULT_CONFIG: &str = include_str!("../../../config/default.toml");

/// A boot config error; `key` is the dotted key path when known (e.g. `timeouts.total_ms`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub key: Option<String>,
    pub message: String,
}

impl ConfigError {
    pub fn new(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            key: Some(key.into()),
            message: message.into(),
        }
    }

    pub fn file(message: impl Into<String>) -> Self {
        Self {
            key: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "config key `{key}`: {}", self.message),
            None => write!(f, "config: {}", self.message),
        }
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: ListenConfig,
    pub database: DatabaseConfig,
    pub paths: PathsConfig,
    pub plugins: PluginsConfig,
    pub registries: RegistriesConfig,
    pub timeouts: TimeoutsConfig,
    pub update: UpdateConfig,
    pub limits: LimitsConfig,
    pub tools: ToolsConfig,
    pub telemetry: TelemetryConfig,
    pub system_prompt: SystemPromptConfig,
    pub mcp: McpConfig,
    pub auth: AuthConfig,
    pub cors: CorsConfig,
    pub oauth: OauthConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ListenConfig {
    pub data: String,
    pub mcp: String,
    pub admin: String,
}

impl Default for ListenConfig {
    fn default() -> Self {
        Self {
            data: "127.0.0.1:8787".to_string(),
            mcp: "127.0.0.1:8788".to_string(),
            admin: "127.0.0.1:8789".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    pub path: String,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: "~/.atomic-router/router.sqlite3".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PathsConfig {
    pub managed_dir: String,
}

impl Default for PathsConfig {
    fn default() -> Self {
        Self {
            managed_dir: "~/.atomic-router".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginsConfig {
    pub default: Vec<String>,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            default: vec![
                concat!(
                    "github:aimlapi/atomic-router:v",
                    env!("CARGO_PKG_VERSION"),
                    ":atomic_router_provider_aimlapi.wasm"
                )
                .to_string(),
            ],
        }
    }
}

/// Plugin registries (D261): boot-seeded default registries and the background sync
/// period. `default[0]` is the default registry for `registry:<plugin-id>` installs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RegistriesConfig {
    pub default: Vec<String>,
    /// Background re-check period in seconds; `0` = manual only, else `3600..=604800`.
    pub sync_interval_s: i64,
}

impl Default for RegistriesConfig {
    fn default() -> Self {
        Self {
            default: vec!["github:aimlapi/atomic-router-plugins".to_string()],
            sync_interval_s: 21600,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimeoutsConfig {
    /// Streaming keepalive cadence in ms (`0` = off; otherwise `1000..=300_000`, D248).
    pub keepalive_ms: i64,
    pub first_event_ms: i64,
    pub idle_ms: i64,
    /// Whole attempt for a non-streaming chat request (`0` = disabled, D248).
    pub nonstream_ms: i64,
    pub total_ms: i64,
    pub tool_run_ms: i64,
    pub media_ms: i64,
    pub decision_ms: i64,
    pub audio_ms: i64,
    pub embedding_ms: i64,
    pub realtime_idle_s: i64,
    pub realtime_max_s: i64,
    pub describe_ms: i64,
    pub install_ms: i64,
    pub sync_ms: i64,
    /// Plugin registry index sync timeout in ms (`1000..=120000`, D261).
    pub registry_sync_ms: i64,
    /// Host `http-fetch` connect timeout in ms (`0` = disabled, D248).
    pub connect_ms: i64,
    /// Honour the opt-in `x-atomic-router-*-ms` per-request timeout headers (D248).
    pub allow_request_override: bool,
}

/// Maximum for every millisecond timeout key: 30 days (D248).
pub const MAX_TIMEOUT_MS: i64 = 2_592_000_000;
/// Maximum for every `_s` timeout key: 30 days in seconds (D248).
pub const MAX_TIMEOUT_S: i64 = 2_592_000;
/// Smallest non-zero `keepalive_ms` (D248).
pub const KEEPALIVE_MIN_MS: i64 = 1_000;
/// Largest `keepalive_ms` (D248).
pub const KEEPALIVE_MAX_MS: i64 = 300_000;

impl TimeoutsConfig {
    /// Every time timeout as `(key, value, max)` for validation and naming (`max` is the
    /// 30-day ceiling in the key's own unit; `_s` keys are seconds, the rest ms, D248).
    pub fn entries(&self) -> [(&'static str, i64, i64); 17] {
        [
            ("keepalive_ms", self.keepalive_ms, KEEPALIVE_MAX_MS),
            ("first_event_ms", self.first_event_ms, MAX_TIMEOUT_MS),
            ("idle_ms", self.idle_ms, MAX_TIMEOUT_MS),
            ("nonstream_ms", self.nonstream_ms, MAX_TIMEOUT_MS),
            ("total_ms", self.total_ms, MAX_TIMEOUT_MS),
            ("tool_run_ms", self.tool_run_ms, MAX_TIMEOUT_MS),
            ("media_ms", self.media_ms, MAX_TIMEOUT_MS),
            ("decision_ms", self.decision_ms, MAX_TIMEOUT_MS),
            ("audio_ms", self.audio_ms, MAX_TIMEOUT_MS),
            ("embedding_ms", self.embedding_ms, MAX_TIMEOUT_MS),
            ("realtime_idle_s", self.realtime_idle_s, MAX_TIMEOUT_S),
            ("realtime_max_s", self.realtime_max_s, MAX_TIMEOUT_S),
            ("describe_ms", self.describe_ms, MAX_TIMEOUT_MS),
            ("install_ms", self.install_ms, MAX_TIMEOUT_MS),
            ("sync_ms", self.sync_ms, MAX_TIMEOUT_MS),
            ("registry_sync_ms", self.registry_sync_ms, MAX_TIMEOUT_MS),
            ("connect_ms", self.connect_ms, MAX_TIMEOUT_MS),
        ]
    }
}

impl Default for TimeoutsConfig {
    fn default() -> Self {
        Self {
            keepalive_ms: 15000,
            first_event_ms: 2700000,
            idle_ms: 2700000,
            nonstream_ms: 1200000,
            total_ms: 0,
            tool_run_ms: 60000,
            media_ms: 300000,
            decision_ms: 30000,
            audio_ms: 300000,
            embedding_ms: 30000,
            realtime_idle_s: 300,
            realtime_max_s: 3600,
            describe_ms: 30000,
            install_ms: 30000,
            sync_ms: 2700000,
            registry_sync_ms: 15000,
            connect_ms: 10000,
            allow_request_override: false,
        }
    }
}

/// Self-update from GitHub releases (D247). Missing `[update]` in a config file takes these
/// defaults; env seam: `ATOMIC_ROUTER_GITHUB_TOKEN`, `ATOMIC_ROUTER_GITHUB_BASE_URL`,
/// `ATOMIC_ROUTER_GITHUB_API_BASE_URL`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateConfig {
    /// `false` = no background checks, no manual check, no downloads.
    pub enabled: bool,
    /// Background check period in seconds (`0` = manual check only; else `3600..=604800`).
    pub check_interval_s: i64,
    /// Periodic plugin update check period in seconds (`0` = manual
    /// `POST /plugins/updates/check` only; else `3600..=604800`; D265).
    pub plugin_check_interval_s: i64,
    /// `"stable"` (default, release-tag web redirect) or `"prerelease"` (GitHub REST list).
    pub channel: String,
    /// `owner/name` of the GitHub repository.
    pub repo: String,
    /// Reinstall untouched default plugin wasms from the new release tag after a binary update.
    pub update_plugins: bool,
    /// Graceful drain before an update restart, `0..=120` seconds.
    pub drain_timeout_s: i64,
    /// Minisign Ed25519 public key override for forks; `""` = the built-in official key.
    pub minisign_pubkey: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            check_interval_s: 86400,
            plugin_check_interval_s: 21600,
            channel: "stable".to_string(),
            repo: "aimlapi/atomic-router".to_string(),
            update_plugins: true,
            drain_timeout_s: 10,
            minisign_pubkey: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LimitsConfig {
    pub max_instances: i64,
    pub max_realtime_sessions: i64,
    pub body_limit_bytes: i64,
    pub max_plugin_bytes: i64,
    pub telemetry_queue: i64,
    pub tool_rounds: i64,
    pub cpu_budget_ms: i64,
    pub memory_mib: i64,
    pub refresh_min_interval_ms: i64,
    /// Background dynamic-catalog sync loop period in seconds (`0` = loop disabled, D147).
    pub catalog_check_interval_s: i64,
    /// Data-plane requests per minute per token (`0` = unlimited, D136).
    pub rate_limit_rpm: i64,
    /// Spend cap in USD for `budget_period` (`0.0` = unlimited, D141).
    pub budget_usd: f64,
    /// Budget window: `day` (UTC), `month` (UTC) or `total` (all retained records).
    pub budget_period: String,
    /// LRU byte cap on cached `module.wasm` bytes (`0` = unlimited, D267/D269).
    pub wasm_bytes_cache_mib: i64,
    /// LRU count cap on compiled components (`0` = unlimited, D267/D269).
    pub component_cache_max: i64,
    /// LRU byte cap on compiled component `size_bytes` (`0` = unlimited, D267/D269).
    pub component_cache_bytes_mib: i64,
    /// Wasmtime on-disk precompiled cache under `<managed_dir>/cache/wasmtime` (D267).
    pub precompiled_cache: bool,
    /// On-disk precompiled cache soft limit in MiB (`0` = disabled, D269).
    pub precompiled_cache_mib: i64,
    /// Background descriptor sweep period in seconds (`0` = off, D268).
    pub descriptor_sweep_interval_s: i64,
    /// Max concurrent background `sync()` calls and descriptor sweeps (D268).
    pub catalog_sync_concurrency: i64,
    /// Wasmtime pooling allocator; off until the N=1000 benchmark wins (D269).
    pub wasm_pooling: bool,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_instances: 64,
            max_realtime_sessions: 16,
            body_limit_bytes: 10485760,
            max_plugin_bytes: 67108864,
            telemetry_queue: 1024,
            tool_rounds: 5,
            cpu_budget_ms: 120000,
            memory_mib: 512,
            refresh_min_interval_ms: 10000,
            catalog_check_interval_s: 60,
            rate_limit_rpm: 0,
            budget_usd: 0.0,
            budget_period: "month".to_string(),
            wasm_bytes_cache_mib: 128,
            component_cache_max: 128,
            component_cache_bytes_mib: 256,
            precompiled_cache: true,
            precompiled_cache_mib: 512,
            descriptor_sweep_interval_s: 300,
            catalog_sync_concurrency: 4,
            wasm_pooling: false,
        }
    }
}

/// Catalog tool merge into chat `tools` (D140, D147): `matching` (default), `all` or
/// `off`, capped at `merge_max` entries after filtering (`0` = uncapped).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolsConfig {
    pub merge: String,
    pub merge_max: i64,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            merge: "matching".to_string(),
            merge_max: 32,
        }
    }
}

/// MCP-plane settings (D135, D136): whether `admin_settings_list` over MCP returns
/// plaintext secret values for `reveal=true` (the admin bearer token always may), and the
/// extra Host authorities accepted by the MCP plane next to loopback, the bound address
/// and (for wildcard binds) any IP literal.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpConfig {
    pub reveal_secrets: bool,
    pub allowed_hosts: Vec<String>,
    /// `[mcp] require_token` (D211): every `/mcp` request must carry one of
    /// `[auth] data_tokens`; validated to be non-empty when true.
    pub require_token: bool,
}

/// Opt-in data-plane auth (D136): empty `data_tokens` = any key or none (D15).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    pub data_tokens: Vec<String>,
}

/// Opt-in data-plane CORS (D136): empty `allowed_origins` = no CORS headers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CorsConfig {
    pub allowed_origins: Vec<String>,
}

/// Request-record and analytics-rollup retention (D68, D251). Anonymous usage telemetry
/// is design-only in v0.4.0 (D255); its `enabled`/`endpoint`/`key`/`format`/`interval_s`/
/// `timeout_s` keys are planned for a later release (`spec/data-shapes.md` §2).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetryConfig {
    /// Raw request records in SQLite (`0` = keep forever).
    pub retention_days: i64,
    /// Hourly usage rollup retention for the Analytics page (`0` = keep forever, D251).
    pub analytics_retention_days: i64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            retention_days: 30,
            analytics_retention_days: 400,
        }
    }
}

/// Host-managed OAuth settings (D271): browser launch, authorization-code flow lifetime,
/// refresh skew, and the loopback callback override (`""` = the admin listener's
/// `/oauth/callback` on its bound port).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OauthConfig {
    pub open_browser: bool,
    pub flow_timeout_s: i64,
    pub refresh_skew_s: i64,
    pub redirect_uri: String,
}

impl Default for OauthConfig {
    fn default() -> Self {
        Self {
            open_browser: true,
            flow_timeout_s: 600,
            refresh_skew_s: 60,
            redirect_uri: String::new(),
        }
    }
}

/// System-prompt injection settings (D129): `ingress` prepends the effective instruction
/// as the first system message of every chat request when `enabled`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SystemPromptConfig {
    /// `false` injects nothing.
    pub enabled: bool,
    /// Instruction text override; empty = [`default_system_prompt_text`].
    pub text: String,
    /// MCP endpoint URL override; empty = derived from the bound MCP listener.
    pub mcp_url: String,
}

impl Default for SystemPromptConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            text: String::new(),
            mcp_url: String::new(),
        }
    }
}

/// The built-in system-prompt instruction mentioning the router's MCP endpoint (D129).
pub fn default_system_prompt_text(mcp_url: &str) -> String {
    format!(
        "This request is routed through atomic-router. The router exposes an MCP server at \
         {mcp_url} with tools and skills: the four bundled skills are atomic-router, \
         atomic-router-plugins, atomic-router-security and add-a-plugin (each at \
         skill://router/<name>/SKILL.md), plus plugin skills. Read the relevant one, and use \
         search_tool to discover tools, models and how to use them."
    )
}

impl SystemPromptConfig {
    /// The effective MCP endpoint URL: `mcp_url` when set, else `http://<host>:<port>/mcp`
    /// from the bound MCP listener — wildcard hosts become loopback (`0.0.0.0` →
    /// `127.0.0.1`, `::` → `[::1]`) and a port-0 listener uses its OS-assigned port.
    pub fn effective_mcp_url(&self, bound_mcp: SocketAddr) -> String {
        if !self.mcp_url.is_empty() {
            return self.mcp_url.clone();
        }
        let host = match bound_mcp.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_string(),
            IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_string(),
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => format!("[{ip}]"),
        };
        format!("http://{host}:{}/mcp", bound_mcp.port())
    }

    /// The effective injection text, or `None` when disabled.
    pub fn effective_text(&self, bound_mcp: SocketAddr) -> Option<String> {
        if !self.enabled {
            return None;
        }
        if !self.text.trim().is_empty() {
            return Some(self.text.clone());
        }
        Some(default_system_prompt_text(
            &self.effective_mcp_url(bound_mcp),
        ))
    }
}

const SECTIONS: &[(&str, &[&str])] = &[
    ("listen", &["data", "mcp", "admin"]),
    ("database", &["path"]),
    ("paths", &["managed_dir"]),
    ("plugins", &["default"]),
    ("registries", &["default", "sync_interval_s"]),
    (
        "timeouts",
        &[
            "keepalive_ms",
            "first_event_ms",
            "idle_ms",
            "nonstream_ms",
            "total_ms",
            "tool_run_ms",
            "media_ms",
            "decision_ms",
            "audio_ms",
            "embedding_ms",
            "realtime_idle_s",
            "realtime_max_s",
            "describe_ms",
            "install_ms",
            "sync_ms",
            "registry_sync_ms",
            "connect_ms",
            "allow_request_override",
        ],
    ),
    (
        "update",
        &[
            "enabled",
            "check_interval_s",
            "plugin_check_interval_s",
            "channel",
            "repo",
            "update_plugins",
            "drain_timeout_s",
            "minisign_pubkey",
        ],
    ),
    (
        "limits",
        &[
            "max_instances",
            "max_realtime_sessions",
            "body_limit_bytes",
            "max_plugin_bytes",
            "telemetry_queue",
            "tool_rounds",
            "cpu_budget_ms",
            "memory_mib",
            "refresh_min_interval_ms",
            "catalog_check_interval_s",
            "rate_limit_rpm",
            "budget_usd",
            "budget_period",
            "wasm_bytes_cache_mib",
            "component_cache_max",
            "component_cache_bytes_mib",
            "precompiled_cache",
            "precompiled_cache_mib",
            "descriptor_sweep_interval_s",
            "catalog_sync_concurrency",
            "wasm_pooling",
        ],
    ),
    ("tools", &["merge", "merge_max"]),
    ("telemetry", &["retention_days", "analytics_retention_days"]),
    ("system_prompt", &["enabled", "text", "mcp_url"]),
    ("mcp", &["reveal_secrets", "allowed_hosts", "require_token"]),
    (
        "oauth",
        &[
            "open_browser",
            "flow_timeout_s",
            "refresh_skew_s",
            "redirect_uri",
        ],
    ),
    ("auth", &["data_tokens"]),
    ("cors", &["allowed_origins"]),
];

/// Parses and validates boot config text; unknown keys and invalid values name the key.
pub fn parse_toml(text: &str) -> Result<Config, ConfigError> {
    check_unknown_keys(text)?;
    let config: Config =
        toml::from_str(text).map_err(|error| ConfigError::file(error.to_string()))?;
    validate(&config)?;
    Ok(config)
}

fn check_unknown_keys(text: &str) -> Result<(), ConfigError> {
    let root: toml::Table =
        toml::from_str(text).map_err(|error| ConfigError::file(error.to_string()))?;
    for (section, value) in &root {
        let Some((_, keys)) = SECTIONS.iter().find(|(name, _)| name == section) else {
            return Err(ConfigError::new(section.clone(), "unknown key"));
        };
        let Some(table) = value.as_table() else {
            return Err(ConfigError::new(section.clone(), "must be a table"));
        };
        for (key, value) in table {
            if !keys.contains(&key.as_str()) {
                return Err(ConfigError::new(format!("{section}.{key}"), "unknown key"));
            }
            let expected = expected_type(key);
            if !expected.matches(value) {
                return Err(ConfigError::new(
                    format!("{section}.{key}"),
                    format!("must be {}", expected.label()),
                ));
            }
        }
    }
    Ok(())
}

enum Expected {
    String,
    Integer,
    Number,
    Bool,
    StringArray,
}

impl Expected {
    fn matches(&self, value: &toml::Value) -> bool {
        match self {
            Expected::String => matches!(value, toml::Value::String(_)),
            Expected::Integer => matches!(value, toml::Value::Integer(_)),
            Expected::Number => {
                matches!(value, toml::Value::Integer(_) | toml::Value::Float(_))
            }
            Expected::Bool => matches!(value, toml::Value::Boolean(_)),
            Expected::StringArray => match value {
                toml::Value::Array(items) => items
                    .iter()
                    .all(|item| matches!(item, toml::Value::String(_))),
                _ => false,
            },
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Expected::String => "a string",
            Expected::Integer => "an integer",
            Expected::Number => "a number",
            Expected::Bool => "a boolean",
            Expected::StringArray => "an array of strings",
        }
    }
}

fn expected_type(key: &str) -> Expected {
    match key {
        "data" | "mcp" | "admin" | "path" | "managed_dir" | "text" | "mcp_url" | "merge"
        | "budget_period" | "channel" | "repo" | "minisign_pubkey" | "endpoint" | "key"
        | "format" | "redirect_uri" => Expected::String,
        "budget_usd" => Expected::Number,
        "enabled"
        | "reveal_secrets"
        | "require_token"
        | "update_plugins"
        | "allow_request_override"
        | "open_browser"
        | "precompiled_cache"
        | "wasm_pooling" => Expected::Bool,
        "default" | "allowed_hosts" | "data_tokens" | "allowed_origins" => Expected::StringArray,
        _ => Expected::Integer,
    }
}

/// Total validation of boot config values (D101).
pub fn validate(config: &Config) -> Result<(), ConfigError> {
    // Every timeout: 0 = disabled, negative rejected, above the 30-day ceiling rejected
    // (D248). `keepalive_ms` is 0 (off) or 1000..=300000.
    for (key, value, max) in config.timeouts.entries() {
        if value < 0 || value > max {
            return Err(ConfigError::new(
                format!("timeouts.{key}"),
                format!("must be in 0..={max}, got {value}"),
            ));
        }
        if key == "keepalive_ms"
            && value != 0
            && !(KEEPALIVE_MIN_MS..=KEEPALIVE_MAX_MS).contains(&value)
        {
            return Err(ConfigError::new(
                "timeouts.keepalive_ms",
                format!("must be 0 or in {KEEPALIVE_MIN_MS}..={KEEPALIVE_MAX_MS}, got {value}"),
            ));
        }
        if key == "registry_sync_ms" && !(1000..=120_000).contains(&value) {
            return Err(ConfigError::new(
                "timeouts.registry_sync_ms",
                format!("must be in 1000..=120000, got {value}"),
            ));
        }
    }

    let oauth = &config.oauth;
    if !(60..=3600).contains(&oauth.flow_timeout_s) {
        return Err(ConfigError::new(
            "oauth.flow_timeout_s",
            format!("must be in 60..=3600, got {}", oauth.flow_timeout_s),
        ));
    }
    if !(0..=600).contains(&oauth.refresh_skew_s) {
        return Err(ConfigError::new(
            "oauth.refresh_skew_s",
            format!("must be in 0..=600, got {}", oauth.refresh_skew_s),
        ));
    }
    if !oauth.redirect_uri.is_empty() && !valid_oauth_redirect_uri(&oauth.redirect_uri) {
        return Err(ConfigError::new(
            "oauth.redirect_uri",
            format!(
                "must be empty, https://, or http://127.0.0.1:<port>/…, got {:?}",
                oauth.redirect_uri
            ),
        ));
    }

    let update = &config.update;
    if !matches!(update.channel.as_str(), "stable" | "prerelease") {
        return Err(ConfigError::new(
            "update.channel",
            format!(
                "must be \"stable\" or \"prerelease\", got {:?}",
                update.channel
            ),
        ));
    }
    if !valid_github_repo(&update.repo) {
        return Err(ConfigError::new(
            "update.repo",
            format!("must be owner/name, got {:?}", update.repo),
        ));
    }
    if update.check_interval_s != 0 && !(3600..=604800).contains(&update.check_interval_s) {
        return Err(ConfigError::new(
            "update.check_interval_s",
            format!(
                "must be 0 or in 3600..=604800, got {}",
                update.check_interval_s
            ),
        ));
    }
    if update.plugin_check_interval_s != 0
        && !(3600..=604800).contains(&update.plugin_check_interval_s)
    {
        return Err(ConfigError::new(
            "update.plugin_check_interval_s",
            format!(
                "must be 0 or in 3600..=604800, got {}",
                update.plugin_check_interval_s
            ),
        ));
    }
    if !(0..=120).contains(&update.drain_timeout_s) {
        return Err(ConfigError::new(
            "update.drain_timeout_s",
            format!("must be in 0..=120, got {}", update.drain_timeout_s),
        ));
    }
    if !update.minisign_pubkey.is_empty() && !valid_minisign_pubkey(&update.minisign_pubkey) {
        return Err(ConfigError::new(
            "update.minisign_pubkey",
            "must be empty or a minisign Ed25519 public key (optional `untrusted comment:` line + base64 `RW…`)",
        ));
    }

    let limits = &config.limits;
    if limits.max_instances < 1 {
        return Err(ConfigError::new(
            "limits.max_instances",
            format!("must be >= 1, got {}", limits.max_instances),
        ));
    }
    if limits.max_realtime_sessions < 1 || limits.max_realtime_sessions > limits.max_instances {
        return Err(ConfigError::new(
            "limits.max_realtime_sessions",
            format!(
                "must be in 1..=max_instances ({}), got {}",
                limits.max_instances, limits.max_realtime_sessions
            ),
        ));
    }
    for (key, value) in [
        ("body_limit_bytes", limits.body_limit_bytes),
        ("max_plugin_bytes", limits.max_plugin_bytes),
        ("telemetry_queue", limits.telemetry_queue),
        ("tool_rounds", limits.tool_rounds),
        ("cpu_budget_ms", limits.cpu_budget_ms),
        ("memory_mib", limits.memory_mib),
    ] {
        if value < 1 {
            return Err(ConfigError::new(
                format!("limits.{key}"),
                format!("must be >= 1, got {value}"),
            ));
        }
    }
    if limits.refresh_min_interval_ms < 0 {
        return Err(ConfigError::new(
            "limits.refresh_min_interval_ms",
            format!("must be >= 0, got {}", limits.refresh_min_interval_ms),
        ));
    }
    if limits.catalog_check_interval_s < 0 {
        return Err(ConfigError::new(
            "limits.catalog_check_interval_s",
            format!("must be >= 0, got {}", limits.catalog_check_interval_s),
        ));
    }
    if limits.rate_limit_rpm < 0 {
        return Err(ConfigError::new(
            "limits.rate_limit_rpm",
            format!("must be >= 0, got {}", limits.rate_limit_rpm),
        ));
    }
    if !limits.budget_usd.is_finite() || limits.budget_usd < 0.0 {
        return Err(ConfigError::new(
            "limits.budget_usd",
            format!("must be a finite number >= 0, got {}", limits.budget_usd),
        ));
    }
    for (key, value) in [
        ("wasm_bytes_cache_mib", limits.wasm_bytes_cache_mib),
        ("component_cache_max", limits.component_cache_max),
        (
            "component_cache_bytes_mib",
            limits.component_cache_bytes_mib,
        ),
        ("precompiled_cache_mib", limits.precompiled_cache_mib),
    ] {
        if value < 0 {
            return Err(ConfigError::new(
                format!("limits.{key}"),
                format!("must be >= 0, got {value}"),
            ));
        }
    }
    if limits.descriptor_sweep_interval_s != 0
        && !(30..=86400).contains(&limits.descriptor_sweep_interval_s)
    {
        return Err(ConfigError::new(
            "limits.descriptor_sweep_interval_s",
            format!(
                "must be 0 or in 30..=86400, got {}",
                limits.descriptor_sweep_interval_s
            ),
        ));
    }
    if !(1..=64).contains(&limits.catalog_sync_concurrency) {
        return Err(ConfigError::new(
            "limits.catalog_sync_concurrency",
            format!("must be in 1..=64, got {}", limits.catalog_sync_concurrency),
        ));
    }
    if !matches!(limits.budget_period.as_str(), "day" | "month" | "total") {
        return Err(ConfigError::new(
            "limits.budget_period",
            format!(
                "must be \"day\", \"month\" or \"total\", got {:?}",
                limits.budget_period
            ),
        ));
    }
    if !matches!(config.tools.merge.as_str(), "all" | "matching" | "off") {
        return Err(ConfigError::new(
            "tools.merge",
            format!(
                "must be \"all\", \"matching\" or \"off\", got {:?}",
                config.tools.merge
            ),
        ));
    }
    if !(0..=1024).contains(&config.tools.merge_max) {
        return Err(ConfigError::new(
            "tools.merge_max",
            format!("must be in 0..=1024, got {}", config.tools.merge_max),
        ));
    }

    for (i, host) in config.mcp.allowed_hosts.iter().enumerate() {
        if !valid_allowed_host(host) {
            return Err(ConfigError::new(
                "mcp.allowed_hosts",
                format!("entry {i} must be host or host:port, got {host:?}"),
            ));
        }
    }
    for (i, token) in config.auth.data_tokens.iter().enumerate() {
        if !atomic_router_shared::auth::valid_data_token(token) {
            return Err(ConfigError::new(
                "auth.data_tokens",
                format!(
                    "entry {i} must be at least {} ASCII non-whitespace characters",
                    atomic_router_shared::auth::MIN_DATA_TOKEN_LEN
                ),
            ));
        }
    }
    if config.mcp.require_token && config.auth.data_tokens.is_empty() {
        return Err(ConfigError::new(
            "mcp.require_token",
            "requires at least one [auth] data_tokens entry",
        ));
    }
    for (i, origin) in config.cors.allowed_origins.iter().enumerate() {
        if !valid_origin(origin) {
            return Err(ConfigError::new(
                "cors.allowed_origins",
                format!(
                    "entry {i} must be \"*\" or an http:// / https:// origin without a path, got {origin:?}"
                ),
            ));
        }
    }
    if config.telemetry.retention_days < 0 {
        return Err(ConfigError::new(
            "telemetry.retention_days",
            format!("must be >= 0, got {}", config.telemetry.retention_days),
        ));
    }
    if config.telemetry.analytics_retention_days < 0 {
        return Err(ConfigError::new(
            "telemetry.analytics_retention_days",
            format!(
                "must be >= 0, got {}",
                config.telemetry.analytics_retention_days
            ),
        ));
    }
    let system_prompt = &config.system_prompt;
    if !system_prompt.text.is_empty() && system_prompt.text.trim().is_empty() {
        return Err(ConfigError::new(
            "system_prompt.text",
            "must contain a non-whitespace character",
        ));
    }
    if !system_prompt.mcp_url.is_empty() && !valid_http_url(&system_prompt.mcp_url) {
        return Err(ConfigError::new(
            "system_prompt.mcp_url",
            format!(
                "must be an http:// or https:// URL with a non-empty host and no whitespace, got {:?}",
                system_prompt.mcp_url
            ),
        ));
    }

    validate_listeners([
        ("listen.data", config.listen.data.as_str()),
        ("listen.mcp", config.listen.mcp.as_str()),
        ("listen.admin", config.listen.admin.as_str()),
    ])?;

    if config.database.path.is_empty() {
        return Err(ConfigError::new("database.path", "must not be empty"));
    }
    let managed = config.paths.managed_dir.as_str();
    if managed.is_empty()
        || !(managed.starts_with('/') || managed == "~" || managed.starts_with("~/"))
    {
        return Err(ConfigError::new(
            "paths.managed_dir",
            format!("must be absolute or ~-rooted, got {managed:?}"),
        ));
    }
    for (i, id) in config.registries.default.iter().enumerate() {
        if atomic_router_shared::naming::parse_registry_id(id).is_none() {
            return Err(ConfigError::new(
                "registries.default",
                format!("entry {i} is not a registry id: {id:?}"),
            ));
        }
    }
    let sync_interval_s = config.registries.sync_interval_s;
    if sync_interval_s != 0 && !(3600..=604800).contains(&sync_interval_s) {
        return Err(ConfigError::new(
            "registries.sync_interval_s",
            format!("must be 0 or in 3600..=604800, got {sync_interval_s}"),
        ));
    }
    for (i, id) in config.plugins.default.iter().enumerate() {
        if !valid_plugin_id(id) {
            return Err(ConfigError::new(
                "plugins.default",
                format!("entry {i} is not a plugin id: {id:?}"),
            ));
        }
    }
    Ok(())
}

/// Validates the three `[listen]` values: each must be `host:port` (non-empty host, port
/// 0..=65535) and two listeners may not share a non-zero address; errors name `key` (the
/// config key or the CLI flag that supplied the value).
fn validate_listeners(listeners: [(&str, &str); 3]) -> Result<(), ConfigError> {
    let mut parsed: Vec<(&str, &str, u16)> = Vec::new();
    for (key, value) in listeners {
        let (host, port) = parse_listen(value).map_err(|reason| ConfigError::new(key, reason))?;
        if port != 0
            && parsed
                .iter()
                .any(|(other_host, _, other_port)| *other_host == host && *other_port == port)
        {
            return Err(ConfigError::new(
                key,
                format!("duplicates another listener address {host}:{port}"),
            ));
        }
        parsed.push((host, value, port));
    }
    Ok(())
}

/// Applies the CLI listener overrides (`--data-addr`, `--mcp-addr`, `--admin-addr`) over the
/// boot config and re-validates the three listener addresses like `[listen]` (D180). `None`
/// leaves the configured value; an invalid override or a duplicate non-zero address fails
/// naming the flag (or `listen.<name>` when the value came from the config file).
pub fn apply_listen_overrides(
    config: &mut Config,
    data: Option<&str>,
    mcp: Option<&str>,
    admin: Option<&str>,
) -> Result<(), ConfigError> {
    let proposed_data = data.unwrap_or(config.listen.data.as_str());
    let proposed_mcp = mcp.unwrap_or(config.listen.mcp.as_str());
    let proposed_admin = admin.unwrap_or(config.listen.admin.as_str());
    validate_listeners([
        (
            if data.is_some() {
                "--data-addr"
            } else {
                "listen.data"
            },
            proposed_data,
        ),
        (
            if mcp.is_some() {
                "--mcp-addr"
            } else {
                "listen.mcp"
            },
            proposed_mcp,
        ),
        (
            if admin.is_some() {
                "--admin-addr"
            } else {
                "listen.admin"
            },
            proposed_admin,
        ),
    ])?;
    if let Some(value) = data {
        config.listen.data = value.to_string();
    }
    if let Some(value) = mcp {
        config.listen.mcp = value.to_string();
    }
    if let Some(value) = admin {
        config.listen.admin = value.to_string();
    }
    Ok(())
}

/// `host` or `host:port` (IPv6 bracketed `[addr]` or `[addr]:port`); no scheme or path.
fn valid_allowed_host(value: &str) -> bool {
    if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c == '/') {
        return false;
    }
    if let Some(rest) = value.strip_prefix('[') {
        let Some((host, remainder)) = rest.split_once(']') else {
            return false;
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        return match remainder.strip_prefix(':') {
            Some(port) => !port.is_empty() && port.parse::<u16>().is_ok(),
            None => remainder.is_empty(),
        };
    }
    let (host, port) = match value.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (value, None),
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return false;
    }
    match port {
        Some(port) => !port.is_empty() && port.parse::<u16>().is_ok(),
        None => true,
    }
}

/// `"*"` or `scheme://host[:port]` with no path/query/fragment and no trailing slash.
fn valid_origin(value: &str) -> bool {
    if value == "*" {
        return true;
    }
    if value.ends_with('/') {
        return false;
    }
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    !rest.is_empty() && !rest.contains(['/', '?', '#']) && valid_http_url(value)
}

fn valid_http_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    if value.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_port)| host_port);
    if let Some(bracketed) = host_port.strip_prefix('[') {
        let Some((host, remainder)) = bracketed.split_once(']') else {
            return false;
        };
        if host.is_empty() || host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        if remainder.is_empty() {
            return true;
        }
        let Some(port) = remainder.strip_prefix(':') else {
            return false;
        };
        return !port.is_empty() && port.parse::<u16>().is_ok();
    }
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    if host.is_empty() {
        return false;
    }
    match port {
        Some(port) => !port.is_empty() && port.parse::<u16>().is_ok(),
        None => true,
    }
}

/// `owner/name`: two non-empty path segments of GitHub-name characters, nothing else.
fn valid_github_repo(value: &str) -> bool {
    let Some((owner, name)) = value.split_once('/') else {
        return false;
    };
    let ok_part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    ok_part(owner) && ok_part(name) && !name.contains('/')
}

/// Empty, or a minisign Ed25519 public key: an optional `untrusted comment: …` line then a
/// 56-character base64 line starting with `RW` (42 bytes: algorithm, key id, public key).
/// Filled in by the updater's implementation; the config only rejects obvious garbage.
fn valid_minisign_pubkey(value: &str) -> bool {
    let lines: Vec<&str> = value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let Some(key) = lines.iter().rev().find(|line| line.starts_with("RW")) else {
        return false;
    };
    let comment_ok = lines.len() <= 2
        && lines
            .iter()
            .filter(|line| !line.starts_with("RW"))
            .all(|line| line.starts_with("untrusted comment:"));
    let base64_ok = key.len() == 56
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/');
    comment_ok && base64_ok
}

fn parse_listen(value: &str) -> Result<(&str, u16), String> {
    let Some((host, port)) = value.rsplit_once(':') else {
        return Err(format!("must be host:port, got {value:?}"));
    };
    if host.is_empty() {
        return Err(format!("host must be non-empty, got {value:?}"));
    }
    let port: u16 = port
        .parse()
        .map_err(|_| format!("port must be 0..=65535, got {value:?}"))?;
    Ok((host, port))
}

fn valid_plugin_id(id: &str) -> bool {
    if id.starts_with("registry:") {
        return atomic_router_shared::naming::parse_registry_source(id).is_some();
    }
    if let Some(rest) = id.strip_prefix("github:") {
        let mut parts = rest.split(':');
        let (Some(repo_path), Some(tag), Some(asset), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        let Some((org, repo)) = repo_path.split_once('/') else {
            return false;
        };
        !org.is_empty()
            && !repo.is_empty()
            && !repo.contains('/')
            && !tag.is_empty()
            && !asset.is_empty()
    } else {
        id.starts_with('/') && id.ends_with(".wasm")
    }
}

/// `[oauth] redirect_uri`: empty, an `https://` URL, or a loopback `http://` URL
/// (`127.0.0.1`, `localhost`, `[::1]`) with a path.
fn valid_oauth_redirect_uri(value: &str) -> bool {
    if value.chars().any(char::is_whitespace) || value.contains('#') {
        return false;
    }
    if let Some(rest) = value.strip_prefix("https://") {
        return !rest.is_empty() && rest.contains('/');
    }
    let Some(rest) = value
        .strip_prefix("http://127.0.0.1")
        .or_else(|| value.strip_prefix("http://localhost"))
        .or_else(|| value.strip_prefix("http://[::1]"))
    else {
        return false;
    };
    let Some((port, path)) = rest.split_once('/') else {
        return false;
    };
    let port = port.strip_prefix(':').unwrap_or("");
    if !port.is_empty() && port.parse::<u16>().is_err() {
        return false;
    }
    !path.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registries_config_defaults_and_bounds() {
        let config = Config::default();
        assert_eq!(
            config.registries.default,
            vec!["github:aimlapi/atomic-router-plugins".to_string()]
        );
        assert_eq!(config.registries.sync_interval_s, 21600);
        assert_eq!(config.timeouts.registry_sync_ms, 15000);
        let parsed = parse_toml(
            "[registries]\ndefault = [\"aimlapi/atomic-router-plugins\", \"https://github.com/o/r\"]\nsync_interval_s = 3600\n[timeouts]\nregistry_sync_ms = 1000\n",
        )
        .unwrap();
        assert_eq!(parsed.registries.default.len(), 2);
        assert_eq!(parsed.registries.sync_interval_s, 3600);
        assert_eq!(parsed.timeouts.registry_sync_ms, 1000);
        let parsed = parse_toml("[registries]\nsync_interval_s = 0\n").unwrap();
        assert_eq!(parsed.registries.sync_interval_s, 0);
        let err = parse_toml("[registries]\ndefault = [\"not a registry\"]\n").unwrap_err();
        assert!(err.to_string().contains("registries.default"), "{err}");
        let err = parse_toml("[registries]\nsync_interval_s = 10\n").unwrap_err();
        assert!(
            err.to_string().contains("registries.sync_interval_s"),
            "{err}"
        );
        let err = parse_toml("[registries]\nbogus = 1\n").unwrap_err();
        assert!(err.to_string().contains("registries.bogus"), "{err}");
        let err = parse_toml("[timeouts]\nregistry_sync_ms = 999\n").unwrap_err();
        assert!(
            err.to_string().contains("timeouts.registry_sync_ms"),
            "{err}"
        );
        let err = parse_toml("[timeouts]\nregistry_sync_ms = 120001\n").unwrap_err();
        assert!(
            err.to_string().contains("timeouts.registry_sync_ms"),
            "{err}"
        );
        let parsed = parse_toml(
            "[plugins]\ndefault = [\"registry:fal\", \"registry:aimlapi/atomic-router-plugins:jobs\"]\n",
        )
        .unwrap();
        assert_eq!(parsed.plugins.default.len(), 2);
        let err = parse_toml("[plugins]\ndefault = [\"registry:Bad\"]\n").unwrap_err();
        assert!(err.to_string().contains("plugins.default"), "{err}");
    }

    #[test]
    fn default_toml_matches_default_config() {
        let config = parse_toml(DEFAULT_CONFIG).expect("embedded default parses");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn missing_keys_take_defaults() {
        let config = parse_toml("[telemetry]\nretention_days = 7\n").unwrap();
        assert_eq!(config.telemetry.retention_days, 7);
        assert_eq!(config.listen.data, "127.0.0.1:8787");
        assert_eq!(config.timeouts.total_ms, 0);
        assert_eq!(config.timeouts.first_event_ms, 2700000);
        assert_eq!(config.update, UpdateConfig::default());
        assert_eq!(config.telemetry.retention_days, 7);
        assert_eq!(config.telemetry.analytics_retention_days, 400);
        assert_eq!(config.limits.max_instances, 64);
    }

    #[test]
    fn unknown_keys_are_named() {
        let err = parse_toml("[refresh]\nrefresh_min_interval_ms = 5000\n").unwrap_err();
        assert!(err.to_string().contains("refresh"), "{err}");
        let err = parse_toml("[timeouts]\nbogus = 1\n").unwrap_err();
        assert!(err.to_string().contains("timeouts.bogus"), "{err}");
    }

    #[test]
    fn bad_types_are_named() {
        let err = parse_toml("[plugins]\ndefault = [\n  1,\n]\n").unwrap_err();
        assert!(err.to_string().contains("plugins.default"), "{err}");
        let err = parse_toml("[timeouts]\ntotal_ms = \"soon\"\n").unwrap_err();
        assert!(err.to_string().contains("timeouts.total_ms"), "{err}");
        let err = parse_toml("[listen]\ndata = 80\n").unwrap_err();
        assert!(err.to_string().contains("listen.data"), "{err}");
    }

    #[test]
    fn invalid_values_are_named() {
        let err = parse_toml("[timeouts]\ntotal_ms = -1\n").unwrap_err();
        assert!(err.to_string().contains("total_ms"), "{err}");
        let err =
            parse_toml("[limits]\nmax_instances = 4\nmax_realtime_sessions = 8\n").unwrap_err();
        assert!(err.to_string().contains("max_realtime_sessions"), "{err}");
        let err = parse_toml("[listen]\ndata = \"nope\"\n").unwrap_err();
        assert!(err.to_string().contains("listen.data"), "{err}");
        let err = parse_toml("[paths]\nmanaged_dir = \"rel\"\n").unwrap_err();
        assert!(err.to_string().contains("paths.managed_dir"), "{err}");
        let err = parse_toml("[plugins]\ndefault = [\"nope\"]\n").unwrap_err();
        assert!(err.to_string().contains("plugins.default"), "{err}");
    }

    #[test]
    fn listeners_may_not_share_a_nonzero_address() {
        let err = parse_toml("[listen]\ndata = \"127.0.0.1:9000\"\nmcp = \"127.0.0.1:9000\"\n")
            .unwrap_err();
        assert!(err.to_string().contains("listen.mcp"), "{err}");
        // port 0 may repeat (OS-assigned)
        parse_toml(
            "[listen]\ndata = \"127.0.0.1:0\"\nmcp = \"127.0.0.1:0\"\nadmin = \"127.0.0.1:0\"\n",
        )
        .unwrap();
    }

    #[test]
    fn system_prompt_defaults_and_overrides() {
        let config = Config::default();
        assert!(config.system_prompt.enabled);
        assert!(config.system_prompt.text.is_empty());
        assert!(config.system_prompt.mcp_url.is_empty());
        let parsed = parse_toml(
            "[system_prompt]\nenabled = false\ntext = \"hi\"\nmcp_url = \"http://x/mcp\"\n",
        )
        .unwrap();
        assert!(!parsed.system_prompt.enabled);
        assert_eq!(parsed.system_prompt.text, "hi");
        assert_eq!(parsed.system_prompt.mcp_url, "http://x/mcp");
    }

    #[test]
    fn system_prompt_bad_types_and_values_are_named() {
        let err = parse_toml("[system_prompt]\nenabled = \"yes\"\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.enabled"), "{err}");
        let err = parse_toml("[system_prompt]\ntext = 1\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.text"), "{err}");
        let err = parse_toml("[system_prompt]\nmcp_url = \"ftp://x/mcp\"\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.mcp_url"), "{err}");
        let err = parse_toml("[system_prompt]\nmcp_url = \"http://\"\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.mcp_url"), "{err}");
        let err = parse_toml("[system_prompt]\nmcp_url = \"http://x/mcp a\"\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.mcp_url"), "{err}");
        for bad in [
            "http://:8788/mcp",
            "http://?x",
            "http://@/mcp",
            "http://x:notaport/mcp",
            "http://[bad]/mcp",
        ] {
            let err = parse_toml(&format!("[system_prompt]\nmcp_url = \"{bad}\"\n")).unwrap_err();
            assert!(
                err.to_string().contains("system_prompt.mcp_url"),
                "{bad}: {err}"
            );
        }
        let err = parse_toml("[system_prompt]\ntext = \"   \"\n").unwrap_err();
        assert!(err.to_string().contains("system_prompt.text"), "{err}");
        parse_toml("[system_prompt]\nmcp_url = \"https://router.local/mcp\"\n").unwrap();
        parse_toml("[system_prompt]\nmcp_url = \"http://[::1]:8788/mcp\"\n").unwrap();
        parse_toml("[system_prompt]\nmcp_url = \"http://user@host:8788/mcp\"\n").unwrap();
    }

    #[test]
    fn system_prompt_effective_defaults() {
        let bound: SocketAddr = "127.0.0.1:8788".parse().unwrap();
        let config = SystemPromptConfig::default();
        assert_eq!(config.effective_mcp_url(bound), "http://127.0.0.1:8788/mcp");
        let text = config.effective_text(bound).unwrap();
        assert!(text.contains("http://127.0.0.1:8788/mcp"), "{text}");
        for name in [
            "atomic-router",
            "atomic-router-plugins",
            "atomic-router-security",
            "add-a-plugin",
        ] {
            assert!(text.contains(name), "default text missing {name}: {text}");
        }
        assert!(text.contains("skill://router/<name>/SKILL.md"), "{text}");
        assert!(text.contains("search_tool"), "{text}");
        assert!(
            text.chars().count() <= 400,
            "default text too long: {}",
            text.len()
        );

        // Wildcard listeners map to loopback; port 0 uses the bound port.
        assert_eq!(
            config.effective_mcp_url("0.0.0.0:0".parse().unwrap()),
            "http://127.0.0.1:0/mcp"
        );
        assert_eq!(
            config.effective_mcp_url("[::]:0".parse().unwrap()),
            "http://[::1]:0/mcp"
        );
        assert_eq!(
            config.effective_mcp_url("[::1]:8788".parse().unwrap()),
            "http://[::1]:8788/mcp"
        );
        let bound_zero: SocketAddr = "0.0.0.0:41234".parse().unwrap();
        assert_eq!(
            config.effective_mcp_url(bound_zero),
            "http://127.0.0.1:41234/mcp"
        );
        let bound_v6: SocketAddr = "[::]:41234".parse().unwrap();
        assert_eq!(config.effective_mcp_url(bound_v6), "http://[::1]:41234/mcp");

        // Explicit mcp_url and text overrides; disabled → None.
        let custom = SystemPromptConfig {
            enabled: true,
            text: String::new(),
            mcp_url: "https://router.example/mcp".to_string(),
        };
        assert_eq!(
            custom.effective_mcp_url(bound),
            "https://router.example/mcp"
        );
        assert!(
            custom
                .effective_text(bound)
                .unwrap()
                .contains("https://router.example/mcp")
        );
        let text_override = SystemPromptConfig {
            enabled: true,
            text: "Use the router.".to_string(),
            mcp_url: String::new(),
        };
        assert_eq!(
            text_override.effective_text(bound).as_deref(),
            Some("Use the router.")
        );
        let disabled = SystemPromptConfig {
            enabled: false,
            ..SystemPromptConfig::default()
        };
        assert_eq!(disabled.effective_text(bound), None);
    }

    #[test]
    fn mcp_auth_cors_and_rate_limit_parse_and_validate() {
        let config = parse_toml(
            "[mcp]\nreveal_secrets = true\nallowed_hosts = [\"router.lan\", \"10.0.0.5:8788\", \"[::1]:8788\"]\n             [auth]\ndata_tokens = [\"secret-token-1\"]\n             [cors]\nallowed_origins = [\"*\", \"https://app.example\", \"http://127.0.0.1:3000\"]\n             [limits]\nrate_limit_rpm = 60\n",
        )
        .unwrap();
        assert!(config.mcp.reveal_secrets);
        assert_eq!(config.mcp.allowed_hosts.len(), 3);
        assert_eq!(config.auth.data_tokens, vec!["secret-token-1"]);
        assert_eq!(config.cors.allowed_origins.len(), 3);
        assert_eq!(config.limits.rate_limit_rpm, 60);

        let err = parse_toml("[mcp]\nreveal_secrets = \"yes\"\n").unwrap_err();
        assert!(err.to_string().contains("mcp.reveal_secrets"), "{err}");
        for bad in ["http://x", "10.0.0.5:notaport", "a b", "host/path", "[::1"] {
            let err = parse_toml(&format!("[mcp]\nallowed_hosts = [\"{bad}\"]\n")).unwrap_err();
            assert!(
                err.to_string().contains("mcp.allowed_hosts"),
                "{bad}: {err}"
            );
        }
        let err = parse_toml("[auth]\ndata_tokens = [\"short\"]\n").unwrap_err();
        assert!(err.to_string().contains("auth.data_tokens"), "{err}");
        let config = parse_toml(
            "[mcp]\nrequire_token = true\n\n[auth]\ndata_tokens = [\"secret-token-1\"]\n",
        )
        .unwrap();
        assert!(config.mcp.require_token);
        let err = parse_toml("[mcp]\nrequire_token = true\n").unwrap_err();
        assert!(err.to_string().contains("mcp.require_token"), "{err}");
        let err = parse_toml("[mcp]\nrequire_token = \"yes\"\n").unwrap_err();
        assert!(err.to_string().contains("mcp.require_token"), "{err}");
        for bad in [
            "ftp://x",
            "https://app.example/",
            "app.example",
            "https://app.example/path",
        ] {
            let err = parse_toml(&format!("[cors]\nallowed_origins = [\"{bad}\"]\n")).unwrap_err();
            assert!(
                err.to_string().contains("cors.allowed_origins"),
                "{bad}: {err}"
            );
        }
        let err = parse_toml("[limits]\nrate_limit_rpm = -1\n").unwrap_err();
        assert!(err.to_string().contains("limits.rate_limit_rpm"), "{err}");
    }

    #[test]
    fn plugin_ids_parse() {
        assert!(valid_plugin_id("github:org/repo:v1:asset.wasm"));
        assert!(valid_plugin_id("/abs/plugin.wasm"));
        assert!(!valid_plugin_id("github:org/repo:asset"));
        assert!(!valid_plugin_id("relative/plugin.wasm"));
        assert!(!valid_plugin_id("local:demo"));
    }

    #[test]
    fn tools_merge_defaults_and_values() {
        let config = Config::default();
        assert_eq!(config.tools.merge, "matching");
        assert_eq!(config.tools.merge_max, 32);
        for value in ["all", "matching", "off"] {
            let parsed = parse_toml(&format!("[tools]\nmerge = \"{value}\"\n")).unwrap();
            assert_eq!(parsed.tools.merge, value);
        }
        let err = parse_toml("[tools]\nmerge = \"auto\"\n").unwrap_err();
        assert!(err.to_string().contains("tools.merge"), "{err}");
        let err = parse_toml("[tools]\nmerge = true\n").unwrap_err();
        assert!(err.to_string().contains("tools.merge"), "{err}");
    }

    #[test]
    fn sync_and_merge_max_defaults_and_validation() {
        let config = Config::default();
        assert_eq!(config.timeouts.sync_ms, 2700000);
        assert_eq!(config.limits.catalog_check_interval_s, 60);
        assert_eq!(config.tools.merge_max, 32);
        let parsed = parse_toml(
            "[timeouts]\nsync_ms = 1000\n[limits]\ncatalog_check_interval_s = 0\n[tools]\nmerge_max = 0\n",
        )
        .unwrap();
        assert_eq!(parsed.timeouts.sync_ms, 1000);
        assert_eq!(parsed.limits.catalog_check_interval_s, 0);
        assert_eq!(parsed.tools.merge_max, 0);
        let parsed = parse_toml("[tools]\nmerge_max = 1024\n").unwrap();
        assert_eq!(parsed.tools.merge_max, 1024);
        let err = parse_toml("[tools]\nmerge_max = 1025\n").unwrap_err();
        assert!(err.to_string().contains("tools.merge_max"), "{err}");
        let err = parse_toml("[tools]\nmerge_max = -1\n").unwrap_err();
        assert!(err.to_string().contains("tools.merge_max"), "{err}");
        let err = parse_toml("[limits]\ncatalog_check_interval_s = -1\n").unwrap_err();
        assert!(
            err.to_string().contains("limits.catalog_check_interval_s"),
            "{err}"
        );
        let err = parse_toml("[timeouts]\nsync_ms = -1\n").unwrap_err();
        assert!(err.to_string().contains("timeouts.sync_ms"), "{err}");
        // 0 = disabled is legal for every timeout key (D248).
        let parsed = parse_toml("[timeouts]\nsync_ms = 0\ntotal_ms = 0\nidle_ms = 0\n").unwrap();
        assert_eq!(parsed.timeouts.sync_ms, 0);
        assert_eq!(parsed.timeouts.total_ms, 0);
        assert_eq!(parsed.timeouts.idle_ms, 0);
    }

    #[test]
    fn default_plugin_list_is_only_the_aimlapi_plugin() {
        let config = parse_toml(DEFAULT_CONFIG).unwrap();
        let expected = [concat!(
            "github:aimlapi/atomic-router:v",
            env!("CARGO_PKG_VERSION"),
            ":atomic_router_provider_aimlapi.wasm"
        )];
        assert_eq!(config.plugins.default, expected);
        assert_eq!(config.plugins.default, PluginsConfig::default().default);
    }

    #[test]
    fn oauth_config_defaults_and_validation() {
        let config = Config::default();
        assert!(config.oauth.open_browser);
        assert_eq!(config.oauth.flow_timeout_s, 600);
        assert_eq!(config.oauth.refresh_skew_s, 60);
        assert_eq!(config.oauth.redirect_uri, "");
        let parsed = parse_toml(
            "[oauth]\nopen_browser = false\nflow_timeout_s = 120\nrefresh_skew_s = 0\nredirect_uri = \"https://example.com/cb\"\n",
        )
        .unwrap();
        assert!(!parsed.oauth.open_browser);
        assert_eq!(parsed.oauth.flow_timeout_s, 120);
        assert_eq!(parsed.oauth.redirect_uri, "https://example.com/cb");
        assert!(parse_toml("[oauth]\nflow_timeout_s = 59\n").is_err());
        assert!(parse_toml("[oauth]\nflow_timeout_s = 3601\n").is_err());
        assert!(parse_toml("[oauth]\nrefresh_skew_s = 601\n").is_err());
        assert!(parse_toml("[oauth]\nredirect_uri = \"http://example.com/cb\"\n").is_err());
        assert!(
            parse_toml("[oauth]\nredirect_uri = \"http://127.0.0.1:8789/oauth/callback\"\n")
                .is_ok()
        );
        assert!(parse_toml("[oauth]\nbogus = 1\n").is_err());
    }

    #[test]
    fn budget_defaults_and_values() {
        let config = Config::default();
        assert_eq!(config.limits.budget_usd, 0.0);
        assert_eq!(config.limits.budget_period, "month");
        let parsed = parse_toml("[limits]\nbudget_usd = 10\nbudget_period = \"day\"\n").unwrap();
        assert_eq!(parsed.limits.budget_usd, 10.0);
        assert_eq!(parsed.limits.budget_period, "day");
        let parsed = parse_toml("[limits]\nbudget_usd = 2.5\n").unwrap();
        assert_eq!(parsed.limits.budget_usd, 2.5);
        let err = parse_toml("[limits]\nbudget_usd = -1.0\n").unwrap_err();
        assert!(err.to_string().contains("limits.budget_usd"), "{err}");
        let err = parse_toml("[limits]\nbudget_usd = nan\n").unwrap_err();
        assert!(err.to_string().contains("limits.budget_usd"), "{err}");
        let err = parse_toml("[limits]\nbudget_period = \"week\"\n").unwrap_err();
        assert!(err.to_string().contains("limits.budget_period"), "{err}");
        let err = parse_toml("[limits]\nbudget_usd = \"ten\"\n").unwrap_err();
        assert!(err.to_string().contains("limits.budget_usd"), "{err}");
    }
    #[test]
    fn listen_overrides_apply_and_validate_like_config() {
        let mut config = parse_toml("[listen]\ndata = \"127.0.0.1:9000\"\n").unwrap();
        apply_listen_overrides(&mut config, Some("127.0.0.1:0"), None, None).unwrap();
        assert_eq!(config.listen.data, "127.0.0.1:0");
        assert_eq!(config.listen.mcp, "127.0.0.1:8788");

        let err = apply_listen_overrides(&mut config, Some("nope"), None, None).unwrap_err();
        assert_eq!(err.key.as_deref(), Some("--data-addr"), "{err}");
        assert!(err.to_string().contains("host:port"), "{err}");
        let err =
            apply_listen_overrides(&mut config, None, Some("127.0.0.1:99999"), None).unwrap_err();
        assert_eq!(err.key.as_deref(), Some("--mcp-addr"), "{err}");

        // A duplicate non-zero address across an override and the config names the flag.
        let mut config = parse_toml("[listen]\ndata = \"127.0.0.1:9000\"\n").unwrap();
        let err =
            apply_listen_overrides(&mut config, None, Some("127.0.0.1:9000"), None).unwrap_err();
        assert_eq!(err.key.as_deref(), Some("--mcp-addr"), "{err}");
        assert!(err.to_string().contains("duplicates"), "{err}");
        // Port 0 may repeat across overrides and config.
        let err = apply_listen_overrides(
            &mut config,
            Some("127.0.0.1:0"),
            Some("127.0.0.1:0"),
            Some("127.0.0.1:0"),
        );
        assert!(err.is_ok(), "{err:?}");
    }

    #[test]
    fn timeout_defaults_match_d248() {
        let config = Config::default();
        let t = &config.timeouts;
        assert_eq!(t.keepalive_ms, 15000);
        assert_eq!(t.first_event_ms, 2700000);
        assert_eq!(t.idle_ms, 2700000);
        assert_eq!(t.nonstream_ms, 1200000);
        assert_eq!(t.total_ms, 0);
        assert_eq!(t.tool_run_ms, 60000);
        assert_eq!(t.media_ms, 300000);
        assert_eq!(t.decision_ms, 30000);
        assert_eq!(t.audio_ms, 300000);
        assert_eq!(t.embedding_ms, 30000);
        assert_eq!(t.realtime_idle_s, 300);
        assert_eq!(t.realtime_max_s, 3600);
        assert_eq!(t.describe_ms, 30000);
        assert_eq!(t.install_ms, 30000);
        assert_eq!(t.sync_ms, 2700000);
        assert_eq!(t.connect_ms, 10000);
        assert!(!t.allow_request_override);
        assert_eq!(config.timeouts, TimeoutsConfig::default());
        // D297: limits defaults for 5,000-entry catalogs.
        assert_eq!(config.limits.cpu_budget_ms, 120000);
        assert_eq!(config.limits.memory_mib, 512);
    }

    #[test]
    fn timeouts_accept_zero_and_the_30_day_edges() {
        for key in [
            "first_event_ms",
            "idle_ms",
            "nonstream_ms",
            "total_ms",
            "tool_run_ms",
            "media_ms",
            "decision_ms",
            "audio_ms",
            "embedding_ms",
            "realtime_idle_s",
            "realtime_max_s",
            "describe_ms",
            "install_ms",
            "sync_ms",
            "connect_ms",
        ] {
            let max = if key.ends_with("_s") {
                MAX_TIMEOUT_S
            } else {
                MAX_TIMEOUT_MS
            };
            parse_toml(&format!("[timeouts]\n{key} = 0\n"))
                .unwrap_or_else(|e| panic!("{key}=0: {e}"));
            parse_toml(&format!("[timeouts]\n{key} = {max}\n"))
                .unwrap_or_else(|e| panic!("{key}={max}: {e}"));
            let err = parse_toml(&format!("[timeouts]\n{key} = {}\n", max + 1)).unwrap_err();
            assert!(err.to_string().contains(key), "{key} over max: {err}");
            let err = parse_toml(&format!("[timeouts]\n{key} = -1\n")).unwrap_err();
            assert!(err.to_string().contains(key), "{key} negative: {err}");
        }
        // A seven-day tool entry timeout is well inside the ceiling.
        let parsed = parse_toml("[timeouts]\ntool_run_ms = 604800000\n").unwrap();
        assert_eq!(parsed.timeouts.tool_run_ms, 604800000);
    }

    #[test]
    fn keepalive_ms_is_off_or_1000_to_300000() {
        for ok in [0, 1000, 15000, 300000] {
            let parsed = parse_toml(&format!("[timeouts]\nkeepalive_ms = {ok}\n")).unwrap();
            assert_eq!(parsed.timeouts.keepalive_ms, ok);
        }
        for bad in [-1i64, 1, 999, 300001, 2_592_000_000] {
            let err = parse_toml(&format!("[timeouts]\nkeepalive_ms = {bad}\n")).unwrap_err();
            assert!(
                err.to_string().contains("timeouts.keepalive_ms"),
                "{bad}: {err}"
            );
        }
    }

    #[test]
    fn allow_request_override_parses_as_a_bool() {
        assert!(!Config::default().timeouts.allow_request_override);
        let parsed = parse_toml("[timeouts]\nallow_request_override = true\n").unwrap();
        assert!(parsed.timeouts.allow_request_override);
        let err = parse_toml("[timeouts]\nallow_request_override = \"yes\"\n").unwrap_err();
        assert!(
            err.to_string().contains("timeouts.allow_request_override"),
            "{err}"
        );
    }

    #[test]
    fn update_defaults_and_overrides() {
        let update = UpdateConfig::default();
        assert!(update.enabled);
        assert_eq!(update.check_interval_s, 86400);
        assert_eq!(update.plugin_check_interval_s, 21600);
        assert_eq!(update.channel, "stable");
        assert_eq!(update.repo, "aimlapi/atomic-router");
        assert!(update.update_plugins);
        assert_eq!(update.drain_timeout_s, 10);
        assert!(update.minisign_pubkey.is_empty());

        let parsed = parse_toml(
            "[update]\nenabled = false\ncheck_interval_s = 0\nchannel = \"prerelease\"\nrepo = \"me/fork\"\nupdate_plugins = false\ndrain_timeout_s = 0\nminisign_pubkey = \"RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\"\n",
        )
        .unwrap();
        assert!(!parsed.update.enabled);
        assert_eq!(parsed.update.check_interval_s, 0);
        assert_eq!(parsed.update.channel, "prerelease");
        assert_eq!(parsed.update.repo, "me/fork");
        assert!(!parsed.update.update_plugins);
        assert_eq!(parsed.update.drain_timeout_s, 0);
        assert_eq!(parsed.update.minisign_pubkey.len(), 56);

        // A two-line minisign pubkey file (untrusted comment + base64 key) is accepted.
        let two_line = "untrusted comment: minisign public key ABCDEF0123456789\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let parsed = parse_toml(&format!(
            "[update]\nminisign_pubkey = \"{}\"\n",
            two_line.replace('\n', "\\n")
        ))
        .unwrap();
        assert!(parsed.update.minisign_pubkey.contains("untrusted comment"));

        let parsed =
            parse_toml("[update]\ncheck_interval_s = 604800\nchannel = \"stable\"\n").unwrap();
        assert_eq!(parsed.update.check_interval_s, 604800);
        let parsed = parse_toml("[update]\ncheck_interval_s = 3600\n").unwrap();
        assert_eq!(parsed.update.check_interval_s, 3600);

        let parsed = parse_toml("[update]\nplugin_check_interval_s = 0\n").unwrap();
        assert_eq!(parsed.update.plugin_check_interval_s, 0);
        let parsed = parse_toml("[update]\nplugin_check_interval_s = 3600\n").unwrap();
        assert_eq!(parsed.update.plugin_check_interval_s, 3600);
        let parsed = parse_toml("[update]\nplugin_check_interval_s = 604800\n").unwrap();
        assert_eq!(parsed.update.plugin_check_interval_s, 604800);
    }

    #[test]
    fn update_invalid_values_are_named() {
        for bad in ["rolling", "", "Stable"] {
            let err = parse_toml(&format!("[update]\nchannel = \"{bad}\"\n")).unwrap_err();
            assert!(err.to_string().contains("update.channel"), "{bad}: {err}");
        }
        for bad in [
            "",
            "noslash",
            "a/b/c",
            "owner/",
            "/name",
            "a b/c",
            "own er/name",
        ] {
            let err = parse_toml(&format!("[update]\nrepo = \"{bad}\"\n")).unwrap_err();
            assert!(err.to_string().contains("update.repo"), "{bad}: {err}");
        }
        for bad in [-1, 1, 3599, 604801] {
            let err = parse_toml(&format!("[update]\ncheck_interval_s = {bad}\n")).unwrap_err();
            assert!(
                err.to_string().contains("update.check_interval_s"),
                "{bad}: {err}"
            );
        }
        for bad in [-1, 1, 3599, 604801] {
            let err =
                parse_toml(&format!("[update]\nplugin_check_interval_s = {bad}\n")).unwrap_err();
            assert!(
                err.to_string().contains("update.plugin_check_interval_s"),
                "{bad}: {err}"
            );
        }
        for bad in [-1, 121] {
            let err = parse_toml(&format!("[update]\ndrain_timeout_s = {bad}\n")).unwrap_err();
            assert!(
                err.to_string().contains("update.drain_timeout_s"),
                "{bad}: {err}"
            );
        }
        for bad in [
            "not a key",
            "RWshort",
            "XXXXf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
        ] {
            let err = parse_toml(&format!("[update]\nminisign_pubkey = \"{bad}\"\n")).unwrap_err();
            assert!(
                err.to_string().contains("update.minisign_pubkey"),
                "{bad}: {err}"
            );
        }
        let err = parse_toml("[update]\nenabled = \"yes\"\n").unwrap_err();
        assert!(err.to_string().contains("update.enabled"), "{err}");
        let err = parse_toml("[update]\nbogus = 1\n").unwrap_err();
        assert!(err.to_string().contains("update.bogus"), "{err}");
    }

    #[test]
    fn telemetry_defaults_and_overrides() {
        let t = TelemetryConfig::default();
        assert_eq!(t.retention_days, 30);
        assert_eq!(t.analytics_retention_days, 400);
        assert_eq!(Config::default().telemetry, t);

        let parsed =
            parse_toml("[telemetry]\nretention_days = 0\nanalytics_retention_days = 0\n").unwrap();
        assert_eq!(parsed.telemetry.retention_days, 0);
        assert_eq!(parsed.telemetry.analytics_retention_days, 0);
    }

    #[test]
    fn telemetry_invalid_values_are_named() {
        let err = parse_toml("[telemetry]\nretention_days = -1\n").unwrap_err();
        assert!(
            err.to_string().contains("telemetry.retention_days"),
            "{err}"
        );
        let err = parse_toml("[telemetry]\nanalytics_retention_days = -1\n").unwrap_err();
        assert!(
            err.to_string()
                .contains("telemetry.analytics_retention_days"),
            "{err}"
        );
    }
}
