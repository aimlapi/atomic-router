//! Dynamic catalog snapshot for `aimlapi` (D147): maps the live
//! `GET /v1/models?include=pricing` rows (surface/price mapping, static baseline kept) and
//! the 979 `GET https://tools.aimlapi.com/v1/tools` Agent Tools (as
//! `aimlapi_tools_<slug>` `tool` entries with the `tools_run` schema) into
//! `/data/catalog.json`, written atomically by `sync()` and read by `describe()`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Value, json};

use crate::{provider_error, setting_nonempty, truncate};

pub(super) const CATALOG_TTL_S: u32 = 86_400;
pub(super) const SNAPSHOT_PATH: &str = "/data/catalog.json";
const SNAPSHOT_TMP_PATH: &str = "/data/catalog.json.tmp";
const SNAPSHOT_SCHEMA_VERSION: u64 = 1;

/// `aimlapi_tools_<slug>` entries (D147) run the Agent Tools `tools_run` semantics.
pub(super) const TOOL_ENTRY_PREFIX: &str = "aimlapi_tools_";

/// The `tools_run` input schema minus the `tool` id (the entry pins it).
pub(super) const DYNAMIC_TOOL_INPUT: &str = r#"{"type":"object","properties":{"input":{"type":"object","description":"Tool input object (schema from tools_search / tools_inspect)."},"max_cost_usd":{"type":"number","minimum":0},"wait_ms":{"type":"integer","minimum":0,"maximum":120000},"idempotency_key":{"type":"string"},"store_output":{"type":"boolean"},"prefer":{"type":"string"}},"required":["input"],"additionalProperties":true}"#;

fn surface_token(surface: Surface) -> &'static str {
    match surface {
        Surface::Chat => "chat",
        Surface::Realtime => "realtime",
        Surface::Decision => "decision",
        Surface::AudioTts => "audio_tts",
        Surface::AudioStt => "audio_stt",
        Surface::Embedding => "embedding",
        Surface::Tool => "tool",
        Surface::Media => "media",
    }
}

fn parse_surface(token: &str) -> Option<Surface> {
    match token {
        "chat" => Some(Surface::Chat),
        "realtime" => Some(Surface::Realtime),
        "decision" => Some(Surface::Decision),
        "audio_tts" => Some(Surface::AudioTts),
        "audio_stt" => Some(Surface::AudioStt),
        "embedding" => Some(Surface::Embedding),
        _ => None,
    }
}

fn price(rules: &[(&str, f64, f64)]) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: rules
            .iter()
            .map(|(measure, rate, per)| PriceRule {
                measure: (*measure).to_string(),
                rate: *rate,
                per: *per,
            })
            .collect(),
    }
}

fn tool_price() -> Price {
    price(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)])
}

/// Aimlapi rows for the standardized model surfaces; `None` for media-only endpoint types
/// (the six static media entries cover image/video/audio/OCR with a `model` argument).
fn row_surface(row_type: &str) -> Option<Surface> {
    match row_type {
        "openai/chat-completions"
        | "anthropic/messages"
        | "openai/responses/submit"
        | "anthropic/batches"
        | "anthropic/batches-cancel"
        | "anthropic/batches-status" => Some(Surface::Chat),
        "openai/embeddings" => Some(Surface::Embedding),
        "internal/decisions" => Some(Surface::Decision),
        "internal/text-to-speech" => Some(Surface::AudioTts),
        "internal/speech-to-text/submit" => Some(Surface::AudioStt),
        t if t.starts_with("realtime/") => Some(Surface::Realtime),
        _ => None,
    }
}

fn row_rank(row_type: &str) -> u8 {
    match row_type {
        "openai/chat-completions" => 0,
        "anthropic/messages" => 1,
        "openai/responses/submit" => 2,
        "anthropic/batches" => 3,
        "anthropic/batches-cancel" => 4,
        "anthropic/batches-status" => 5,
        _ => 6,
    }
}

fn unit_price(unit: &Value) -> Option<(f64, f64)> {
    let price = unit.get("price").and_then(Value::as_f64)?;
    let per = unit.get("per").and_then(Value::as_f64)?;
    if price.is_finite() && price >= 0.0 && per.is_finite() && per > 0.0 {
        Some((price, per))
    } else {
        None
    }
}

