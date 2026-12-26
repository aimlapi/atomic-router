//! Client connection info admin operation (`admin_connect_info`,
//! `GET /api/v1/admin/connect`, D190):
//! the bound listener URLs, client key guidance, catalog counts and copy-paste client
//! snippets, plus the text renderer shared with `atomic-router connect` (D192).
//!
//! Secrets never appear in the response: the admin token is returned only as its path
//! (`admin_token_path`, never its value) and `[auth] data_tokens` entries only as
//! `client_key.required_keys_count`.

use std::net::{IpAddr, SocketAddr};

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Control;

/// Ready-to-paste non-secret sample client key used when the data/MCP planes accept any
/// key (D15, D136).
pub const SAMPLE_CLIENT_KEY: &str = "atomic-router-local";

/// Copy-paste placeholder used instead of [`SAMPLE_CLIENT_KEY`] when `[auth] data_tokens`
/// requires a configured key (D203).
pub const REQUIRED_KEY_PLACEHOLDER: &str = "<your data_token>";

/// Canonical URI of the bundled `atomic-router` skill, printed by `atomic-router connect`.
pub const SKILLS_URI: &str = "skill://router/atomic-router/SKILL.md";

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

/// The listener addresses the router actually bound (port 0 already resolved by the OS;
/// wildcard binds map to loopback in URLs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenAddrs {
    pub data: SocketAddr,
    pub mcp: SocketAddr,
    pub admin: SocketAddr,
}

impl Default for ListenAddrs {
    fn default() -> Self {
        Self {
            data: SocketAddr::from(([127, 0, 0, 1], 8787)),
            mcp: SocketAddr::from(([127, 0, 0, 1], 8788)),
            admin: SocketAddr::from(([127, 0, 0, 1], 8789)),
        }
    }
}

/// `http://<host>:<port>` for a bound listener: `0.0.0.0` → `127.0.0.1`, `::` → `[::1]`,
/// IPv6 bracketed (the same mapping as the system-prompt MCP URL, D129).
pub fn http_base(addr: SocketAddr) -> String {
    let host = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_string(),
        IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_string(),
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    format!("http://{host}:{}", addr.port())
}

/// `http://<host>:<port>` for a configured `host:port` listen string; wildcard sockets map
/// to loopback and non-socket hosts (e.g. `localhost:8787`) stay textual.
pub fn http_base_from_str(listen: &str) -> String {
    match listen.parse::<SocketAddr>() {
        Ok(addr) => http_base(addr),
        Err(_) => format!("http://{listen}"),
    }
}

/// The `client_key` block: `mode = "any"` when `[auth] data_tokens` is empty (D15),
/// `"required"` when it is non-empty (D136). `mode` describes the **data plane**; the MCP
/// plane stays any-key unless `[mcp] require_token = true` (D211, D231), so the note states
/// the two planes separately.
pub fn client_key_info(required_keys_count: usize, mcp_requires_token: bool) -> Value {
    let mode = if required_keys_count == 0 {
        "any"
    } else {
        "required"
    };
    let sample = if required_keys_count == 0 {
        SAMPLE_CLIENT_KEY
    } else {
        REQUIRED_KEY_PLACEHOLDER
    };
    let note = if required_keys_count == 0 {
        "Any API key (or none) is accepted on the data and MCP planes — paste `atomic-router-local` or any other value. To require a key on the data plane, set `[auth] data_tokens = [\"<long-random-token>\"]` in config.toml; to require one on `/mcp` too, also set `[mcp] require_token = true`."
            .to_string()
    } else if mcp_requires_token {
        format!(
            "The data and MCP planes require one of the {} configured `[auth] data_tokens` value(s) as the API key: replace `{REQUIRED_KEY_PLACEHOLDER}` in the snippets with one of them ({} configured token{}).",
            required_keys_count,
            required_keys_count,
            if required_keys_count == 1 { "" } else { "s" },
        )
    } else {
        format!(
            "The data plane requires one of the {} configured `[auth] data_tokens` value(s) as the API key: replace `{REQUIRED_KEY_PLACEHOLDER}` in the data-plane snippets with one of them ({} configured token{}). The MCP plane stays any-key unless `[mcp] require_token = true`.",
            required_keys_count,
            required_keys_count,
            if required_keys_count == 1 { "" } else { "s" },
        )
    };
    json!({
        "mode": mode,
        "sample": sample,
        "note": note,
        "required_keys_count": required_keys_count,
    })
}

