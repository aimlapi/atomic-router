//! Typed rows for every table and the shared enum/JSON column helpers.

use std::str::FromStr;

use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, EntryKind, PluginSource, PluginStatus, PriceSource, RequestKind,
    RequestStatus, SettingKind, Surface, WireFormat,
};
use rusqlite::Row;
use rusqlite::types::Type;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn enum_field<T: FromStr>(value: &str, column: usize) -> rusqlite::Result<T> {
    value
        .parse()
        .map_err(|_| rusqlite::Error::InvalidColumnType(column, value.to_string(), Type::Text))
}

fn json_field<T: DeserializeOwned>(value: &str, column: usize) -> rusqlite::Result<T> {
    serde_json::from_str(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
    })
}

fn opt_json_field<T: DeserializeOwned>(
    value: Option<String>,
    column: usize,
) -> rusqlite::Result<Option<T>> {
    value.map(|text| json_field(&text, column)).transpose()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRow {
    pub id: String,
    pub plugin_key: String,
    pub slug: String,
    pub source: PluginSource,
    pub source_ref: String,
    pub version: Option<String>,
    pub sha256: String,
    pub status: PluginStatus,
    pub status_error: Option<String>,
    pub contract: String,
    pub hosts: Vec<String>,
    pub installed_at: i64,
    pub updated_at: i64,
    pub described_at: i64,
    /// Declared dependency ids, as written in `describe()` (D148).
    pub dependencies: Vec<String>,
    /// Snapshot TTL in seconds; 0 = static catalog, host never calls `sync()` (D147).
    pub catalog_ttl_s: i64,
    /// Unix ms of the last successful `sync()`; 0 = never.
    pub synced_at: i64,
    /// Last sync failure message; None when the last sync succeeded or never ran.
    pub sync_error: Option<String>,
    /// sha256 of the canonical descriptor JSON persisted in `descriptor_json` (D268).
    pub descriptor_hash: String,
    /// Persisted descriptor JSON snapshot (trusted on boot when it matches the module sha,
    /// contract and hash; D268).
    pub descriptor_json: Option<String>,
}

impl PluginRow {
    pub const COLUMNS: &'static str = "id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at, dependencies, catalog_ttl_s, synced_at, sync_error, descriptor_hash, descriptor_json";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let source: String = row.get(3)?;
        let status: String = row.get(7)?;
        let hosts: String = row.get(10)?;
        let dependencies: String = row.get(14)?;
        Ok(Self {
            id: row.get(0)?,
            plugin_key: row.get(1)?,
            slug: row.get(2)?,
            source: enum_field(&source, 3)?,
            source_ref: row.get(4)?,
            version: row.get(5)?,
            sha256: row.get(6)?,
            status: enum_field(&status, 7)?,
            status_error: row.get(8)?,
            contract: row.get(9)?,
            hosts: json_field(&hosts, 10)?,
            installed_at: row.get(11)?,
            updated_at: row.get(12)?,
            described_at: row.get(13)?,
            dependencies: json_field(&dependencies, 14)?,
            catalog_ttl_s: row.get(15)?,
            synced_at: row.get(16)?,
            sync_error: row.get(17)?,
            descriptor_hash: row.get(18)?,
            descriptor_json: row.get(19)?,
        })
    }
}

/// A setting descriptor: the declaration fields of a `settings` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingDesc {
    pub name: String,
    pub kind: SettingKind,
    pub required: bool,
    pub default: Option<String>,
    pub description: Option<String>,
}

/// A `settings` row joined with its plugin's installed id (the admin `Setting` shape).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRow {
    pub plugin_id: String,
    pub plugin_key: String,
    pub name: String,
    pub kind: SettingKind,
    pub required: bool,
    pub default: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
    pub updated_at: i64,
}