fn units(row: &Value) -> &[Value] {
    row.pointer("/pricing/units")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn is_token(unit: &Value) -> bool {
    unit.get("name").and_then(Value::as_str) == Some("token")
}

fn origin(unit: &Value) -> &str {
    unit.get("origin").and_then(Value::as_str).unwrap_or("")
}

fn author(unit: &Value) -> &str {
    unit.get("author").and_then(Value::as_str).unwrap_or("")
}

fn phase(unit: &Value) -> &str {
    unit.get("phase").and_then(Value::as_str).unwrap_or("")
}

fn unit_name(unit: &Value) -> &str {
    unit.get("name").and_then(Value::as_str).unwrap_or("")
}

fn first_token_price(row: &Value, predicate: impl Fn(&Value) -> bool) -> Option<(f64, f64)> {
    units(row)
        .iter()
        .filter(|unit| is_token(unit) && predicate(unit))
        .find_map(unit_price)
}

fn chat_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = first_token_price(row, |u| {
        origin(u) == "provided" && author(u) == "user" && phase(u) == "inference"
    }) {
        rules.push(("input_tokens", rate, per));
    }
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "cached") {
        rules.push(("cached_input_tokens", rate, per));
    }
    let output = first_token_price(row, |u| origin(u) == "generated" && phase(u) == "inference")
        .or_else(|| first_token_price(row, |u| origin(u) == "generated"));
    if let Some((rate, per)) = output {
        rules.push(("output_tokens", rate, per));
    }
    price(&rules)
}

fn embedding_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        rules.push(("input_tokens", rate, per));
    }
    price(&rules)
}

/// Decision requests are priced from the input token rate at the static baseline's
/// 50-token estimate (`liquid/d1.2`: $0.02/M → $0.000001 per request, D121).
fn decision_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        rules.push(("requests", rate * 50.0 / per, 1.0));
    }
    price(&rules)
}

fn second_unit(row: &Value) -> Option<(f64, f64)> {
    units(row)
        .iter()
        .filter(|unit| unit_name(unit) == "second")
        .find_map(unit_price)
}

/// TTS seconds: a `second` unit's rate, else the input token rate at the static
/// baseline's 6 text tokens per audio second (`openai/tts-1`: $0.015/1k → $0.00009/s).
fn tts_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = second_unit(row) {
        rules.push(("seconds", rate, per));
    } else if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        rules.push(("seconds", rate * 6.0 / per, 1.0));
    }
    price(&rules)
}

fn stt_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = second_unit(row) {
        rules.push(("seconds", rate, per));
    } else if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        rules.push(("seconds", rate * 6.0 / per, 1.0));
    }
    price(&rules)
}

/// Realtime seconds: a `second` unit's rate, else a blended token estimate at 30
/// tokens/second using the highest input and output token rates.
fn realtime_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = second_unit(row) {
        rules.push(("seconds", rate, per));
    } else {
        let max_of = |predicate: fn(&Value) -> bool| {
            units(row)
                .iter()
                .filter(|unit| is_token(unit) && predicate(unit))
                .filter_map(|unit| {
                    let (rate, per) = unit_price(unit)?;
                    Some(rate / per)
                })
                .fold(None::<f64>, |acc, value| {
                    Some(acc.map_or(value, |max| max.max(value)))
                })
        };
        let input = max_of(|u| origin(u) == "provided");
        let output = max_of(|u| origin(u) == "generated");
        if let (Some(input), Some(output)) = (input, output) {
            rules.push(("seconds", (input + output) * 30.0, 1.0));
        } else if let Some(rate) = input.or(output) {
            rules.push(("seconds", rate * 30.0, 1.0));
        }
    }
    price(&rules)
}

fn model_price(surface: Surface, row: &Value) -> Price {
    match surface {
        Surface::Chat => chat_price(row),
        Surface::Embedding => embedding_price(row),
        Surface::Decision => decision_price(row),
        Surface::AudioTts => tts_price(row),
        Surface::AudioStt => stt_price(row),
        Surface::Realtime => realtime_price(row),
        Surface::Tool | Surface::Media => price(&[]),
    }
}