/// Copy-paste client snippets for the bound URLs (`data_url` without `/v1`, `mcp_url`
/// ending in `/mcp`). `data_sample` is the data-plane key (`sample` from
/// [`client_key_info`]) and `mcp_sample` is the key the MCP `Authorization` header should
/// carry: the same placeholder only when `[mcp] require_token = true`, otherwise the
/// any-key sample (D231).
pub fn connect_snippets(
    data_url: &str,
    mcp_url: &str,
    data_sample: &str,
    mcp_sample: &str,
) -> Value {
    let openai_base = format!("{data_url}/v1");
    let auth_header = format!("Bearer {mcp_sample}");
    let mcp_config = json!({
        "mcpServers": {
            "atomic-router": {
                "url": mcp_url,
                "headers": { "Authorization": auth_header },
            }
        }
    });
    json!({
        "freehand": {
            "title": "Freehand",
            "description": "Add an OpenAI chat connection (api_base = data plane /v1) and, for catalog tools, an MCP server at the MCP URL.",
            "api_base": openai_base,
            "api_key": data_sample,
            "mcp_url": mcp_url,
        },
        "claude_code": {
            "title": "Claude Code",
            "description": "Anthropic-compatible environment variables; put them in your shell profile or the client's env settings.",
            "env": {
                "ANTHROPIC_BASE_URL": data_url,
                "ANTHROPIC_AUTH_TOKEN": data_sample,
            },
            "shell": format!("export ANTHROPIC_BASE_URL={data_url}\nexport ANTHROPIC_AUTH_TOKEN={data_sample}"),
        },
        "cursor": {
            "title": "Cursor",
            "description": "Override the OpenAI base URL with the data plane /v1 endpoint (Anthropic Messages is also served at /v1/messages); use the MCP URL for tools.",
            "base_url": openai_base,
            "api_key": data_sample,
            "mcp": {
                "url": mcp_url,
                "headers": { "Authorization": auth_header },
            },
        },
        "openai_sdk": {
            "title": "OpenAI SDK",
            "description": "Point the OpenAI client at the data plane /v1 endpoint with your API key.",
            "base_url": openai_base,
            "api_key": data_sample,
            "python": format!("from openai import OpenAI\n\nclient = OpenAI(base_url=\"{openai_base}\", api_key=\"{data_sample}\")"),
            "node": format!("import OpenAI from \"openai\";\n\nconst client = new OpenAI({{ baseURL: \"{openai_base}\", apiKey: \"{data_sample}\" }});"),
        },
        "mcp": {
            "title": "Generic MCP",
            "description": "Streamable HTTP MCP server at /mcp. Every POST must send Accept: application/json, text/event-stream; Authorization is checked only when [mcp] require_token = true (the header is harmless otherwise).",
            "config": mcp_config,
            "json": serde_json::to_string_pretty(&mcp_config).unwrap_or_default(),
        }
    })
}

/// Per-surface model counts for the standardized surfaces (zero-valued keys included so
/// the shape is stable on a fresh install).
fn models_by_surface(control: &Control) -> Result<Value, RouterError> {
    let rows = control.db.list_models().map_err(store_internal)?;
    let mut counts: Map<String, Value> = [
        "chat",
        "realtime",
        "decision",
        "audio_tts",
        "audio_stt",
        "embedding",
    ]
    .into_iter()
    .map(|surface| (surface.to_string(), Value::from(0u64)))
    .collect();
    for row in rows {
        let key = row.surface.as_str().to_string();
        let current = counts.get(&key).and_then(Value::as_u64).unwrap_or(0);
        counts.insert(key, Value::from(current + 1));
    }
    Ok(Value::Object(counts))
}

/// Parts of the `admin_connect_info` response (shared with the CLI fallback). Passing a
/// struct keeps the two boolean-adjacent key flags from being miswired (D190, D231).
pub struct ConnectInfoParts<'a> {
    pub data_url: &'a str,
    pub mcp_url: &'a str,
    pub admin_url: &'a str,
    pub ui_url: &'a str,
    pub admin_token_path: &'a str,
    pub data_tokens_count: usize,
    pub mcp_requires_token: bool,
    pub models: Value,
    pub plugins: usize,
    pub tools: usize,
    /// D247 `update` field (present only when a newer/staged update is known).
    pub update: Option<Value>,
}

/// Builds the `admin_connect_info` response from its parts (shared with the CLI fallback).
pub fn connect_info_json(parts: ConnectInfoParts<'_>) -> Value {
    let data_sample = if parts.data_tokens_count == 0 {
        SAMPLE_CLIENT_KEY
    } else {
        REQUIRED_KEY_PLACEHOLDER
    };
    // `/mcp` only requires a token when `[mcp] require_token = true`; otherwise the MCP
    // snippets carry the any-key sample even when the data plane requires a data token.
    let mcp_sample = if parts.mcp_requires_token {
        data_sample
    } else {
        SAMPLE_CLIENT_KEY
    };
    let mut value = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "data_url": parts.data_url,
        "mcp_url": parts.mcp_url,
        "admin_url": parts.admin_url,
        "ui_url": parts.ui_url,
        "admin_token_path": parts.admin_token_path,
        "client_key": client_key_info(parts.data_tokens_count, parts.mcp_requires_token),
        "mcp_requires_token": parts.mcp_requires_token,
        "models": parts.models,
        "counts": { "plugins": parts.plugins, "tools": parts.tools },
        "skills_uri": SKILLS_URI,
        "snippets": connect_snippets(parts.data_url, parts.mcp_url, data_sample, mcp_sample),
    });
    if let Some(update) = parts.update {
        value["update"] = update;
    }
    value
}

