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
    pub timeouts: TimeoutsConfig,
    pub limits: LimitsConfig,
    pub tools: ToolsConfig,
    pub telemetry: TelemetryConfig,
    pub system_prompt: SystemPromptConfig,
    pub mcp: McpConfig,
    pub auth: AuthConfig,
    pub cors: CorsConfig,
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
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_aimlapi.wasm"
                    .to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_openrouter.wasm"
                    .to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_fal.wasm".to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_monid.wasm".to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_hirebase.wasm"
                    .to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_atomic_mail.wasm"
                    .to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_jev.wasm".to_string(),
                "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_jobs.wasm".to_string(),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimeoutsConfig {
    pub first_event_ms: i64,
    pub idle_ms: i64,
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
}

impl TimeoutsConfig {
    /// Every timeout as `(key, value)` for validation and naming.
    pub fn entries(&self) -> [(&'static str, i64); 13] {
        [
            ("first_event_ms", self.first_event_ms),
            ("idle_ms", self.idle_ms),
            ("total_ms", self.total_ms),
            ("tool_run_ms", self.tool_run_ms),
            ("media_ms", self.media_ms),
            ("decision_ms", self.decision_ms),
            ("audio_ms", self.audio_ms),
            ("embedding_ms", self.embedding_ms),
            ("realtime_idle_s", self.realtime_idle_s),
            ("realtime_max_s", self.realtime_max_s),
            ("describe_ms", self.describe_ms),
            ("install_ms", self.install_ms),
            ("sync_ms", self.sync_ms),
        ]
    }
}

impl Default for TimeoutsConfig {
    fn default() -> Self {
        Self {
            first_event_ms: 30000,
            idle_ms: 60000,
            total_ms: 600000,
            tool_run_ms: 60000,
            media_ms: 300000,
            decision_ms: 30000,
            audio_ms: 300000,
            embedding_ms: 30000,
            realtime_idle_s: 300,
            realtime_max_s: 3600,
            describe_ms: 5000,
            install_ms: 30000,
            sync_ms: 180000,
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
            cpu_budget_ms: 5000,
            memory_mib: 256,
            refresh_min_interval_ms: 10000,
            catalog_check_interval_s: 60,
            rate_limit_rpm: 0,
            budget_usd: 0.0,
            budget_period: "month".to_string(),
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetryConfig {
    pub retention_days: i64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self { retention_days: 30 }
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
    (
        "timeouts",
        &[
            "first_event_ms",
            "idle_ms",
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
        ],
    ),
    ("tools", &["merge", "merge_max"]),
    ("telemetry", &["retention_days"]),
    ("system_prompt", &["enabled", "text", "mcp_url"]),
    ("mcp", &["reveal_secrets", "allowed_hosts", "require_token"]),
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
        | "budget_period" => Expected::String,
        "budget_usd" => Expected::Number,
        "enabled" | "reveal_secrets" | "require_token" => Expected::Bool,
        "default" | "allowed_hosts" | "data_tokens" | "allowed_origins" => Expected::StringArray,
        _ => Expected::Integer,
    }
}

/// Total validation of boot config values (D101).
pub fn validate(config: &Config) -> Result<(), ConfigError> {
    for (key, value) in config.timeouts.entries() {
        if value <= 0 {
            return Err(ConfigError::new(
                format!("timeouts.{key}"),
                format!("must be > 0, got {value}"),
            ));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(config.timeouts.total_ms, 600000);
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
        let err = parse_toml("[timeouts]\ntotal_ms = 0\n").unwrap_err();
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
        assert_eq!(config.timeouts.sync_ms, 180000);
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
        let err = parse_toml("[timeouts]\nsync_ms = 0\n").unwrap_err();
        assert!(err.to_string().contains("timeouts.sync_ms"), "{err}");
    }

    #[test]
    fn default_plugin_list_is_the_eight_shipped_github_ids() {
        let config = parse_toml(DEFAULT_CONFIG).unwrap();
        let expected = [
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_aimlapi.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_openrouter.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_fal.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_monid.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_hirebase.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_atomic_mail.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_jev.wasm",
            "github:aimlapi/atomic-router:v0.3.0:atomic_router_provider_jobs.wasm",
        ];
        assert_eq!(config.plugins.default, expected);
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
}