fn chat_capabilities(row: &Value) -> Vec<String> {
    let description = row
        .pointer("/info/description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let has = |needle: &str| description.contains(needle);
    let mut capabilities = vec!["streaming".to_string()];
    if has("tool call") || has("tool use") || has("function calling") || has("tools") {
        capabilities.push("tools".to_string());
    }
    if has("vision") || has("image input") || has("image understanding") || has("images") {
        capabilities.push("vision".to_string());
    }
    if has("reason") || has("thinking") {
        capabilities.push("reasoning".to_string());
    }
    capabilities
}

/// Maps `GET /v1/models?include=pricing` to models: `(rows, unique_ids, models)`.
/// Each unique id yields one model per standardized surface it is served on; rows that are
/// media-only (image/video/audio-generation/OCR) have no standardized model surface and
/// are left to the static media entries.
pub(super) fn models_from_response(
    root: &Value,
) -> Result<(usize, usize, Vec<Model>), ProviderError> {
    let rows = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "models response has no data"))?;
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut best: BTreeMap<(String, String), (u8, Value)> = BTreeMap::new();
    for row in rows {
        let Some(id) = row
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        ids.insert(id.to_string());
        let row_type = row.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(surface) = row_surface(row_type) else {
            continue;
        };
        let key = (surface_token(surface).to_string(), id.to_string());
        let rank = row_rank(row_type);
        match best.get(&key) {
            Some((existing_rank, _)) if *existing_rank <= rank => {}
            _ => {
                best.insert(key, (rank, row.clone()));
            }
        }
    }
    let models = best
        .into_iter()
        .filter_map(|((surface_token, declared_name), (_, row))| {
            if declared_name.chars().count() > 128 {
                return None;
            }
            let surface = parse_surface(&surface_token)?;
            let capabilities = if surface == Surface::Chat {
                chat_capabilities(&row)
            } else {
                Vec::new()
            };
            Some(Model {
                declared_name,
                surface,
                capabilities,
                price: model_price(surface, &row),
                timeout_ms: None,
            })
        })
        .collect::<Vec<_>>();
    Ok((rows.len(), ids.len(), models))
}

fn usd_text(value: f64) -> String {
    if value == 0.0 {
        return "$0".to_string();
    }
    let text = format!("{value:.8}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    format!("${trimmed}")
}

fn tool_price_text(pricing: &Value) -> String {
    let kind = pricing.get("type").and_then(Value::as_str).unwrap_or("");
    let amount = pricing.get("amount_usd").and_then(Value::as_f64);
    match (kind, amount) {
        ("per_call", Some(amount)) => format!("{} per call", usd_text(amount)),
        ("per_unit", Some(amount)) => {
            let unit = pricing
                .get("unit")
                .and_then(Value::as_str)
                .unwrap_or("unit");
            let unit_price = pricing
                .get("unit_price_usd")
                .and_then(Value::as_f64)
                .unwrap_or(amount);
            format!("{} per {}", usd_text(unit_price), unit)
        }
        ("tiered", Some(amount)) => format!("from {} (tiered)", usd_text(amount)),
        (_, Some(amount)) => format!("{} per call", usd_text(amount)),
        (_, None) => "pricing passthrough (set max_cost_usd)".to_string(),
    }
}

fn normalize_slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_underscore = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

/// A mapped Agent Tools entry stored in the snapshot.
pub(super) struct SnapshotTool {
    pub(super) name: String,
    pub(super) tool_id: String,
    pub(super) description: String,
    pub(super) tags: Vec<String>,
}

/// Maps `GET https://tools.aimlapi.com/v1/tools` to snapshot tools.
pub(super) fn tools_from_response(root: &Value) -> Result<Vec<SnapshotTool>, ProviderError> {
    let items = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "tools response has no data"))?;
    let mut seen = BTreeSet::new();
    let mut tools = Vec::new();
    for item in items {
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let slug = normalize_slug(id);
        if slug.is_empty() {
            continue;
        }
        let mut name = format!("{TOOL_ENTRY_PREFIX}{slug}");
        if name.chars().count() > 128 {
            name = truncate(&name, 128);
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let raw_description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let pricing = item.get("pricing").cloned().unwrap_or(Value::Null);
        let price_text = tool_price_text(&pricing);
        let body = if raw_description.is_empty() {
            format!("Run Agent Tools tool `{id}` ({price_text}).")
        } else {
            format!(
                "{} (Agent Tools id: `{id}`; {price_text}).",
                truncate(&raw_description, 900)
            )
        };
        let mut tags = vec![
            "aimlapi".to_string(),
            "tools".to_string(),
            "agent-tools".to_string(),
        ];
        if let Some((provider, _)) = id.split_once('/')
            && !provider.is_empty()
        {
            tags.push(provider.to_ascii_lowercase());
        }
        if let Some(capabilities) = item.get("capability").and_then(Value::as_array) {
            for capability in capabilities.iter().filter_map(Value::as_str) {
                if !capability.is_empty() && !tags.iter().any(|tag| tag == capability) {
                    tags.push(capability.to_string());
                }
            }
        }
        tools.push(SnapshotTool {
            name,
            tool_id: id.to_string(),
            description: body,
            tags,
        });
    }
    Ok(tools)
}