/// Renders a `connect.json`-shaped value as the `atomic-router connect` summary text.
pub fn render_connect_summary(info: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let data_url = text(&info["data_url"]);
    let mcp_url = text(&info["mcp_url"]);
    let admin_url = text(&info["admin_url"]);
    let ui_url = text(&info["ui_url"]);
    let token_path = text(&info["admin_token_path"]);
    let snippets = &info["snippets"];
    let mut out = String::new();
    out.push_str(&format!(
        "atomic-router v{}\n\nEndpoints\n  Data plane:   {data_url}\n  OpenAI base:  {data_url}/v1\n  Anthropic:    {data_url}\n  MCP:          {mcp_url}\n  Admin REST:   {admin_url}\n  Admin UI:     {ui_url}\n  Admin token:  {token_path}\n  Read it with: cat {token_path}\n  Skills:       {}\n\nClient API key ({} mode)\n  {}\n",
        text(&info["version"]),
        text(&info["skills_uri"]),
        text(&info["client_key"]["mode"]),
        text(&info["client_key"]["note"]),
    ));
    if info["mcp_requires_token"].as_bool() == Some(true) {
        out.push_str(
            "MCP auth: [mcp] require_token = true — every /mcp request (initialize included) needs one of the configured [auth] data_tokens.\n",
        );
    } else {
        out.push_str(
            "MCP auth: any key — [mcp] require_token is false, so any key (or none) is accepted on /mcp; set [mcp] require_token = true to require a configured [auth] data_tokens value.\n",
        );
    }
    if let Some(models) = info["models"].as_object()
        && !models.is_empty()
    {
        let parts: Vec<String> = models
            .iter()
            .map(|(surface, count)| format!("{surface} {}", count.as_u64().unwrap_or(0)))
            .collect();
        out.push_str(&format!(
            "Catalog: {} plugins · {} tools · models: {}\n",
            info["counts"]["plugins"].as_u64().unwrap_or(0),
            info["counts"]["tools"].as_u64().unwrap_or(0),
            parts.join(", "),
        ));
    }
    if let Some(freehand) = snippets.get("freehand") {
        out.push_str(&format!(
            "\nFreehand (OpenAI chat + MCP)\n  api_base: {}\n  api_key: {}\n  mcp_url: {}\n",
            text(&freehand["api_base"]),
            text(&freehand["api_key"]),
            text(&freehand["mcp_url"]),
        ));
    }
    if let Some(claude) = snippets.get("claude_code") {
        out.push_str(&format!(
            "\nClaude Code\n{}\n",
            shell_block(&text(&claude["shell"]))
        ));
    }
    if let Some(cursor) = snippets.get("cursor") {
        out.push_str(&format!(
            "\nCursor\n  base_url: {}\n  api_key: {}\n  mcp_url: {}\n",
            text(&cursor["base_url"]),
            text(&cursor["api_key"]),
            text(&cursor["mcp"]["url"]),
        ));
    }
    if let Some(sdk) = snippets.get("openai_sdk") {
        out.push_str(&format!(
            "\nOpenAI SDK\n  base_url: {}\n  api_key: {}\n  python:\n{}\n  node:\n{}\n",
            text(&sdk["base_url"]),
            text(&sdk["api_key"]),
            shell_block(&text(&sdk["python"])),
            shell_block(&text(&sdk["node"])),
        ));
    }
    if let Some(mcp) = snippets.get("mcp") {
        out.push_str(&format!(
            "\nGeneric MCP\n{}\n",
            indent_block(&text(&mcp["json"]))
        ));
    }
    out
}

fn shell_block(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn indent_block(text: &str) -> String {
    shell_block(text)
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ConnectInfoArgs {}

impl Control {
    #[admin_op(mcp = "admin_connect_info", method = "GET", path = "/connect")]
    /// Returns the router's bound data/MCP/admin URLs, client API key guidance, catalog
    /// counts and copy-paste client snippets (Freehand, Claude Code, Cursor, OpenAI SDK,
    /// generic MCP). Never returns admin or data token values.
    async fn connect_info(&self, _args: ConnectInfoArgs) -> Result<Value, RouterError> {
        let data_url = http_base(self.listen.data);
        let mcp_url = format!("{}/mcp", http_base(self.listen.mcp));
        let admin_base = http_base(self.listen.admin);
        let admin_url = format!("{admin_base}/api/v1/admin");
        let ui_url = format!("{admin_base}/");
        let plugins = self.db.list_plugins().map_err(store_internal)?.len();
        let tools = self.db.list_entries().map_err(store_internal)?.len();
        let token_path = self.admin_token_path().display().to_string();
        Ok(connect_info_json(ConnectInfoParts {
            data_url: &data_url,
            mcp_url: &mcp_url,
            admin_url: &admin_url,
            ui_url: &ui_url,
            admin_token_path: &token_path,
            data_tokens_count: self.data_tokens_count,
            mcp_requires_token: self.mcp_requires_token,
            models: models_by_surface(self)?,
            plugins,
            tools,
            update: self.update_field(),
        }))
    }
}