impl SettingRow {
    pub const COLUMNS: &'static str = "p.id, s.plugin_key, s.name, s.kind, s.required, s.default_value, s.description, s.value, s.updated_at";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(3)?;
        Ok(Self {
            plugin_id: row.get(0)?,
            plugin_key: row.get(1)?,
            name: row.get(2)?,
            kind: enum_field(&kind, 3)?,
            required: row.get::<_, i64>(4)? != 0,
            default: row.get(5)?,
            description: row.get(6)?,
            value: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub plugin_key: String,
    pub surface: Surface,
    pub declared_name: String,
    pub name: String,
    pub capabilities: Vec<String>,
    pub plugin_price: Price,
    pub price: Price,
    pub price_source: PriceSource,
    pub sort_price: f64,
    pub refreshed_at: i64,
}

impl ModelRow {
    pub const COLUMNS: &'static str = "plugin_key, surface, declared_name, name, capabilities, plugin_price, price, price_source, sort_price, refreshed_at";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let surface: String = row.get(1)?;
        let capabilities: String = row.get(4)?;
        let plugin_price: String = row.get(5)?;
        let price: String = row.get(6)?;
        let price_source: String = row.get(7)?;
        Ok(Self {
            plugin_key: row.get(0)?,
            surface: enum_field(&surface, 1)?,
            declared_name: row.get(2)?,
            name: row.get(3)?,
            capabilities: json_field(&capabilities, 4)?,
            plugin_price: json_field(&plugin_price, 5)?,
            price: json_field(&price, 6)?,
            price_source: enum_field(&price_source, 7)?,
            sort_price: row.get(8)?,
            refreshed_at: row.get(9)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntryRow {
    pub plugin_key: String,
    pub kind: EntryKind,
    pub local_name: String,
    pub mcp_name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub tags: Vec<String>,
    pub plugin_price: Price,
    pub price: Price,
    pub price_source: PriceSource,
    pub sort_price: f64,
    pub refreshed_at: i64,
}

impl EntryRow {
    pub const COLUMNS: &'static str = "plugin_key, kind, local_name, mcp_name, description, input_schema, output_schema, tags, plugin_price, price, price_source, sort_price, refreshed_at";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(1)?;
        let input_schema: String = row.get(5)?;
        let output_schema: Option<String> = row.get(6)?;
        let tags: String = row.get(7)?;
        let plugin_price: String = row.get(8)?;
        let price: String = row.get(9)?;
        let price_source: String = row.get(10)?;
        Ok(Self {
            plugin_key: row.get(0)?,
            kind: enum_field(&kind, 1)?,
            local_name: row.get(2)?,
            mcp_name: row.get(3)?,
            description: row.get(4)?,
            input_schema: json_field(&input_schema, 5)?,
            output_schema: opt_json_field(output_schema, 6)?,
            tags: json_field(&tags, 7)?,
            plugin_price: json_field(&plugin_price, 8)?,
            price: json_field(&price, 9)?,
            price_source: enum_field(&price_source, 10)?,
            sort_price: row.get(11)?,
            refreshed_at: row.get(12)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    pub path: String,
    pub contents: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub plugin_key: String,
    pub name: String,
    pub description: String,
    pub files: Vec<SkillFile>,
}

impl SkillRow {
    pub const COLUMNS: &'static str = "plugin_key, name, description, files";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let files: String = row.get(3)?;
        Ok(Self {
            plugin_key: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            files: json_field(&files, 3)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasRow {
    pub alias: String,
    pub target: String,
    pub updated_at: i64,
}

impl AliasRow {
    pub const COLUMNS: &'static str = "alias, target, updated_at";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            alias: row.get(0)?,
            target: row.get(1)?,
            updated_at: row.get(2)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestRow {
    pub id: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub kind: RequestKind,
    pub wire_format: WireFormat,
    pub model: Option<String>,
    pub status: RequestStatus,
    pub http_status: Option<i64>,
    pub latency_ms: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cached_tokens_in: i64,
    pub cost_usd: f64,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub tool_rounds: i64,
    /// Estimated prompt-token breakdown (D140): injected router instruction, catalog-added
    /// tools, client payload. `None` for non-chat records.
    pub prompt_tokens_router: Option<i64>,
    pub prompt_tokens_merged_tools: Option<i64>,
    pub prompt_tokens_client: Option<i64>,
    /// Media output URLs/metadata (D143); `None` for records without media output.
    pub media_output: Option<Value>,
}

impl RequestRow {
    pub const COLUMNS: &'static str = "id, started_at, finished_at, kind, wire_format, model, status, http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, error_code, error_message, attempts, tool_rounds, prompt_tokens_router, prompt_tokens_merged_tools, prompt_tokens_client, media_output";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(3)?;
        let wire_format: String = row.get(4)?;
        let status: String = row.get(6)?;
        let media_output: Option<String> = row.get(20)?;
        Ok(Self {
            id: row.get(0)?,
            started_at: row.get(1)?,
            finished_at: row.get(2)?,
            kind: enum_field(&kind, 3)?,
            wire_format: enum_field(&wire_format, 4)?,
            model: row.get(5)?,
            status: enum_field(&status, 6)?,
            http_status: row.get(7)?,
            latency_ms: row.get(8)?,
            tokens_in: row.get(9)?,
            tokens_out: row.get(10)?,
            cached_tokens_in: row.get(11)?,
            cost_usd: row.get(12)?,
            error_code: row.get(13)?,
            error_message: row.get(14)?,
            attempts: row.get(15)?,
            tool_rounds: row.get(16)?,
            prompt_tokens_router: row.get(17)?,
            prompt_tokens_merged_tools: row.get(18)?,
            prompt_tokens_client: row.get(19)?,
            media_output: opt_json_field(media_output, 20)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttemptRow {
    pub id: String,
    pub request_id: String,
    pub attempt_index: i64,
    pub kind: AttemptKind,
    pub plugin_id: Option<String>,
    pub provider_model: Option<String>,
    pub entry: Option<String>,
    pub status: AttemptStatus,
    pub http_status: Option<i64>,
    pub latency_ms: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cached_tokens_in: i64,
    pub cost_usd: f64,
    pub usage: Option<Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub started_at: i64,
}

impl AttemptRow {
    pub const COLUMNS: &'static str = "id, request_id, attempt_index, kind, plugin_id, provider_model, entry, status, http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, usage, error_code, error_message, started_at";

    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let kind: String = row.get(3)?;
        let status: String = row.get(7)?;
        let usage: Option<String> = row.get(14)?;
        Ok(Self {
            id: row.get(0)?,
            request_id: row.get(1)?,
            attempt_index: row.get(2)?,
            kind: enum_field(&kind, 3)?,
            plugin_id: row.get(4)?,
            provider_model: row.get(5)?,
            entry: row.get(6)?,
            status: enum_field(&status, 7)?,
            http_status: row.get(8)?,
            latency_ms: row.get(9)?,
            tokens_in: row.get(10)?,
            tokens_out: row.get(11)?,
            cached_tokens_in: row.get(12)?,
            cost_usd: row.get(13)?,
            usage: opt_json_field(usage, 14)?,
            error_code: row.get(15)?,
            error_message: row.get(16)?,
            started_at: row.get(17)?,
        })
    }
}

/// One element of a fallback chain (glossary "Target"; D91).
#[derive(Debug, Clone, PartialEq)]
pub struct TargetRow {
    pub plugin_id: String,
    pub plugin_key: String,
    pub surface: Surface,
    pub declared_name: String,
    pub sort_price: f64,
    /// Per-entry `timeout_ms` override from the descriptor (`None` = absent, D248).
    pub timeout_ms: Option<i64>,
}

/// One ranked `search_tool` result (data-shapes §6 `SearchItem`).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchRow {
    pub name: String,
    pub description: String,
    pub plugin_id: String,
    pub score: f64,
    pub price: Price,
    pub sort_price: f64,
}