fn model_to_json(model: &Model) -> Value {
    json!({
        "declared_name": model.declared_name,
        "surface": surface_token(model.surface),
        "capabilities": model.capabilities,
        "price": {
            "currency": model.price.currency,
            "rules": model.price.rules.iter().map(|rule| json!({
                "measure": rule.measure,
                "rate": rule.rate,
                "per": rule.per,
            })).collect::<Vec<_>>(),
        },
    })
}

fn tool_to_json(tool: &SnapshotTool) -> Value {
    json!({
        "name": tool.name,
        "tool_id": tool.tool_id,
        "description": tool.description,
        "tags": tool.tags,
    })
}

pub(super) fn snapshot_json(models: &[Model], tools: &[SnapshotTool]) -> Value {
    json!({
        "schema_version": SNAPSHOT_SCHEMA_VERSION,
        "models": models.iter().map(model_to_json).collect::<Vec<_>>(),
        "entries": tools.iter().map(tool_to_json).collect::<Vec<_>>(),
    })
}

fn valid_price_json(value: &Value) -> Option<Price> {
    let object = value.as_object()?;
    let currency = object.get("currency").and_then(Value::as_str)?;
    if currency != "USD" {
        return None;
    }
    let rules = object.get("rules").and_then(Value::as_array)?;
    let mut out = Vec::new();
    for rule in rules {
        let measure = rule.get("measure").and_then(Value::as_str)?;
        let rate = rule.get("rate").and_then(Value::as_f64)?;
        let per = rule.get("per").and_then(Value::as_f64)?;
        if measure.is_empty() || !rate.is_finite() || rate < 0.0 || !per.is_finite() || per <= 0.0 {
            return None;
        }
        out.push(PriceRule {
            measure: measure.to_string(),
            rate,
            per,
        });
    }
    Some(Price {
        currency: "USD".to_string(),
        rules: out,
    })
}

pub(super) fn models_from_snapshot(contents: &str) -> Vec<Model> {
    let Ok(root) = serde_json::from_str::<Value>(contents) else {
        return Vec::new();
    };
    if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return Vec::new();
    }
    let Some(items) = root.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let declared_name = item.get("declared_name")?.as_str()?.trim().to_string();
            if declared_name.is_empty() || declared_name.chars().count() > 128 {
                return None;
            }
            let surface = parse_surface(item.get("surface")?.as_str()?)?;
            let capabilities = item
                .get("capabilities")
                .and_then(Value::as_array)
                .map(|caps| {
                    caps.iter()
                        .filter_map(Value::as_str)
                        .filter(|cap| {
                            matches!(
                                *cap,
                                "streaming"
                                    | "tools"
                                    | "vision"
                                    | "reasoning"
                                    | "audio_in"
                                    | "audio_out"
                            )
                        })
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let price = valid_price_json(item.get("price")?)?;
            Some(Model {
                declared_name,
                surface,
                capabilities,
                price,
                timeout_ms: None,
            })
        })
        .collect()
}

pub(super) fn tools_from_snapshot(contents: &str) -> Vec<SnapshotTool> {
    let Ok(root) = serde_json::from_str::<Value>(contents) else {
        return Vec::new();
    };
    if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return Vec::new();
    }
    let Some(items) = root.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim().to_string();
            let tool_id = item.get("tool_id")?.as_str()?.trim().to_string();
            if name.is_empty()
                || name.chars().count() > 128
                || !name.starts_with(TOOL_ENTRY_PREFIX)
                || tool_id.is_empty()
            {
                return None;
            }
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let description = if description.is_empty() {
                format!("Run Agent Tools tool `{tool_id}`.")
            } else {
                description
            };
            let tags = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Some(SnapshotTool {
                name,
                tool_id,
                description,
                tags,
            })
        })
        .collect()
}

pub(super) fn entry_from_tool(tool: &SnapshotTool) -> Entry {
    Entry {
        kind: EntryKind::Tool,
        manifest: Manifest {
            name: tool.name.clone(),
            description: tool.description.clone(),
            input_schema: DYNAMIC_TOOL_INPUT.to_string(),
            output_schema: None,
            tags: tool.tags.clone(),
            price: tool_price(),
            timeout_ms: None,
        },
    }
}

fn read_snapshot_at(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub(super) fn snapshot_entries() -> Vec<Entry> {
    match read_snapshot_at(Path::new(SNAPSHOT_PATH)) {
        Some(contents) => tools_from_snapshot(&contents)
            .iter()
            .map(entry_from_tool)
            .collect(),
        None => Vec::new(),
    }
}

pub(super) fn snapshot_models() -> Vec<Model> {
    match read_snapshot_at(Path::new(SNAPSHOT_PATH)) {
        Some(contents) => models_from_snapshot(&contents),
        None => Vec::new(),
    }
}

pub(super) fn tool_id_from_snapshot(contents: &str, entry: &str) -> Option<String> {
    tools_from_snapshot(contents)
        .into_iter()
        .find(|tool| tool.name == entry)
        .map(|tool| tool.tool_id)
}

/// The Agent Tools id behind an `aimlapi_tools_<slug>` entry, from the snapshot.
pub(super) fn tool_id_for_entry(entry: &str) -> Option<String> {
    let contents = read_snapshot_at(Path::new(SNAPSHOT_PATH))?;
    tool_id_from_snapshot(&contents, entry)
}

fn write_atomic(path: &str, tmp: &str, bytes: &[u8]) -> Result<(), ProviderError> {
    std::fs::write(tmp, bytes)
        .map_err(|error| provider_error(500, "io_error", format!("write {tmp}: {error}")))?;
    std::fs::rename(tmp, path)
        .map_err(|error| provider_error(500, "io_error", format!("rename {tmp}: {error}")))
}

fn check_status(url: &str, response: &host_api::HttpResponse) -> Result<(), ProviderError> {
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    let error = crate::upstream_http_error(response.status, &response.body);
    Err(provider_error(
        error.status,
        &error.code,
        format!("GET {url}: {}", error.message),
    ))
}

fn get_json(url: &str, api_key: &str) -> Result<Value, ProviderError> {
    let response = crate::http_get_json(url, api_key)?;
    check_status(url, &response)?;
    serde_json::from_slice(&response.body)
        .map_err(|error| provider_error(502, "upstream_error", format!("GET {url}: {error}")))
}

/// `sync()`: fetch both live lists and write `/data/catalog.json` atomically. Without an
/// `api_key` it is a no-op `ok` leaving the snapshot unchanged (D147).
pub(super) fn sync(api_key: &str) -> Result<(), ProviderError> {
    let base_url = setting_nonempty("base_url")
        .unwrap_or_else(|| crate::DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let tools_base_url = setting_nonempty("tools_base_url")
        .unwrap_or_else(|| crate::DEFAULT_TOOLS_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let models_url = format!("{base_url}/models?include=pricing");
    let models_response = get_json(&models_url, api_key)?;
    let tools_url = format!("{tools_base_url}/v1/tools");
    let tools_response = get_json(&tools_url, api_key)?;
    let (_, _, models) = models_from_response(&models_response)?;
    let tools = tools_from_response(&tools_response)?;
    let snapshot = snapshot_json(&models, &tools);
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    write_atomic(SNAPSHOT_PATH, SNAPSHOT_TMP_PATH, &bytes)
}

/// Runs `run` only when a non-blank remembered key exists; otherwise a keyless no-op `ok`
/// without network and the snapshot is left unchanged (D147).
pub(super) fn sync_with_key(
    api_key: Option<&str>,
    run: impl FnOnce(&str) -> Result<(), ProviderError>,
) -> Result<SyncReport, ProviderError> {
    match api_key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(api_key) => {
            run(api_key)?;
            Ok(SyncReport { message: None })
        }
        None => Ok(SyncReport { message: None }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_rows_to_standardized_models_and_prices() {
        let response = json!({
            "data": [
                {
                    "id": "aimlapi/chat-vision",
                    "type": "anthropic/messages",
                    "info": {"description": "A reasoning model with vision and tool calls."},
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.5, "per": 1000000},
                        {"name": "token", "measure": "output", "origin": "cached", "author": "user", "phase": "inference", "price": 0.1, "per": 1000000},
                        {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "price": 2.0, "per": 1000000}
                    ]}
                },
                {
                    "id": "aimlapi/chat-vision",
                    "type": "openai/chat-completions",
                    "info": {"description": "A reasoning model with vision and tool calls."},
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.4, "per": 1000000},
                        {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "price": 1.6, "per": 1000000}
                    ]}
                },
                {
                    "id": "openai/embed",
                    "type": "openai/embeddings",
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.02, "per": 1000000}
                    ]}
                },
                {
                    "id": "liquid/d1.2",
                    "type": "internal/decisions",
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.02, "per": 1000000}
                    ]}
                },
                {
                    "id": "openai/tts-1",
                    "type": "internal/text-to-speech",
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.015, "per": 1000}
                    ]}
                },
                {
                    "id": "deepgram/whisper-tiny",
                    "type": "internal/speech-to-text/submit",
                    "pricing": {"units": [
                        {"name": "second", "measure": "computation", "origin": "generated", "author": "model", "phase": "inference", "price": 0.000055, "per": 1}
                    ]}
                },
                {
                    "id": "openai/gpt-realtime",
                    "type": "realtime/openai-realtime",
                    "pricing": {"units": [
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 10.0, "per": 1000000},
                        {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "price": 20.0, "per": 1000000}
                    ]}
                },
                {
                    "id": "bytedance/video-only",
                    "type": "internal/video-generations/submit",
                    "pricing": {"units": []}
                }
            ]
        });
        let (rows, unique_ids, models) = models_from_response(&response).expect("maps");
        assert_eq!(rows, 8);
        assert_eq!(unique_ids, 7);
        assert_eq!(models.len(), 6);
        assert!(
            models
                .iter()
                .all(|model| model.declared_name != "bytedance/video-only")
        );
        let chat = models
            .iter()
            .find(|model| model.declared_name == "aimlapi/chat-vision")
            .expect("chat");
        assert_eq!(chat.surface, Surface::Chat);
        assert_eq!(
            chat.capabilities,
            vec!["streaming", "tools", "vision", "reasoning"]
        );
        let rule = |model: &Model, measure: &str| {
            model
                .price
                .rules
                .iter()
                .find(|rule| rule.measure == measure)
                .map(|rule| (rule.rate, rule.per))
        };
        assert_eq!(rule(chat, "input_tokens"), Some((0.4, 1_000_000.0)));
        assert_eq!(rule(chat, "output_tokens"), Some((1.6, 1_000_000.0)));
        let embedding = models
            .iter()
            .find(|model| model.surface == Surface::Embedding)
            .expect("embedding");
        assert_eq!(rule(embedding, "input_tokens"), Some((0.02, 1_000_000.0)));
        let decision = models
            .iter()
            .find(|model| model.surface == Surface::Decision)
            .expect("decision");
        let (rate, per) = rule(decision, "requests").expect("requests");
        assert!((rate * 1_000_000.0 / per - 1.0).abs() < 1e-9);
        let tts = models
            .iter()
            .find(|model| model.surface == Surface::AudioTts)
            .expect("tts");
        let (rate, per) = rule(tts, "seconds").expect("seconds");
        assert!((rate / per - 0.00009).abs() < 1e-12);
        let stt = models
            .iter()
            .find(|model| model.surface == Surface::AudioStt)
            .expect("stt");
        assert_eq!(rule(stt, "seconds"), Some((0.000055, 1.0)));
        let realtime = models
            .iter()
            .find(|model| model.surface == Surface::Realtime)
            .expect("realtime");
        let (rate, per) = rule(realtime, "seconds").expect("seconds");
        assert!((rate / per - 0.0009).abs() < 1e-9);
    }

    #[test]
    fn maps_tools_to_aimlapi_tools_entries() {
        let response = json!({
            "data": [
                {
                    "id": "accuweather/list-cities",
                    "name": "accuweather__list_cities",
                    "description": "List cities by country code.",
                    "kind": "snapshot",
                    "capability": [],
                    "pricing": {"type": "per_call", "amount_usd": 0.013, "basis": "exact"}
                },
                {
                    "id": "dataforseo/labs/keyword-ideas",
                    "description": "Keyword ideas.",
                    "pricing": {"type": "passthrough", "amount_usd": null, "basis": "unknown"}
                }
            ]
        });
        let tools = tools_from_response(&response).expect("maps");
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "aimlapi_tools_accuweather_list_cities");
        assert_eq!(tools[0].tool_id, "accuweather/list-cities");
        assert!(tools[0].description.contains("accuweather/list-cities"));
        assert!(tools[0].description.contains("$0.013 per call"));
        assert!(tools[0].tags.contains(&"accuweather".to_string()));
        assert_eq!(tools[1].name, "aimlapi_tools_dataforseo_labs_keyword_ideas");
        assert!(tools[1].description.contains("passthrough"));
        let entry = entry_from_tool(&tools[0]);
        assert_eq!(entry.kind, EntryKind::Tool);
        assert_eq!(entry.manifest.name, "aimlapi_tools_accuweather_list_cities");
        assert_eq!(entry.manifest.input_schema, DYNAMIC_TOOL_INPUT);
        let schema: Value = serde_json::from_str(DYNAMIC_TOOL_INPUT).expect("schema");
        assert_eq!(schema["required"], json!(["input"]));
        assert!(schema["properties"].get("tool").is_none());
    }

    #[test]
    fn snapshot_round_trips_and_absent_or_malformed_is_empty() {
        let response = json!({"data": [{
            "id": "aimlapi/chat",
            "type": "openai/chat-completions",
            "info": {"description": "chat"},
            "pricing": {"units": [
                {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 1.0, "per": 1000000},
                {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "price": 2.0, "per": 1000000}
            ]}
        }]});
        let (_, _, models) = models_from_response(&response).expect("models");
        let tools = tools_from_response(&json!({"data": [{
            "id": "accuweather/list-cities",
            "description": "List cities.",
            "pricing": {"type": "per_call", "amount_usd": 0.013}
        }]}))
        .expect("tools");
        let snapshot = snapshot_json(&models, &tools);
        let encoded = serde_json::to_string(&snapshot).expect("serialize");
        let round_models = models_from_snapshot(&encoded);
        assert_eq!(round_models.len(), 1);
        assert_eq!(round_models[0].declared_name, "aimlapi/chat");
        let round_tools = tools_from_snapshot(&encoded);
        assert_eq!(round_tools.len(), 1);
        assert_eq!(round_tools[0].tool_id, "accuweather/list-cities");
        assert_eq!(
            tool_id_from_snapshot(&encoded, "aimlapi_tools_accuweather_list_cities").as_deref(),
            Some("accuweather/list-cities")
        );
        assert!(tool_id_from_snapshot(&encoded, "aimlapi_tools_missing").is_none());

        assert!(models_from_snapshot("not json").is_empty());
        assert!(tools_from_snapshot(r#"{"schema_version":99,"entries":[]}"#).is_empty());
        assert!(models_from_snapshot(r#"{"schema_version":1,"models":[]}"#).is_empty());
        // A temp file round-trip through the atomic writer.
        let dir = std::env::temp_dir().join(format!("aimlapi-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        write_atomic(
            path.to_str().expect("path"),
            tmp.to_str().expect("tmp"),
            encoded.as_bytes(),
        )
        .expect("write");
        let read = read_snapshot_at(&path).expect("read");
        assert_eq!(tools_from_snapshot(&read).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_without_key_is_a_noop_ok() {
        let report = sync_with_key(None, |_| panic!("keyless sync must not hit the network"))
            .expect("keyless sync is ok");
        assert!(report.message.is_none());
        let report = sync_with_key(Some("   "), |_| panic!("blank key is keyless"))
            .expect("blank key is ok");
        assert!(report.message.is_none());
        let report = sync_with_key(Some(" key "), |key| {
            assert_eq!(key, "key");
            Ok(())
        })
        .expect("keyed sync");
        assert!(report.message.is_none());
    }

    #[test]
    fn snapshot_derived_helpers_keep_names_bounded() {
        let long = "a".repeat(140);
        let name = format!("{TOOL_ENTRY_PREFIX}{}", normalize_slug(&long));
        let truncated = truncate(&name, 128);
        assert!(truncated.chars().count() <= 129);
        assert_eq!(
            normalize_slug("accuweather/list-cities"),
            "accuweather_list_cities"
        );
        assert_eq!(normalize_slug("a//b  c"), "a_b_c");
    }
}
