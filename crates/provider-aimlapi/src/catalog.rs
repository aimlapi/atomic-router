//! Dynamic catalog snapshot v2 for `aimlapi` (D290–D293, D303).
//!
//! `sync()` fetches `GET /v1/models?include=pricing,modalities,capabilities`, the Agent
//! Tools list `GET tools.aimlapi.com/v1/tools`, the per-media docsJson schema and the
//! per-tool `POST /v1/tools/inspect` input schema, and writes `/data/catalog.json`
//! atomically. Snapshot schema v2 stores 448 standardized models, 371 per-model media
//! entries and 968 per-tool entries with their compacted schemas, listed price + `usd`
//! rules and pinned invocation metadata (flow + model id / tool id). A per-item schema
//! cache (list fingerprint + refresh timestamp) lets repeat syncs refresh only a bounded
//! batch of cached schemas while unchanged entries reuse the cached schema. v1/malformed
//! snapshots yield the static baseline (no error).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

use crate::schema::{
    CompactOptions, MAX_SCHEMA_BYTES, compact_output_schema, finalize_schema, generic_schema,
    normalized_mcp_chars, sha256_hex, slug_media, slug_tool,
};
use crate::{provider_error, setting_nonempty};

pub(super) const CATALOG_TTL_S: u32 = 86_400;
pub(super) const SNAPSHOT_PATH: &str = "/data/catalog.json";
const SNAPSHOT_TMP_PATH: &str = "/data/catalog.json.tmp";
const SNAPSHOT_SCHEMA_VERSION: u64 = 2;

/// `aimlapi_tools_<slug>` entries (D147, D291) run the Agent Tools `tools_run` semantics.
pub(super) const TOOL_ENTRY_PREFIX: &str = "aimlapi_tools_";
const MEDIA_ENTRY_PREFIX: &str = "aimlapi_";
const MEDIA_NAME_MAX_CHARS: usize = 100;
const TOOL_NAME_MAX_CHARS: usize = 128;

/// Bounded schema-refresh windows per sync for unchanged cached entries (D292 steady
/// state): repeat syncs stay fast while upstream schema drift is picked up over time.
const MEDIA_CACHE_REFRESH_LIMIT: usize = 24;
const TOOL_CACHE_REFRESH_LIMIT: usize = 32;

/// Keyless sync (no `api_key`) still fetches the public models/tools lists and public
/// docsJson schemas, but bounds the docsJson phase so a keyless sync stays inside the
/// 180 s conformance sync budget even with a cold schema cache (D312); a keyed sync has
/// the full 45 min `sync_ms` budget.
const KEYLESS_SCHEMA_BUDGET_MS: u64 = 90_000;

const MAX_TIMEOUT_MS: u64 = 2_592_000_000;
const MAX_NAME_CHARS: usize = 128;
const MAX_TAGS: usize = 16;

/// Appends the `schema_unavailable` tag when the schema fell back to the generic one,
/// reserving a slot so the marker is never the tag truncated at `MAX_TAGS` (D336).
fn push_unavailable_tag(tags: &mut Vec<String>, unavailable: bool) {
    if unavailable && !tags.iter().any(|tag| tag == "schema_unavailable") {
        if tags.len() >= MAX_TAGS {
            tags.truncate(MAX_TAGS - 1);
        }
        tags.push("schema_unavailable".to_string());
    }
}
const MAX_TAG_CHARS: usize = 64;
const MAX_PRICE_RULES: usize = 64;
const MAX_MODELS: usize = 8_192;
const MAX_ENTRIES: usize = 8_192;

const RUNTIME_CONTROLS: &[&str] = &[
    "input",
    "max_cost_usd",
    "idempotency_key",
    "wait_ms",
    "store_output",
    "prefer",
];

/// The 3D ids served on `openai/image-generations` (D278, D295).
pub(super) fn is_3d_model(id: &str) -> bool {
    matches!(
        id,
        "meshy/meshy-6-image-to-3d" | "meshy/v6/image-to-3d" | "magic/image-to-3d"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MediaFlow {
    ImageGenerate,
    ImageEdit,
    VideoGenerate,
    AudioGenerate,
    AudioPreprocess,
    Ocr,
    VideoMask,
}

impl MediaFlow {
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::ImageGenerate => "image_generate",
            Self::ImageEdit => "image_edit",
            Self::VideoGenerate => "video_generate",
            Self::AudioGenerate => "audio_generate",
            Self::AudioPreprocess => "audio_preprocess",
            Self::Ocr => "ocr",
            Self::VideoMask => "video_mask",
        }
    }

    pub(super) fn parse(token: &str) -> Option<Self> {
        match token {
            "image_generate" => Some(Self::ImageGenerate),
            "image_edit" => Some(Self::ImageEdit),
            "video_generate" => Some(Self::VideoGenerate),
            "audio_generate" => Some(Self::AudioGenerate),
            "audio_preprocess" => Some(Self::AudioPreprocess),
            "ocr" => Some(Self::Ocr),
            "video_mask" => Some(Self::VideoMask),
            _ => None,
        }
    }

    fn from_row_type(row_type: &str) -> Option<Self> {
        match row_type {
            "openai/image-generations" => Some(Self::ImageGenerate),
            "openai/image-editing" => Some(Self::ImageEdit),
            "internal/video-generations/submit" => Some(Self::VideoGenerate),
            "internal/audio-generations/submit" => Some(Self::AudioGenerate),
            "internal/audio-generations/preprocess" => Some(Self::AudioPreprocess),
            "internal/optical-character-recognition" => Some(Self::Ocr),
            "internal/video-masks" => Some(Self::VideoMask),
            _ => None,
        }
    }

    /// Entry `timeout_ms` per D295 (poll budget is derived from it minus the 15 s margin).
    pub(super) fn timeout_ms(self, model_id: &str) -> u64 {
        match self {
            Self::VideoGenerate => 1_800_000,
            Self::AudioGenerate => 900_000,
            Self::ImageGenerate if is_3d_model(model_id) => 600_000,
            _ => 300_000,
        }
    }

    /// Flows whose upstream response carries `meta.usage.usd_spent` (D294).
    fn returns_usd(self) -> bool {
        !matches!(self, Self::AudioPreprocess | Self::VideoMask)
    }

    fn kind_tag(self, model_id: &str) -> &'static str {
        match self {
            Self::ImageGenerate if is_3d_model(model_id) => "3d",
            Self::ImageGenerate => "image",
            Self::ImageEdit => "edit",
            Self::VideoGenerate => "video",
            Self::AudioGenerate | Self::AudioPreprocess => "audio",
            Self::Ocr => "ocr",
            Self::VideoMask => "mask",
        }
    }
}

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

fn push_rule(
    rules: &mut Vec<(&'static str, f64, f64)>,
    measure: &'static str,
    rate: f64,
    per: f64,
) {
    if rate.is_finite() && rate >= 0.0 && per.is_finite() && per > 0.0 {
        rules.push((measure, rate, per));
    }
}

/// Aimlapi rows for the standardized model surfaces; `None` for media-only endpoint types
/// (the 371 per-model media entries cover image/video/audio/OCR) and for `batches*`,
/// which are skipped (D290).
fn row_surface(row_type: &str) -> Option<Surface> {
    match row_type {
        "openai/chat-completions" | "anthropic/messages" | "openai/responses/submit" => {
            Some(Surface::Chat)
        }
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
        _ => 3,
    }
}

fn units(row: &Value) -> &[Value] {
    row.pointer("/pricing/units")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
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

fn unit_content(unit: &Value) -> &str {
    unit.get("content").and_then(Value::as_str).unwrap_or("")
}

fn is_text_content(unit: &Value) -> bool {
    matches!(unit_content(unit), "" | "text")
}

fn first_token_price(row: &Value, predicate: impl Fn(&Value) -> bool) -> Option<(f64, f64)> {
    units(row)
        .iter()
        .filter(|unit| is_token(unit) && predicate(unit))
        .find_map(unit_price)
}

fn rate_of(price: &Option<(f64, f64)>) -> Option<f64> {
    price.map(|(rate, per)| rate / per)
}

fn different_rate(a: Option<(f64, f64)>, b: Option<(f64, f64)>) -> bool {
    match (rate_of(&a), rate_of(&b)) {
        (Some(a), Some(b)) => (a - b).abs() > 1e-15,
        _ => false,
    }
}

/// Chat pricing (D294, D303): base input/cached/output, cache writes (`cache_write`,
/// `cache_write_1h`), reasoning tokens when the reasoning rate differs, content-specific
/// input/output token rates when they differ from text, and server-tool `call_<tag>`
/// rates (tagged units; untagged `call` units map to `call_tool`).
fn chat_price(row: &Value) -> Price {
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    let input = first_token_price(row, |u| {
        origin(u) == "provided"
            && author(u) == "user"
            && phase(u) == "inference"
            && is_text_content(u)
    })
    .or_else(|| {
        first_token_price(row, |u| {
            origin(u) == "provided" && author(u) == "user" && phase(u) == "inference"
        })
    });
    if let Some((rate, per)) = input {
        push_rule(&mut rules, "input_tokens", rate, per);
    }
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "cached") {
        push_rule(&mut rules, "cached_input_tokens", rate, per);
    }
    let output = first_token_price(row, |u| {
        origin(u) == "generated" && phase(u) == "inference" && is_text_content(u)
    })
    .or_else(|| first_token_price(row, |u| origin(u) == "generated" && phase(u) == "inference"))
    .or_else(|| first_token_price(row, |u| origin(u) == "generated"));
    if let Some((rate, per)) = output {
        push_rule(&mut rules, "output_tokens", rate, per);
    }
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "cache_write") {
        push_rule(&mut rules, "cache_write_tokens", rate, per);
    }
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "cache_write_1h") {
        push_rule(&mut rules, "cache_write_1h_tokens", rate, per);
    }
    if let Some((rate, per)) = first_token_price(row, |u| {
        origin(u) == "generated" && phase(u) == "reasoning" && is_text_content(u)
    }) && different_rate(Some((rate, per)), output)
    {
        push_rule(&mut rules, "reasoning_tokens", rate, per);
    }
    // Content-specific token rates when they differ from the text base rate.
    for (content, measure) in [("audio", "audio_input_tokens"), ("image", "image_tokens")] {
        let content_price = first_token_price(row, |u| {
            origin(u) == "provided"
                && author(u) == "user"
                && phase(u) == "inference"
                && unit_content(u) == content
        });
        if different_rate(content_price, input)
            && let Some((rate, per)) = content_price
        {
            push_rule(&mut rules, measure, rate, per);
        }
    }
    for (content, measure) in [
        ("audio", "audio_output_tokens"),
        ("image", "image_output_tokens"),
    ] {
        let content_price = first_token_price(row, |u| {
            origin(u) == "generated" && phase(u) == "inference" && unit_content(u) == content
        });
        if different_rate(content_price, output)
            && let Some((rate, per)) = content_price
        {
            push_rule(&mut rules, measure, rate, per);
        }
    }
    // Server-tool call units: `call_<slug(tag.name)>`, untagged → `call_tool`.
    let mut call_measures: BTreeSet<String> = BTreeSet::new();
    for unit in units(row).iter().filter(|u| unit_name(u) == "call") {
        let Some((rate, per)) = unit_price(unit) else {
            continue;
        };
        let slug = unit
            .pointer("/tag/name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(slug_tool)
            .filter(|slug| !slug.is_empty())
            .unwrap_or_else(|| "tool".to_string());
        let measure = format!("call_{slug}");
        if call_measures.insert(measure.clone()) {
            let measure: &'static str = Box::leak(measure.into_boxed_str());
            push_rule(&mut rules, measure, rate, per);
        }
    }
    price(&rules)
}

fn embedding_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        push_rule(&mut rules, "input_tokens", rate, per);
    }
    price(&rules)
}

/// Decision pricing (D294): actual input tokens at the provided rate, generated tokens
/// at the generated rate (0 for all 12 rows); a `requests` rule only when the catalog
/// prices a request unit.
fn decision_price(row: &Value) -> Price {
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        push_rule(&mut rules, "input_tokens", rate, per);
    }
    if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "generated") {
        push_rule(&mut rules, "output_tokens", rate, per);
    }
    if let Some((rate, per)) = units(row)
        .iter()
        .filter(|u| matches!(unit_name(u), "request" | "requests"))
        .find_map(unit_price)
    {
        push_rule(&mut rules, "requests", rate, per);
    }
    price(&rules)
}

fn second_unit(row: &Value) -> Option<(f64, f64)> {
    units(row)
        .iter()
        .filter(|unit| unit_name(unit) == "second")
        .find_map(unit_price)
}

/// The default variant (`when: {}`) when present, else the minimum priced variant.
fn default_or_min_variant(row: &Value) -> Option<(String, f64, f64)> {
    let variants = row.pointer("/pricing/variants").and_then(Value::as_array)?;
    let mut chosen: Option<(String, f64, f64)> = None;
    for variant in variants {
        let Some(price) = variant.get("price").and_then(Value::as_f64) else {
            continue;
        };
        let per = variant.get("per").and_then(Value::as_f64).unwrap_or(1.0);
        if !price.is_finite() || price < 0.0 || !per.is_finite() || per <= 0.0 {
            continue;
        }
        let unit = variant
            .get("unit")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let is_default = variant
            .get("when")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty);
        if is_default {
            return Some((unit, price, per));
        }
        match &chosen {
            Some((_, best, _)) if *best <= price => {}
            _ => chosen = Some((unit, price, per)),
        }
    }
    chosen
}

/// TTS pricing (D294): `seconds` from a `second` unit, else the provided token rate at
/// 6 text tokens per audio second; plus `usd:1/1` for the JSON `/v1/tts` actual cost.
fn tts_price(row: &Value) -> Price {
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    if let Some((rate, per)) = second_unit(row) {
        push_rule(&mut rules, "seconds", rate, per);
    } else if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        push_rule(&mut rules, "seconds", rate * 6.0 / per, 1.0);
    }
    rules.push(("usd", 1.0, 1.0));
    price(&rules)
}

/// STT pricing (D294): `seconds` from a `second` unit (units, or the default/min
/// variant when the unit price is null), else the provided token rate × 6 tokens/s,
/// else the generated token rate × 6; plus `usd:1/1` for the final poll's `usd_spent`.
fn stt_price(row: &Value) -> Price {
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    let mut seconds = second_unit(row);
    if seconds.is_none()
        && let Some((unit, rate, per)) = default_or_min_variant(row)
        && unit == "second"
    {
        seconds = Some((rate, per));
    }
    if let Some((rate, per)) = seconds {
        push_rule(&mut rules, "seconds", rate, per);
    } else if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "provided") {
        push_rule(&mut rules, "seconds", rate * 6.0 / per, 1.0);
    } else if let Some((rate, per)) = first_token_price(row, |u| origin(u) == "generated") {
        push_rule(&mut rules, "seconds", rate * 6.0 / per, 1.0);
    }
    rules.push(("usd", 1.0, 1.0));
    price(&rules)
}

/// Realtime pricing (D294): `seconds` from a `second` unit, else the documented 30
/// tokens/second blend over the highest input and output token rates. The x-ai `call`
/// unit is dropped (documented).
fn realtime_price(row: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some((rate, per)) = second_unit(row) {
        push_rule(&mut rules, "seconds", rate, per);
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
            push_rule(&mut rules, "seconds", (input + output) * 30.0, 1.0);
        } else if let Some(rate) = input.or(output) {
            push_rule(&mut rules, "seconds", rate * 30.0, 1.0);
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

fn has_capability(row: &Value, name: &str) -> bool {
    row.get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|caps| caps.iter().any(|cap| cap.as_str() == Some(name)))
}

fn has_modality(row: &Value, direction: &str, name: &str) -> bool {
    row.pointer(&format!("/modalities/{direction}"))
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(name)))
}

/// Capabilities from catalog fields (D290, closed set and fixed order): `streaming`,
/// `tools`, `vision` (input image), `reasoning`, `audio_in` (input audio), `audio_out`
/// (output audio).
fn capabilities_from_row(row: &Value) -> Vec<String> {
    let mut caps = Vec::new();
    if has_capability(row, "streaming") {
        caps.push("streaming".to_string());
    }
    if has_capability(row, "tools") {
        caps.push("tools".to_string());
    }
    if has_modality(row, "input", "image") {
        caps.push("vision".to_string());
    }
    if has_capability(row, "reasoning") {
        caps.push("reasoning".to_string());
    }
    if has_modality(row, "input", "audio") {
        caps.push("audio_in".to_string());
    }
    if has_modality(row, "output", "audio") {
        caps.push("audio_out".to_string());
    }
    caps
}

/// Maps `GET /v1/models?include=pricing,modalities,capabilities` to models: `(rows,
/// unique_ids, models)`. One `Model` row per `(surface, declared_name)` (448 rows / 447
/// ids); chat picks `chat-completions` > `messages` > `responses/submit`; `batches*`
/// rows are skipped; aliases are not rows.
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
            if declared_name.chars().count() > MAX_NAME_CHARS {
                return None;
            }
            let surface = parse_surface(&surface_token)?;
            Some(Model {
                declared_name,
                surface,
                capabilities: capabilities_from_row(&row),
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

fn tokens_per_text(per: f64) -> String {
    if per == 1_000_000.0 {
        "1M tokens".to_string()
    } else if per == 1_000.0 {
        "1k tokens".to_string()
    } else {
        format!("{per} tokens")
    }
}

#[derive(Debug, Clone)]
struct ListedPrice {
    measure: &'static str,
    rate: f64,
    per: f64,
    from: bool,
}

impl ListedPrice {
    fn text(&self) -> String {
        let base = match self.measure {
            "calls" => {
                if self.per == 1.0 {
                    format!("{} per generation", usd_text(self.rate))
                } else {
                    format!("{} per {} generations", usd_text(self.rate), self.per)
                }
            }
            "seconds" => {
                if self.per == 1.0 {
                    format!("{} per second", usd_text(self.rate))
                } else {
                    format!("{} per {} seconds", usd_text(self.rate), self.per)
                }
            }
            "megapixels" => format!("{} per megapixel", usd_text(self.rate)),
            "pages" => format!("{} per page", usd_text(self.rate)),
            "tokens" => format!("{} per {}", usd_text(self.rate), tokens_per_text(self.per)),
            other => format!("{} per {other}", usd_text(self.rate)),
        };
        if self.from {
            format!("from {base}")
        } else {
            base
        }
    }
}

fn listed_from_unit(name: &str, rate: f64, per: f64, from: bool) -> Option<ListedPrice> {
    let measure = match name {
        "generation" | "payload" | "credit" | "image" | "request" => "calls",
        "second" | "seconds" => "seconds",
        "megapixel" | "megapixels" => "megapixels",
        "page" | "pages" => "pages",
        "token" | "tokens" => "tokens",
        _ => return None,
    };
    Some(ListedPrice {
        measure,
        rate,
        per,
        from,
    })
}

/// The listed media price (D294): fixed/unit rows → first positive priced known unit
/// (else a free zero unit), variants → default branch when present else the minimum
/// variant, variable rows → unit rule else `None`.
fn media_listed_price(pricing: &Value) -> Option<ListedPrice> {
    let row = json!({"pricing": pricing});
    if let Some((unit, rate, per)) = default_or_min_variant(&row) {
        return listed_from_unit(&unit, rate, per, true);
    }
    let mut zero: Option<ListedPrice> = None;
    for unit in pricing
        .get("units")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = unit.get("name").and_then(Value::as_str).unwrap_or("");
        let Some((rate, per)) = unit_price(unit) else {
            continue;
        };
        let Some(listed) = listed_from_unit(name, rate, per, false) else {
            continue;
        };
        if rate > 0.0 {
            return Some(listed);
        }
        if zero.is_none() {
            zero = Some(listed);
        }
    }
    zero
}

fn media_price(pricing: &Value, flow: MediaFlow) -> (Price, Option<ListedPrice>) {
    let listed = media_listed_price(pricing);
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    if let Some(listed) = &listed {
        push_rule(&mut rules, listed.measure, listed.rate, listed.per);
    }
    if flow.returns_usd() {
        rules.push(("usd", 1.0, 1.0));
    }
    (price(&rules), listed)
}

fn media_price_text(listed: Option<&ListedPrice>, flow: MediaFlow) -> String {
    match listed {
        Some(listed) => listed.text(),
        None if flow.returns_usd() => "price variable; billed by upstream usd".to_string(),
        None => "price unknown".to_string(),
    }
}

fn tool_price_text(pricing: &Value) -> String {
    let kind = pricing.get("type").and_then(Value::as_str).unwrap_or("");
    let amount = pricing.get("amount_usd").and_then(Value::as_f64);
    let requires = pricing
        .get("requires_max_cost")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let suffix = if requires {
        "; requires max_cost_usd"
    } else {
        ""
    };
    match (kind, amount) {
        ("per_call", Some(amount)) => {
            if amount == 0.0 {
                "free".to_string()
            } else {
                format!("per call {}{suffix}", usd_text(amount))
            }
        }
        ("per_unit", _) => {
            let unit = pricing
                .get("unit")
                .and_then(Value::as_str)
                .unwrap_or("unit");
            let unit_price = pricing
                .get("unit_price_usd")
                .and_then(Value::as_f64)
                .or(amount)
                .unwrap_or(0.0);
            match amount {
                Some(amount) => format!(
                    "unit price {} per {unit}; min request {}{suffix}",
                    usd_text(unit_price),
                    usd_text(amount)
                ),
                None => format!("unit price {} per {unit}{suffix}", usd_text(unit_price)),
            }
        }
        ("tiered", _) => {
            let min = pricing
                .get("min_usd")
                .and_then(Value::as_f64)
                .or(amount)
                .unwrap_or(0.0);
            let max = pricing.get("max_usd").and_then(Value::as_f64);
            match max {
                Some(max) => format!("from {} (max {}){suffix}", usd_text(min), usd_text(max)),
                None => format!("from {}{suffix}", usd_text(min)),
            }
        }
        ("passthrough", _) => format!("pricing passthrough{suffix}"),
        (_, Some(amount)) => format!("per call {}{suffix}", usd_text(amount)),
        (_, None) => format!("pricing passthrough{suffix}"),
    }
}

fn tool_price(pricing: &Value) -> Price {
    let kind = pricing.get("type").and_then(Value::as_str).unwrap_or("");
    let amount = pricing
        .get("amount_usd")
        .and_then(Value::as_f64)
        .filter(|amount| amount.is_finite() && *amount >= 0.0);
    let calls = match kind {
        "per_call" => amount.unwrap_or(0.0),
        "tiered" => pricing
            .get("min_usd")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .or(amount)
            .unwrap_or(0.0),
        "per_unit" => pricing
            .get("unit_price_usd")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .or(amount)
            .unwrap_or(0.0),
        _ => 0.0,
    };
    let mut rules: Vec<(&'static str, f64, f64)> = Vec::new();
    push_rule(&mut rules, "calls", calls, 1.0);
    rules.push(("usd", 1.0, 1.0));
    price(&rules)
}

fn fingerprint(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    sha256_hex(text.as_bytes())
}

fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn provider_tag(id: &str) -> Option<String> {
    let (provider, _) = id.split_once('/')?;
    let tag = slug_media(provider);
    (!tag.is_empty()).then_some(tag)
}

struct MediaCandidate {
    flow: MediaFlow,
    row_type: String,
    model_id: String,
    description: String,
    tags: Vec<String>,
    price: Price,
    timeout_ms: u64,
    cache_key: String,
    fingerprint: String,
}

impl MediaCandidate {
    fn base_name(&self) -> String {
        let full = format!(
            "{MEDIA_ENTRY_PREFIX}{}_{}",
            self.flow.token(),
            slug_media(&self.model_id)
        );
        let mut name: String = full.chars().take(MEDIA_NAME_MAX_CHARS).collect();
        name = name.trim_end_matches('_').to_string();
        name
    }
}

struct ToolCandidate {
    tool_id: String,
    description: String,
    tags: Vec<String>,
    price: Price,
    requires_max_cost: bool,
    cache_key: String,
    fingerprint: String,
}

impl ToolCandidate {
    fn base_name(&self) -> String {
        let full = format!("{TOOL_ENTRY_PREFIX}{}", slug_tool(&self.tool_id));
        let mut name: String = full.chars().take(TOOL_NAME_MAX_CHARS).collect();
        name = name.trim_end_matches('_').to_string();
        name
    }
}

fn media_candidates(root: &Value) -> Result<Vec<MediaCandidate>, ProviderError> {
    let rows = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "models response has no data"))?;
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for row in rows {
        let Some(model_id) = row
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let row_type = row.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(flow) = MediaFlow::from_row_type(row_type) else {
            continue;
        };
        if !seen.insert((row_type.to_string(), model_id.to_string())) {
            continue;
        }
        let raw_description = row
            .pointer("/info/description")
            .and_then(Value::as_str)
            .map(clean_text)
            .unwrap_or_default();
        let pricing = row.get("pricing").cloned().unwrap_or(Value::Null);
        let (price, listed) = media_price(&pricing, flow);
        let listed_text = media_price_text(listed.as_ref(), flow);
        let mut tags = vec![
            "aimlapi".to_string(),
            "media".to_string(),
            flow.kind_tag(model_id).to_string(),
        ];
        if let Some(provider) = provider_tag(model_id) {
            tags.push(provider);
        }
        if let Some(listed) = &listed
            && listed.rate == 0.0
            && flow.timeout_ms(model_id) > 0
        {
            tags.push("free".to_string());
        }
        let description = if raw_description.is_empty() {
            format!(
                "aimlapi {} with model `{model_id}` ({listed_text}).",
                flow.token()
            )
        } else {
            format!(
                "{} (model `{model_id}`; {listed_text}).",
                crate::truncate(&raw_description, 900)
            )
        };
        out.push(MediaCandidate {
            flow,
            row_type: row_type.to_string(),
            model_id: model_id.to_string(),
            description,
            tags,
            price,
            timeout_ms: flow.timeout_ms(model_id),
            cache_key: format!("media|{row_type}|{model_id}"),
            fingerprint: fingerprint(row),
        });
    }
    out.sort_by(|a, b| {
        (a.flow, a.model_id.as_str(), a.row_type.as_str()).cmp(&(
            b.flow,
            b.model_id.as_str(),
            b.row_type.as_str(),
        ))
    });
    Ok(out)
}

fn tools_from_response(root: &Value) -> Result<Vec<ToolCandidate>, ProviderError> {
    let items = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "tools response has no data"))?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for item in items {
        let Some(tool_id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if slug_tool(tool_id).is_empty() || !seen.insert(tool_id.to_string()) {
            continue;
        }
        let raw_description = item
            .get("description")
            .and_then(Value::as_str)
            .map(clean_text)
            .unwrap_or_default();
        let pricing = item.get("pricing").cloned().unwrap_or(Value::Null);
        let price_text = tool_price_text(&pricing);
        let description = if raw_description.is_empty() {
            format!("Run Agent Tools tool `{tool_id}` ({price_text}).")
        } else {
            format!(
                "{} (Agent Tools id: `{tool_id}`; {price_text}).",
                crate::truncate(&raw_description, 1200)
            )
        };
        let mut tags = vec![
            "aimlapi".to_string(),
            "tools".to_string(),
            "agent-tools".to_string(),
        ];
        if let Some(provider) = provider_tag(tool_id) {
            tags.push(provider);
        }
        if let Some(capabilities) = item.get("capability").and_then(Value::as_array) {
            for capability in capabilities.iter().filter_map(Value::as_str) {
                if !capability.is_empty() && !tags.iter().any(|tag| tag == capability) {
                    tags.push(capability.to_string());
                }
            }
        }
        if pricing.get("type").and_then(Value::as_str) == Some("per_call")
            && pricing.get("amount_usd").and_then(Value::as_f64) == Some(0.0)
        {
            tags.push("free".to_string());
        }
        let requires_max_cost = pricing
            .get("requires_max_cost")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        out.push(ToolCandidate {
            tool_id: tool_id.to_string(),
            description,
            tags,
            price: tool_price(&pricing),
            requires_max_cost,
            cache_key: format!("tool|{tool_id}"),
            fingerprint: fingerprint(item),
        });
    }
    out.sort_by(|a, b| a.tool_id.cmp(&b.tool_id));
    Ok(out)
}

fn runtime_controls(requires_max_cost: bool) -> Vec<(String, Value)> {
    let max_cost = if requires_max_cost {
        json!({
            "type": "number",
            "minimum": 0,
            "default": 0.25,
            "description": "Maximum cost in USD for this call (required by this tool; default 0.25)."
        })
    } else {
        json!({
            "type": "number",
            "minimum": 0,
            "description": "Maximum cost in USD for this call (optional)."
        })
    };
    vec![
        ("max_cost_usd".to_string(), max_cost),
        (
            "idempotency_key".to_string(),
            json!({"type": "string", "description": "Optional idempotency key for the tool run."}),
        ),
        (
            "wait_ms".to_string(),
            json!({"type": "integer", "minimum": 0, "maximum": 120000, "description": "Maximum wait in ms for a synchronous tool result."}),
        ),
        (
            "store_output".to_string(),
            json!({"type": "boolean", "description": "Whether the tool output is stored upstream."}),
        ),
        (
            "prefer".to_string(),
            json!({"type": "string", "description": "Optional provider preference for the tool run."}),
        ),
    ]
}

/// Whether the tool's own properties collide with a runtime control name (D296).
fn tool_nested(input_schema: &Value) -> bool {
    input_schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| {
            properties
                .keys()
                .any(|key| RUNTIME_CONTROLS.contains(&key.as_str()))
        })
}

fn build_tool_schema(
    input_schema: &Value,
    nested: bool,
    requires_max_cost: bool,
    pinned: &str,
) -> (String, bool) {
    let controls = runtime_controls(requires_max_cost);
    let source = if nested {
        let mut properties = Map::new();
        properties.insert("input".to_string(), input_schema.clone());
        for (key, value) in controls {
            properties.insert(key, value);
        }
        json!({
            "type": "object",
            "properties": Value::Object(properties),
            "required": ["input"],
            "additionalProperties": false
        })
    } else {
        let mut base = input_schema.as_object().cloned().unwrap_or_default();
        let mut properties = base
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (key, value) in controls {
            properties.insert(key, value);
        }
        base.insert("properties".to_string(), Value::Object(properties));
        if !base.contains_key("type") {
            base.insert("type".to_string(), json!("object"));
        }
        Value::Object(base)
    };
    finalize_schema(&source, CompactOptions::default(), pinned)
}

fn media_schema(doc: &Value, flow: MediaFlow, pinned: &str) -> (String, Option<String>, bool) {
    let Some(paths) = doc.get("paths").and_then(Value::as_object) else {
        return (generic_schema(pinned), None, true);
    };
    let Some(path) = paths.values().next() else {
        return (generic_schema(pinned), None, true);
    };
    let Some(schema) = path
        .pointer("/post/requestBody/content/application~1json/schema")
        .filter(|schema| schema.is_object())
    else {
        return (generic_schema(pinned), None, true);
    };
    let opts = CompactOptions {
        strip_model: true,
        adapt_image_edit: flow == MediaFlow::ImageEdit,
    };
    let (text, unavailable) = finalize_schema(schema, opts, pinned);
    (text, None, unavailable)
}

/// Trait seam over `host_api::http_fetch` so catalog sync can be tested offline.
pub(super) trait Fetch {
    fn request(
        &mut self,
        method: &str,
        url: &str,
        api_key: &str,
        accept: &str,
        content_type: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<host_api::HttpResponse, ProviderError>;
}

pub(super) struct HostFetch;

impl Fetch for HostFetch {
    fn request(
        &mut self,
        method: &str,
        url: &str,
        api_key: &str,
        accept: &str,
        content_type: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<host_api::HttpResponse, ProviderError> {
        crate::http_request(method, url, api_key, accept, content_type, body)
    }
}

fn header_value<'a>(response: &'a host_api::HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn retry_delay_ms(response: &host_api::HttpResponse, attempt: u32) -> u64 {
    header_value(response, "retry-after")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| seconds.clamp(1, 3) * 1000)
        .unwrap_or(match attempt {
            1 => 500,
            _ => 1000,
        })
}

/// Fetch with 429 retry: `Retry-After` seconds (clamped 1..3 s) or exponential backoff
/// (500 ms, 1 s); at most 3 attempts total (D303).
#[allow(clippy::too_many_arguments)]
fn fetch_retry(
    fetch: &mut dyn Fetch,
    wait: &mut dyn FnMut(u64),
    method: &str,
    url: &str,
    api_key: &str,
    accept: &str,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> Result<host_api::HttpResponse, ProviderError> {
    let mut attempt = 1u32;
    loop {
        let response = fetch.request(method, url, api_key, accept, content_type, body)?;
        if response.status == 429 && attempt < 3 {
            wait(retry_delay_ms(&response, attempt));
            attempt += 1;
            continue;
        }
        return Ok(response);
    }
}

fn response_error(url: &str, response: &host_api::HttpResponse) -> ProviderError {
    let error = crate::upstream_http_error(response.status, &response.body);
    provider_error(
        error.status,
        &error.code,
        format!("{url}: {}", error.message),
    )
}

fn fetch_json(
    fetch: &mut dyn Fetch,
    wait: &mut dyn FnMut(u64),
    method: &str,
    url: &str,
    api_key: &str,
    body: Option<&Value>,
) -> Result<Value, ProviderError> {
    let bytes = match body {
        Some(body) => Some(serde_json::to_vec(body).map_err(|error| {
            provider_error(500, "internal", format!("serialize body: {error}"))
        })?),
        None => None,
    };
    let response = fetch_retry(
        fetch,
        wait,
        method,
        url,
        api_key,
        "application/json",
        bytes.as_ref().map(|_| "application/json"),
        bytes.as_deref(),
    )?;
    if !(200..300).contains(&response.status) {
        return Err(response_error(url, &response));
    }
    serde_json::from_slice(&response.body)
        .map_err(|error| provider_error(502, "upstream_error", format!("{url}: {error}")))
}

fn blocking_wait(ms: u64) {
    if ms == 0 {
        return;
    }
    let started = host_api::now_ms();
    while host_api::now_ms().saturating_sub(started) < ms {
        std::hint::spin_loop();
    }
}

/// Per-entry schema cache persisted in the snapshot (`entries[].cache_key/fingerprint/
/// refreshed_ms/input_schema/output_schema`).
#[derive(Debug, Clone)]
struct CachedSchema {
    input_schema: String,
    output_schema: Option<String>,
    fingerprint: String,
    refreshed_ms: u64,
}

#[derive(Clone)]
struct SnapshotEntry {
    kind: EntryKind,
    name: String,
    description: String,
    input_schema: String,
    output_schema: Option<String>,
    tags: Vec<String>,
    price: Price,
    timeout_ms: Option<u64>,
    flow: Option<&'static str>,
    model_id: Option<String>,
    tool_id: Option<String>,
    nested: bool,
    requires_max_cost: bool,
    cache_key: String,
    fingerprint: String,
    refreshed_ms: u64,
    schema_unavailable: bool,
}

impl SnapshotEntry {
    fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "kind".to_string(),
            json!(match self.kind {
                EntryKind::Media => "media",
                EntryKind::Tool => "tool",
            }),
        );
        object.insert("name".to_string(), json!(self.name));
        object.insert("description".to_string(), json!(self.description));
        object.insert("input_schema".to_string(), json!(self.input_schema));
        if let Some(output_schema) = &self.output_schema {
            object.insert("output_schema".to_string(), json!(output_schema));
        }
        object.insert("tags".to_string(), json!(self.tags));
        object.insert("price".to_string(), price_to_json(&self.price));
        if let Some(timeout_ms) = self.timeout_ms {
            object.insert("timeout_ms".to_string(), json!(timeout_ms));
        }
        if let Some(flow) = self.flow {
            object.insert("flow".to_string(), json!(flow));
        }
        if let Some(model_id) = &self.model_id {
            object.insert("model_id".to_string(), json!(model_id));
        }
        if let Some(tool_id) = &self.tool_id {
            object.insert("tool_id".to_string(), json!(tool_id));
        }
        if self.kind == EntryKind::Tool {
            object.insert("nested".to_string(), json!(self.nested));
            object.insert(
                "requires_max_cost".to_string(),
                json!(self.requires_max_cost),
            );
        }
        object.insert("cache_key".to_string(), json!(self.cache_key));
        object.insert("fingerprint".to_string(), json!(self.fingerprint));
        object.insert("refreshed_ms".to_string(), json!(self.refreshed_ms));
        object.insert(
            "schema_unavailable".to_string(),
            json!(self.schema_unavailable),
        );
        Value::Object(object)
    }
}

fn price_to_json(price: &Price) -> Value {
    json!({
        "currency": price.currency,
        "rules": price.rules.iter().map(|rule| json!({
            "measure": rule.measure,
            "rate": rule.rate,
            "per": rule.per,
        })).collect::<Vec<_>>(),
    })
}

fn model_to_json(model: &Model) -> Value {
    json!({
        "declared_name": model.declared_name,
        "surface": surface_token(model.surface),
        "capabilities": model.capabilities,
        "price": price_to_json(&model.price),
    })
}

fn valid_price_json(value: &Value) -> Option<Price> {
    let object = value.as_object()?;
    let currency = object.get("currency").and_then(Value::as_str)?;
    if currency != "USD" {
        return None;
    }
    let rules = object.get("rules").and_then(Value::as_array)?;
    if rules.len() > MAX_PRICE_RULES {
        return None;
    }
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

fn schema_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Object(_) => Some(value?.to_string()),
        _ => None,
    }
}

fn valid_input_schema(text: &str) -> bool {
    if text.len() > MAX_SCHEMA_BYTES {
        return false;
    }
    matches!(serde_json::from_str::<Value>(text), Ok(Value::Object(_)))
}

struct ParsedEntry {
    entry: Entry,
    meta: EntryMeta,
    cache_key: Option<String>,
    fingerprint: Option<String>,
    refreshed_ms: Option<u64>,
    schema_unavailable: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct EntryMeta {
    pub(super) flow: Option<MediaFlow>,
    pub(super) model_id: Option<String>,
    pub(super) tool_id: Option<String>,
    pub(super) nested: bool,
    pub(super) requires_max_cost: bool,
    pub(super) timeout_ms: Option<u64>,
}

fn parse_entry(item: &Value) -> Option<ParsedEntry> {
    let object = item.as_object()?;
    let kind = match object.get("kind").and_then(Value::as_str)? {
        "media" => EntryKind::Media,
        "tool" => EntryKind::Tool,
        _ => return None,
    };
    let name = object.get("name")?.as_str()?.trim().to_string();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return None;
    }
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if description.is_empty() {
        return None;
    }
    let input_schema = schema_string(object.get("input_schema"))?;
    if !valid_input_schema(&input_schema) {
        return None;
    }
    let output_schema = match object.get("output_schema") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            if matches!(serde_json::from_str::<Value>(text), Ok(Value::Object(_))) {
                Some(text.clone())
            } else {
                return None;
            }
        }
        Some(Value::Object(_)) => Some(object.get("output_schema")?.to_string()),
        Some(_) => return None,
    };
    let tags: Vec<String> = object
        .get("tags")
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if tags.len() > MAX_TAGS || tags.iter().any(|tag| tag.chars().count() > MAX_TAG_CHARS) {
        return None;
    }
    let price = valid_price_json(object.get("price")?)?;
    let timeout_ms = match object.get("timeout_ms") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_u64()?.min(MAX_TIMEOUT_MS)),
    };
    let schema_unavailable = object
        .get("schema_unavailable")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || tags.iter().any(|tag| tag == "schema_unavailable");
    let meta = match kind {
        EntryKind::Media => {
            let flow = MediaFlow::parse(object.get("flow")?.as_str()?)?;
            let model_id = object.get("model_id")?.as_str()?.trim().to_string();
            if model_id.is_empty() {
                return None;
            }
            EntryMeta {
                flow: Some(flow),
                model_id: Some(model_id),
                tool_id: None,
                nested: false,
                requires_max_cost: false,
                timeout_ms,
            }
        }
        EntryKind::Tool => {
            let tool_id = object.get("tool_id")?.as_str()?.trim().to_string();
            if tool_id.is_empty() {
                return None;
            }
            EntryMeta {
                flow: None,
                model_id: None,
                tool_id: Some(tool_id),
                nested: object
                    .get("nested")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                requires_max_cost: object
                    .get("requires_max_cost")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                timeout_ms,
            }
        }
    };
    let cache_key = object
        .get("cache_key")
        .and_then(Value::as_str)
        .map(str::to_string);
    let fingerprint = object
        .get("fingerprint")
        .and_then(Value::as_str)
        .map(str::to_string);
    let refreshed_ms = object.get("refreshed_ms").and_then(Value::as_u64);
    let entry = Entry {
        kind,
        manifest: Manifest {
            name: name.clone(),
            description,
            input_schema,
            output_schema,
            tags: tags.clone(),
            price: price.clone(),
            timeout_ms,
        },
    };
    Some(ParsedEntry {
        entry,
        meta,
        cache_key,
        fingerprint,
        refreshed_ms,
        schema_unavailable,
    })
}

fn parse_models_value(root: &Value) -> Vec<Model> {
    let Some(items) = root.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let declared_name = item.get("declared_name")?.as_str()?.trim().to_string();
            if declared_name.is_empty() || declared_name.chars().count() > MAX_NAME_CHARS {
                return None;
            }
            let surface = match item.get("surface")?.as_str()? {
                "chat" => Surface::Chat,
                "realtime" => Surface::Realtime,
                "decision" => Surface::Decision,
                "audio_tts" => Surface::AudioTts,
                "audio_stt" => Surface::AudioStt,
                "embedding" => Surface::Embedding,
                _ => return None,
            };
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

fn parse_entries_value(root: &Value) -> Vec<ParsedEntry> {
    root.get("entries")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_entry).collect())
        .unwrap_or_default()
}

struct SnapshotData {
    models: Vec<Model>,
    entries: Vec<Entry>,
    parsed_entries: Vec<ParsedEntry>,
}

fn parse_snapshot(contents: &str) -> Option<SnapshotData> {
    let root: Value = serde_json::from_str(contents).ok()?;
    if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return None;
    }
    if !root.get("models").is_some_and(Value::is_array)
        || !root.get("entries").is_some_and(Value::is_array)
    {
        return None;
    }
    let parsed_entries = parse_entries_value(&root);
    let entries = parsed_entries
        .iter()
        .map(|parsed| parsed.entry.clone())
        .collect();
    Some(SnapshotData {
        models: parse_models_value(&root),
        entries,
        parsed_entries,
    })
}

fn read_snapshot_at(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Snapshot models + entries for `describe()` (one parse; v1/malformed → empty baseline).
pub(super) fn snapshot_data() -> (Vec<Model>, Vec<Entry>) {
    match read_snapshot_at(Path::new(SNAPSHOT_PATH)).and_then(|contents| parse_snapshot(&contents))
    {
        Some(data) => (data.models, data.entries),
        None => (Vec::new(), Vec::new()),
    }
}

/// Invocation metadata of one snapshot entry (`None` for generic entries / no snapshot).
pub(super) fn entry_meta(name: &str) -> Option<EntryMeta> {
    let contents = read_snapshot_at(Path::new(SNAPSHOT_PATH))?;
    let root: Value = serde_json::from_str(&contents).ok()?;
    if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return None;
    }
    root.get("entries")?
        .as_array()?
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
        .and_then(parse_entry)
        .map(|parsed| parsed.meta)
}

fn cache_from_snapshot(contents: &str) -> BTreeMap<String, CachedSchema> {
    let mut cache = BTreeMap::new();
    let Some(data) = parse_snapshot(contents) else {
        return cache;
    };
    for parsed in data.parsed_entries {
        if parsed.schema_unavailable {
            continue;
        }
        let (Some(cache_key), Some(fingerprint), Some(refreshed_ms)) =
            (parsed.cache_key, parsed.fingerprint, parsed.refreshed_ms)
        else {
            continue;
        };
        cache.insert(
            cache_key,
            CachedSchema {
                input_schema: parsed.entry.manifest.input_schema,
                output_schema: parsed.entry.manifest.output_schema,
                fingerprint,
                refreshed_ms,
            },
        );
    }
    cache
}

fn write_atomic(path: &str, tmp: &str, bytes: &[u8]) -> Result<(), ProviderError> {
    std::fs::write(tmp, bytes)
        .map_err(|error| provider_error(500, "io_error", format!("write {tmp}: {error}")))?;
    std::fs::rename(tmp, path)
        .map_err(|error| provider_error(500, "io_error", format!("rename {tmp}: {error}")))
}

fn api_root(base_url: &str) -> &str {
    base_url.strip_suffix("/v1").unwrap_or(base_url)
}

/// Collision-free entry names across the descriptor: snapshot candidates are sorted by
/// base name, seeded with the 9 generic entry names, and a `_<sha256(kind|id)[..8]>`
/// suffix is appended deterministically on a name or MCP-name collision (D291).
fn assign_names(media: &[MediaCandidate], tools: &[ToolCandidate]) -> (Vec<String>, Vec<String>) {
    let generics = [
        "image_generate",
        "image_edit",
        "video_generate",
        "video_get",
        "audio_generate",
        "ocr",
        "mesh_generate",
        "tools_search",
        "tools_run",
    ];
    let mut used_names: BTreeSet<String> =
        generics.iter().map(|name| (*name).to_string()).collect();
    let mut used_mcp: BTreeSet<String> = generics
        .iter()
        .map(|name| normalized_mcp_chars(name))
        .collect();
    let mut entries: Vec<(String, usize, String, String)> = Vec::new();
    for (index, candidate) in media.iter().enumerate() {
        entries.push((
            candidate.base_name(),
            index,
            "media".to_string(),
            candidate.model_id.clone(),
        ));
    }
    for (index, candidate) in tools.iter().enumerate() {
        entries.push((
            candidate.base_name(),
            media.len() + index,
            "tool".to_string(),
            candidate.tool_id.clone(),
        ));
    }
    entries.sort_by(|a, b| (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1)));
    let total = media.len() + tools.len();
    let mut names: Vec<String> = vec![String::new(); total];
    for (base, slot, kind, upstream_id) in entries {
        let mut candidate = base.clone();
        let hash_input = format!("{kind}|{upstream_id}");
        let digest = sha256_hex(hash_input.as_bytes());
        let mut attempt = 0;
        loop {
            let mcp = normalized_mcp_chars(&candidate);
            if !used_names.contains(&candidate) && !used_mcp.contains(&mcp) {
                break;
            }
            let suffix_len = if attempt == 0 {
                8
            } else {
                16.min(digest.len())
            };
            let limit = if kind == "media" {
                MEDIA_NAME_MAX_CHARS
            } else {
                TOOL_NAME_MAX_CHARS
            };
            let suffix = format!("_{}", &digest[..suffix_len]);
            let keep = limit.saturating_sub(suffix.chars().count());
            let prefix: String = base.chars().take(keep).collect();
            candidate = format!("{}{}", prefix.trim_end_matches('_'), suffix);
            attempt += 1;
        }
        used_names.insert(candidate.clone());
        used_mcp.insert(normalized_mcp_chars(&candidate));
        names[slot] = candidate;
    }
    (names[..media.len()].to_vec(), names[media.len()..].to_vec())
}

fn validate_snapshot(models: &[Model], entries: &[SnapshotEntry]) -> Result<(), ProviderError> {
    if models.len() > MAX_MODELS {
        return Err(provider_error(
            500,
            "internal",
            "snapshot has too many models",
        ));
    }
    if entries.len() > MAX_ENTRIES {
        return Err(provider_error(
            500,
            "internal",
            "snapshot has too many entries",
        ));
    }
    let mut model_keys: BTreeSet<(String, String)> = BTreeSet::new();
    for model in models {
        if model.declared_name.is_empty() || model.declared_name.chars().count() > MAX_NAME_CHARS {
            return Err(provider_error(
                500,
                "internal",
                "snapshot model name invalid",
            ));
        }
        if !model_keys.insert((
            surface_token(model.surface).to_string(),
            model.declared_name.clone(),
        )) {
            return Err(provider_error(
                500,
                "internal",
                format!(
                    "snapshot duplicate model ({} {})",
                    surface_token(model.surface),
                    model.declared_name
                ),
            ));
        }
        if model.price.rules.len() > MAX_PRICE_RULES {
            return Err(provider_error(
                500,
                "internal",
                "snapshot model price has too many rules",
            ));
        }
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut mcp_names: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let name = &entry.name;
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(provider_error(
                500,
                "internal",
                "snapshot entry name invalid",
            ));
        }
        if !names.insert(name.clone()) {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot duplicate entry name {name}"),
            ));
        }
        if !mcp_names.insert(normalized_mcp_chars(name)) {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot duplicate entry mcp_name {name}"),
            ));
        }
        if entry.tags.len() > MAX_TAGS
            || entry
                .tags
                .iter()
                .any(|tag| tag.chars().count() > MAX_TAG_CHARS)
        {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot entry {name}: tags exceed limits"),
            ));
        }
        if entry.input_schema.len() > MAX_SCHEMA_BYTES || !valid_input_schema(&entry.input_schema) {
            return Err(provider_error(
                500,
                "internal",
                format!(
                    "snapshot entry {name}: input_schema exceeds 16384 bytes or is not an object"
                ),
            ));
        }
        if let Some(output) = &entry.output_schema
            && !matches!(serde_json::from_str::<Value>(output), Ok(Value::Object(_)))
        {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot entry {name}: output_schema is not an object"),
            ));
        }
        if entry.price.rules.len() > MAX_PRICE_RULES {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot entry {name}: price has too many rules"),
            ));
        }
        match entry.kind {
            EntryKind::Media => {
                if entry.flow.is_none() || entry.model_id.as_deref().unwrap_or("").is_empty() {
                    return Err(provider_error(
                        500,
                        "internal",
                        format!("snapshot entry {name}: media metadata missing"),
                    ));
                }
            }
            EntryKind::Tool => {
                if entry.tool_id.as_deref().unwrap_or("").is_empty() {
                    return Err(provider_error(
                        500,
                        "internal",
                        format!("snapshot entry {name}: tool_id missing"),
                    ));
                }
            }
        }
        if entry
            .timeout_ms
            .is_some_and(|timeout| timeout > MAX_TIMEOUT_MS)
        {
            return Err(provider_error(
                500,
                "internal",
                format!("snapshot entry {name}: timeout out of range"),
            ));
        }
    }
    Ok(())
}

fn refresh_selection(
    cache: &BTreeMap<String, CachedSchema>,
    fingerprints: &BTreeMap<String, String>,
    limit: usize,
) -> BTreeSet<String> {
    let mut unchanged: Vec<(u64, String)> = Vec::new();
    for (key, cached) in cache {
        if fingerprints
            .get(key)
            .is_some_and(|fp| fp == &cached.fingerprint)
        {
            unchanged.push((cached.refreshed_ms, key.clone()));
        }
    }
    unchanged.sort();
    if unchanged.len() <= limit {
        // A catalog small enough to fit the whole refresh window reuses every schema.
        return BTreeSet::new();
    }
    unchanged
        .into_iter()
        .take(limit)
        .map(|(_, key)| key)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn sync_inner(
    api_key: Option<&str>,
    base_url: &str,
    tools_base_url: &str,
    fetch: &mut dyn Fetch,
    wait: &mut dyn FnMut(u64),
    now_ms: &mut dyn FnMut() -> u64,
    snapshot_path: &str,
    tmp_path: &str,
) -> Result<(), ProviderError> {
    let api_key = api_key.map(str::trim).unwrap_or("");
    let models_url = format!("{base_url}/models?include=pricing,modalities,capabilities");
    let models_response = fetch_json(fetch, wait, "GET", &models_url, api_key, None)?;
    let tools_url = format!("{tools_base_url}/v1/tools");
    let tools_response = fetch_json(fetch, wait, "GET", &tools_url, api_key, None)?;

    let (_, _, models) = models_from_response(&models_response)?;
    let mut media = media_candidates(&models_response)?;
    let tools = tools_from_response(&tools_response)?;

    let previous = read_snapshot_at(Path::new(snapshot_path));
    let cache = previous
        .as_deref()
        .map(cache_from_snapshot)
        .unwrap_or_default();

    let mut media_fps: BTreeMap<String, String> = BTreeMap::new();
    for candidate in &media {
        media_fps.insert(candidate.cache_key.clone(), candidate.fingerprint.clone());
    }
    let mut tool_fps: BTreeMap<String, String> = BTreeMap::new();
    for candidate in &tools {
        tool_fps.insert(candidate.cache_key.clone(), candidate.fingerprint.clone());
    }
    let media_refresh = refresh_selection(&cache, &media_fps, MEDIA_CACHE_REFRESH_LIMIT);
    let tool_refresh = refresh_selection(&cache, &tool_fps, TOOL_CACHE_REFRESH_LIMIT);

    let (media_names, tool_names) = assign_names(&media, &tools);
    let root = api_root(base_url);

    // Media schemas + entry skeletons.
    let schema_started = now_ms();
    let mut entries: Vec<SnapshotEntry> = Vec::with_capacity(media.len() + tools.len());
    for (candidate, name) in media.iter_mut().zip(media_names.iter()) {
        let cached = cache.get(&candidate.cache_key);
        let unchanged = cached.is_some_and(|cached| cached.fingerprint == candidate.fingerprint);
        let reuse = unchanged && !media_refresh.contains(&candidate.cache_key);
        let keyless_budget_exhausted = api_key.is_empty()
            && now_ms().saturating_sub(schema_started) >= KEYLESS_SCHEMA_BUDGET_MS;
        let (input_schema, output_schema, unavailable) = if reuse {
            let cached = cached.expect("cached");
            (
                cached.input_schema.clone(),
                cached.output_schema.clone(),
                false,
            )
        } else if keyless_budget_exhausted {
            (generic_schema(&candidate.model_id), None, true)
        } else {
            let url = format!(
                "{root}/docs-json?model={}&endpoint={}",
                crate::percent_encode(&candidate.model_id),
                crate::percent_encode(&candidate.row_type)
            );
            let fetched = fetch_retry(
                fetch,
                wait,
                "GET",
                &url,
                api_key,
                "application/json",
                None,
                None,
            )
            .ok()
            .filter(|response| (200..300).contains(&response.status))
            .and_then(|response| serde_json::from_slice::<Value>(&response.body).ok())
            .map(|doc| media_schema(&doc, candidate.flow, &candidate.model_id));
            match fetched {
                Some((schema, output, unavailable)) => (schema, output, unavailable),
                None => (generic_schema(&candidate.model_id), None, true),
            }
        };
        let mut tags = candidate.tags.clone();
        push_unavailable_tag(&mut tags, unavailable);
        tags.truncate(MAX_TAGS);
        let description = candidate.description.clone();
        let refreshed_ms = if reuse {
            cached.map(|cached| cached.refreshed_ms).unwrap_or(0)
        } else {
            now_ms()
        };
        entries.push(SnapshotEntry {
            kind: EntryKind::Media,
            name: name.clone(),
            description,
            input_schema,
            output_schema,
            tags,
            price: candidate.price.clone(),
            timeout_ms: Some(candidate.timeout_ms),
            flow: Some(candidate.flow.token()),
            model_id: Some(candidate.model_id.clone()),
            tool_id: None,
            nested: false,
            requires_max_cost: false,
            cache_key: candidate.cache_key.clone(),
            fingerprint: candidate.fingerprint.clone(),
            refreshed_ms,
            schema_unavailable: unavailable,
        });
    }

    // Tool schemas + entry skeletons.
    for (candidate, name) in tools.iter().zip(tool_names.iter()) {
        let cached = cache.get(&candidate.cache_key);
        let unchanged = cached.is_some_and(|cached| cached.fingerprint == candidate.fingerprint);
        let reuse_cached =
            unchanged && (api_key.is_empty() || !tool_refresh.contains(&candidate.cache_key));
        let mut tags = candidate.tags.clone();
        let (input_schema, output_schema, unavailable, refreshed_ms, nested) = if reuse_cached {
            let cached = cached.expect("cached");
            let nested = tool_schema_nested(&cached.input_schema);
            (
                cached.input_schema.clone(),
                cached.output_schema.clone(),
                false,
                cached.refreshed_ms,
                nested,
            )
        } else if api_key.is_empty() {
            // Missing key: public lists/docs are fetched, tool inspect is skipped (D303).
            (
                generic_schema(&candidate.tool_id),
                None,
                true,
                now_ms(),
                false,
            )
        } else {
            let body = json!({"tool": candidate.tool_id});
            let url = format!("{tools_base_url}/v1/tools/inspect");
            let fetched = fetch_retry(
                fetch,
                wait,
                "POST",
                &url,
                api_key,
                "application/json",
                Some("application/json"),
                Some(&serde_json::to_vec(&body).unwrap_or_default()),
            )
            .ok()
            .filter(|response| (200..300).contains(&response.status))
            .and_then(|response| serde_json::from_slice::<Value>(&response.body).ok())
            .and_then(|value| {
                if value.get("status").and_then(Value::as_str) != Some("ok") {
                    return None;
                }
                let input = value
                    .get("input_schema")
                    .filter(|schema| schema.is_object())?;
                let nested = tool_nested(input);
                let (schema, unavailable) = build_tool_schema(
                    input,
                    nested,
                    candidate.requires_max_cost,
                    &candidate.tool_id,
                );
                let output = value
                    .get("output_schema")
                    .filter(|schema| schema.is_object())
                    .and_then(compact_output_schema);
                Some((schema, output, unavailable, nested))
            });
            match fetched {
                Some((schema, output, unavailable, nested)) => {
                    (schema, output, unavailable, now_ms(), nested)
                }
                None => (
                    generic_schema(&candidate.tool_id),
                    None,
                    true,
                    now_ms(),
                    false,
                ),
            }
        };
        push_unavailable_tag(&mut tags, unavailable);
        tags.truncate(MAX_TAGS);
        entries.push(SnapshotEntry {
            kind: EntryKind::Tool,
            name: name.clone(),
            description: candidate.description.clone(),
            input_schema,
            output_schema,
            tags,
            price: candidate.price.clone(),
            timeout_ms: None,
            flow: None,
            model_id: None,
            tool_id: Some(candidate.tool_id.clone()),
            nested,
            requires_max_cost: candidate.requires_max_cost,
            cache_key: candidate.cache_key.clone(),
            fingerprint: candidate.fingerprint.clone(),
            refreshed_ms,
            schema_unavailable: unavailable,
        });
    }

    validate_snapshot(&models, &entries)?;

    let snapshot = json!({
        "schema_version": SNAPSHOT_SCHEMA_VERSION,
        "synced_at_ms": now_ms(),
        "models": models.iter().map(model_to_json).collect::<Vec<_>>(),
        "entries": entries.iter().map(SnapshotEntry::to_json).collect::<Vec<_>>(),
    });
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    write_atomic(snapshot_path, tmp_path, &bytes)
}

/// A nested-envelope schema has `properties.input` (the tool's own input schema); a
/// flattened schema's tool properties never include `input` because that collision
/// triggers the nested envelope (D296).
fn tool_schema_nested(input_schema: &str) -> bool {
    serde_json::from_str::<Value>(input_schema)
        .ok()
        .and_then(|schema| {
            schema
                .get("properties")
                .and_then(Value::as_object)
                .map(|properties| properties.contains_key("input"))
        })
        .unwrap_or(false)
}

/// `sync()`: fetch both live lists, per-entry schemas and write `/data/catalog.json`
/// atomically. Without an `api_key`, public lists/docs are still fetched and tool
/// inspect is skipped (generic schema + `schema_unavailable`).
pub(super) fn sync(api_key: Option<&str>) -> Result<(), ProviderError> {
    let base_url = setting_nonempty("base_url")
        .unwrap_or_else(|| crate::DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let tools_base_url = setting_nonempty("tools_base_url")
        .unwrap_or_else(|| crate::DEFAULT_TOOLS_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let mut fetch = HostFetch;
    let mut wait = blocking_wait;
    let mut now = host_api::now_ms;
    sync_inner(
        api_key,
        &base_url,
        &tools_base_url,
        &mut fetch,
        &mut wait,
        &mut now,
        SNAPSHOT_PATH,
        SNAPSHOT_TMP_PATH,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    type MockResponse = (u16, Vec<(String, String)>, Value);

    struct MockFetch {
        responses: VecDeque<MockResponse>,
        requests: Vec<(String, String, Option<Value>)>,
    }

    impl MockFetch {
        fn new() -> Self {
            Self {
                responses: VecDeque::new(),
                requests: Vec::new(),
            }
        }

        fn push(&mut self, status: u16, body: Value) {
            self.responses.push_back((status, Vec::new(), body));
        }

        fn push_headers(&mut self, status: u16, headers: &[(&str, &str)], body: Value) {
            self.responses.push_back((
                status,
                headers
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
                body,
            ));
        }
    }

    impl Fetch for MockFetch {
        fn request(
            &mut self,
            method: &str,
            url: &str,
            _api_key: &str,
            _accept: &str,
            _content_type: Option<&str>,
            body: Option<&[u8]>,
        ) -> Result<host_api::HttpResponse, ProviderError> {
            self.requests.push((
                method.to_string(),
                url.to_string(),
                body.and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok()),
            ));
            let (status, headers, value) = self.responses.pop_front().unwrap_or((
                500,
                Vec::new(),
                json!({"error": {"message": "no mock response"}}),
            ));
            Ok(host_api::HttpResponse {
                status,
                headers,
                body: serde_json::to_vec(&value).unwrap_or_default(),
            })
        }
    }

    fn chat_row(id: &str, row_type: &str, input: f64, cached: f64, output: f64) -> Value {
        json!({
            "id": id,
            "type": row_type,
            "capabilities": ["streaming", "tools", "reasoning", "vision", "structured_output"],
            "modalities": {"input": ["text", "image", "audio"], "output": ["text", "audio"]},
            "info": {"description": "A chat model."},
            "pricing": {"units": [
                {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "content": "text", "price": input, "per": 1000000},
                {"name": "token", "measure": "output", "origin": "cached", "author": "user", "phase": "inference", "content": "text", "price": cached, "per": 1000000},
                {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "content": "text", "price": output, "per": 1000000}
            ]}
        })
    }

    fn media_row(id: &str, row_type: &str, pricing: Value) -> Value {
        json!({
            "id": id,
            "type": row_type,
            "info": {"description": "Generates media from a prompt."},
            "pricing": pricing
        })
    }

    fn tool_item(id: &str, pricing: Value) -> Value {
        json!({
            "id": id,
            "name": id.replace('/', "__"),
            "description": "Does a thing.",
            "kind": "snapshot",
            "capability": [],
            "pricing": pricing
        })
    }

    fn listed_rules(price: &Price) -> Vec<(&str, f64, f64)> {
        price
            .rules
            .iter()
            .map(|rule| (rule.measure.as_str(), rule.rate, rule.per))
            .collect()
    }

    #[test]
    fn maps_models_capabilities_pricing_and_skips_batches_and_aliases() {
        let response = json!({
            "data": [
                chat_row("aimlapi/chat-vision", "anthropic/messages", 0.5, 0.1, 2.0),
                chat_row("aimlapi/chat-vision", "openai/chat-completions", 0.4, 0.08, 1.6),
                {
                    "id": "aimlapi/chat-vision",
                    "type": "anthropic/batches",
                    "pricing": {"units": []}
                },
                chat_row("only/batched", "anthropic/batches", 1.0, 0.1, 2.0),
                {
                    "id": "aimlapi/chat-vision",
                    "aliases": ["alias-1"],
                    "type": "openai/chat-completions",
                    "pricing": {"units": []}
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
                        {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "price": 0.02, "per": 1000000},
                        {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "price": 0, "per": 1000000}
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
                    "pricing": {"units": [
                        {"name": "generation", "measure": "count", "origin": "generated", "author": "model", "phase": "inference", "price": 0.1, "per": 1}
                    ]}
                }
            ]
        });
        let (rows, unique_ids, models) = models_from_response(&response).expect("maps");
        assert_eq!(rows, 11);
        assert_eq!(unique_ids, 8);
        assert_eq!(models.len(), 6);
        assert!(
            models
                .iter()
                .all(|model| model.declared_name != "only/batched")
        );
        assert!(models.iter().all(|model| model.declared_name != "alias-1"));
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
            vec![
                "streaming",
                "tools",
                "vision",
                "reasoning",
                "audio_in",
                "audio_out"
            ]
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
        assert_eq!(rule(chat, "cached_input_tokens"), Some((0.08, 1_000_000.0)));
        let embedding = models
            .iter()
            .find(|model| model.surface == Surface::Embedding)
            .expect("embedding");
        assert_eq!(rule(embedding, "input_tokens"), Some((0.02, 1_000_000.0)));
        let decision = models
            .iter()
            .find(|model| model.surface == Surface::Decision)
            .expect("decision");
        assert_eq!(rule(decision, "input_tokens"), Some((0.02, 1_000_000.0)));
        assert_eq!(rule(decision, "output_tokens"), Some((0.0, 1_000_000.0)));
        assert!(rule(decision, "requests").is_none());
        let tts = models
            .iter()
            .find(|model| model.surface == Surface::AudioTts)
            .expect("tts");
        let (rate, per) = rule(tts, "seconds").expect("seconds");
        assert!((rate / per - 0.00009).abs() < 1e-12);
        assert_eq!(rule(tts, "usd"), Some((1.0, 1.0)));
        let stt = models
            .iter()
            .find(|model| model.surface == Surface::AudioStt)
            .expect("stt");
        assert_eq!(rule(stt, "seconds"), Some((0.000055, 1.0)));
        assert_eq!(rule(stt, "usd"), Some((1.0, 1.0)));
        let realtime = models
            .iter()
            .find(|model| model.surface == Surface::Realtime)
            .expect("realtime");
        let (rate, per) = rule(realtime, "seconds").expect("seconds");
        assert!((rate / per - 0.0009).abs() < 1e-9);
    }

    #[test]
    fn chat_pricing_corrects_cache_reasoning_content_and_server_tools() {
        let response = json!({
            "data": [{
                "id": "anthropic/claude-opus-5-6",
                "type": "openai/chat-completions",
                "pricing": {"units": [
                    {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "content": "text", "price": 4.0, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "cached", "author": "user", "phase": "inference", "content": "text", "price": 0.4, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "cache_write", "author": "user", "phase": "inference", "content": "text", "price": 5.0, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "cache_write_1h", "author": "user", "phase": "inference", "content": "text", "price": 8.0, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "inference", "content": "text", "price": 10.0, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "generated", "author": "model", "phase": "reasoning", "content": "text", "price": 12.0, "per": 1000000},
                    {"name": "token", "measure": "output", "origin": "provided", "author": "user", "phase": "inference", "content": "audio", "price": 8.0, "per": 1000000},
                    {"name": "call", "measure": "output", "origin": "generated", "author": "tool", "phase": "inference", "content": "structured", "price": 0.05, "per": 1, "tag": {"name": "code_execution", "type": "tool"}},
                    {"name": "call", "measure": "count", "origin": "generated", "author": "tool", "phase": "inference", "content": "structured", "price": 0.01, "per": 1}
                ]}
            }]
        });
        let (_, _, models) = models_from_response(&response).expect("maps");
        let rules = listed_rules(&models[0].price);
        assert!(rules.contains(&("input_tokens", 4.0, 1_000_000.0)));
        assert!(rules.contains(&("cached_input_tokens", 0.4, 1_000_000.0)));
        assert!(rules.contains(&("output_tokens", 10.0, 1_000_000.0)));
        assert!(rules.contains(&("cache_write_tokens", 5.0, 1_000_000.0)));
        assert!(rules.contains(&("cache_write_1h_tokens", 8.0, 1_000_000.0)));
        assert!(rules.contains(&("reasoning_tokens", 12.0, 1_000_000.0)));
        assert!(rules.contains(&("audio_input_tokens", 8.0, 1_000_000.0)));
        assert!(rules.contains(&("call_code_execution", 0.05, 1.0)));
        assert!(rules.contains(&("call_tool", 0.01, 1.0)));
    }

    #[test]
    fn stt_variants_default_and_generated_token_rows_are_priced() {
        let response = json!({"data": [
            {
                "id": "deepgram/nova-3",
                "type": "internal/speech-to-text/submit",
                "pricing": {
                    "kind": "variants",
                    "units": [{"name": "second", "origin": "generated", "price": null, "per": 1}],
                    "variants": [
                        {"when": {"language": "multi"}, "price": 8.6667e-05, "unit": "second", "per": 1},
                        {"when": {}, "price": 7.1667e-05, "unit": "second", "per": 1}
                    ]
                }
            },
            {
                "id": "openai/gpt-4o-mini-transcribe",
                "type": "internal/speech-to-text/submit",
                "pricing": {"kind": "fixed", "units": [
                    {"name": "token", "origin": "generated", "author": "model", "phase": "inference", "price": 5, "per": 1000000}
                ]}
            }
        ]});
        let (_, _, models) = models_from_response(&response).expect("maps");
        let nova = models
            .iter()
            .find(|m| m.declared_name == "deepgram/nova-3")
            .unwrap();
        assert_eq!(
            nova.price
                .rules
                .iter()
                .find(|r| r.measure == "seconds")
                .map(|r| (r.rate, r.per)),
            Some((7.1667e-05, 1.0))
        );
        assert_eq!(
            nova.price
                .rules
                .iter()
                .find(|r| r.measure == "usd")
                .map(|r| (r.rate, r.per)),
            Some((1.0, 1.0))
        );
        let openai = models
            .iter()
            .find(|m| m.declared_name == "openai/gpt-4o-mini-transcribe")
            .unwrap();
        let (rate, per) = openai
            .price
            .rules
            .iter()
            .find(|r| r.measure == "seconds")
            .map(|r| (r.rate, r.per))
            .unwrap();
        assert!((rate / per - 5.0 * 6.0 / 1e6).abs() < 1e-12);
    }

    #[test]
    fn media_and_tool_prices_and_names_follow_d291_d294() {
        let rows = json!({"data": [
            media_row("flux/schnell", "openai/image-generations", json!({
                "kind": "fixed",
                "units": [
                    {"name": "megapixel", "measure": "output", "price": 0.003, "per": 1},
                    {"name": "generation", "measure": "count", "price": 0, "per": 1}
                ]
            })),
            media_row("pixverse/swap", "internal/video-generations/submit", json!({
                "kind": "fixed",
                "units": [{"name": "second", "measure": "computation", "price": 0.1, "per": 1}]
            })),
            media_row("pixverse/swap", "internal/video-masks", json!({
                "kind": "fixed",
                "units": [{"name": "generation", "measure": "count", "price": 0.0089888, "per": 1}]
            })),
            media_row("aimlapi/seedream", "openai/image-generations", json!({
                "kind": "variants",
                "units": [{"name": "payload", "measure": "count", "price": 0.0096, "per": 1}],
                "variants": [
                    {"when": {"size": "2K"}, "price": 0.042, "unit": "generation", "per": 1},
                    {"when": {"size": "1K"}, "price": 0.024, "unit": "generation", "per": 1}
                ]
            })),
            media_row("meshy/meshy-6-image-to-3d", "openai/image-generations", json!({
                "kind": "fixed",
                "units": [{"name": "generation", "measure": "count", "price": 0.8, "per": 1}]
            })),
            media_row("mureka/file-upload", "internal/audio-generations/preprocess", json!({
                "kind": "fixed",
                "units": [{"name": "generation", "measure": "count", "price": 0, "per": 1}]
            }))
        ]});
        let media = media_candidates(&rows).expect("media");
        assert_eq!(media.len(), 6);
        let flux = media.iter().find(|m| m.model_id == "flux/schnell").unwrap();
        assert_eq!(
            listed_rules(&flux.price),
            vec![("megapixels", 0.003, 1.0), ("usd", 1.0, 1.0)]
        );
        assert_eq!(flux.flow, MediaFlow::ImageGenerate);
        assert_eq!(flux.timeout_ms, 300_000);
        let seedream = media
            .iter()
            .find(|m| m.model_id == "aimlapi/seedream")
            .unwrap();
        assert_eq!(
            listed_rules(&seedream.price),
            vec![("calls", 0.024, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(seedream.description.contains("from $0.024 per generation"));
        let mesh = media
            .iter()
            .find(|m| m.model_id == "meshy/meshy-6-image-to-3d")
            .unwrap();
        assert!(mesh.tags.contains(&"3d".to_string()));
        assert_eq!(mesh.timeout_ms, 600_000);
        let preprocess = media
            .iter()
            .find(|m| m.model_id == "mureka/file-upload")
            .unwrap();
        assert_eq!(listed_rules(&preprocess.price), vec![("calls", 0.0, 1.0)]);
        assert_eq!(preprocess.timeout_ms, 300_000);
        let swap_mask = media
            .iter()
            .find(|m| m.flow == MediaFlow::VideoMask && m.model_id == "pixverse/swap")
            .unwrap();
        assert_eq!(
            listed_rules(&swap_mask.price),
            vec![("calls", 0.0089888, 1.0)]
        );
        let swap_video = media
            .iter()
            .find(|m| m.flow == MediaFlow::VideoGenerate && m.model_id == "pixverse/swap")
            .unwrap();
        assert_eq!(swap_video.timeout_ms, 1_800_000);
        assert_eq!(
            listed_rules(&swap_video.price),
            vec![("seconds", 0.1, 1.0), ("usd", 1.0, 1.0)]
        );

        let tools = tools_from_response(&json!({"data": [
            tool_item("accuweather/list-cities", json!({"type": "per_call", "amount_usd": 0.013, "requires_max_cost": false})),
            tool_item("akta/v1-filters-list", json!({"type": "per_call", "amount_usd": 0, "requires_max_cost": false})),
            tool_item("dataforseo/backlinks-anchors", json!({"type": "per_unit", "amount_usd": 1.8447, "unit": "result", "unit_price_usd": 0.000047, "requires_max_cost": true})),
            tool_item("search1api/news", json!({"type": "tiered", "amount_usd": 0.0026, "min_usd": 0.0013, "max_usd": 0.0026, "requires_max_cost": true})),
            tool_item("ahrefs/keywords-explorer-overview", json!({"type": "passthrough", "amount_usd": null, "requires_max_cost": true}))
        ]}))
        .expect("tools");
        assert_eq!(tools.len(), 5);
        let accu = tools
            .iter()
            .find(|t| t.tool_id == "accuweather/list-cities")
            .unwrap();
        assert_eq!(
            listed_rules(&accu.price),
            vec![("calls", 0.013, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(accu.description.contains("accuweather/list-cities"));
        assert!(accu.description.contains("per call $0.013"));
        assert!(accu.tags.contains(&"accuweather".to_string()));
        let free = tools
            .iter()
            .find(|t| t.tool_id == "akta/v1-filters-list")
            .unwrap();
        assert_eq!(
            listed_rules(&free.price),
            vec![("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(free.tags.contains(&"free".to_string()));
        let unit = tools
            .iter()
            .find(|t| t.tool_id == "dataforseo/backlinks-anchors")
            .unwrap();
        assert_eq!(
            listed_rules(&unit.price),
            vec![("calls", 0.000047, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(unit.description.contains("per result"));
        assert!(unit.description.contains("min request $1.8447"));
        assert!(unit.description.contains("requires max_cost_usd"));
        assert!(unit.requires_max_cost);
        let tiered = tools
            .iter()
            .find(|t| t.tool_id == "search1api/news")
            .unwrap();
        assert_eq!(
            listed_rules(&tiered.price),
            vec![("calls", 0.0013, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(tiered.description.contains("max $0.0026"));
        let pass = tools
            .iter()
            .find(|t| t.tool_id == "ahrefs/keywords-explorer-overview")
            .unwrap();
        assert_eq!(
            listed_rules(&pass.price),
            vec![("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]
        );
        assert!(pass.description.contains("passthrough"));
        assert!(pass.requires_max_cost);
    }

    #[test]
    fn names_preserve_dots_and_hash_collisions() {
        let rows = json!({"data": [
            media_row("google/gemini-3.1-flash-lite-image", "openai/image-generations", json!({"kind": "fixed", "units": []})),
            media_row("google/gemini-3-1-flash-lite-image", "openai/image-generations", json!({"kind": "fixed", "units": []})),
            media_row("a_b/c", "internal/video-masks", json!({"kind": "fixed", "units": []})),
            media_row("a.b/c", "internal/video-masks", json!({"kind": "fixed", "units": []}))
        ]});
        let media = media_candidates(&rows).expect("media");
        let tools = tools_from_response(&json!({"data": [
            tool_item("a/b", json!({"type": "per_call", "amount_usd": 0})),
            tool_item("a-b", json!({"type": "per_call", "amount_usd": 0}))
        ]}))
        .expect("tools");
        let (media_names, tool_names) = assign_names(&media, &tools);
        let all: Vec<&String> = media_names.iter().chain(tool_names.iter()).collect();
        let unique: BTreeSet<&String> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len());
        let mcp: BTreeSet<String> = all.iter().map(|name| normalized_mcp_chars(name)).collect();
        assert_eq!(mcp.len(), all.len());
        // Tools a/b and a-b slug to the same base and get a deterministic hash suffix.
        assert_ne!(tool_names[0], tool_names[1]);
        assert!(
            tool_names
                .iter()
                .any(|name| name.starts_with("aimlapi_tools_a_b")
                    && name.len() > "aimlapi_tools_a_b".len())
        );
        // Media with a_b vs a.b (same flow video_mask): mcp normalization maps both '.' and
        // '_' to '_' → one of them receives the sha256 suffix.
        assert!(all.iter().all(|name| name.chars().count() <= 128));
        assert!(media_names.iter().all(|name| name.chars().count() <= 100));
    }

    #[test]
    fn inner_names_roundtrip_through_compacted_schema_and_controls() {
        let input = json!({
            "type": "object",
            "required": ["country_code"],
            "properties": {
                "country_code": {"type": "string", "description": "ISO code"}
            },
            "additionalProperties": false
        });
        assert!(!tool_nested(&input));
        let (schema, unavailable) =
            build_tool_schema(&input, false, true, "accuweather/list-cities");
        assert!(!unavailable);
        let value: Value = serde_json::from_str(&schema).expect("json");
        assert!(value["properties"].get("country_code").is_some());
        assert!(value["properties"].get("max_cost_usd").is_some());
        assert_eq!(value["properties"]["max_cost_usd"]["default"], 0.25);
        assert!(
            value["properties"]["max_cost_usd"]["description"]
                .as_str()
                .unwrap()
                .contains("0.25")
        );
        assert!(value["properties"].get("wait_ms").is_some());
        assert!(value["properties"].get("prefer").is_some());
        assert_eq!(value["required"], json!(["country_code"]));

        let colliding = json!({
            "type": "object",
            "required": ["input"],
            "properties": {"input": {"type": "array", "items": {"type": "string"}}}
        });
        assert!(tool_nested(&colliding));
        let (schema, unavailable) = build_tool_schema(&colliding, true, false, "apify/x");
        assert!(!unavailable);
        let value: Value = serde_json::from_str(&schema).expect("json");
        assert_eq!(value["required"], json!(["input"]));
        assert_eq!(value["properties"]["input"]["type"], "object");
        assert_eq!(
            value["properties"]["input"]["properties"]["input"]["type"],
            "array"
        );
        assert!(value["properties"].get("max_cost_usd").is_some());
        assert!(value["properties"].get("prefer").is_some());
        // unknown own schema → compacted generic object with unavailable tag only when over cap
        let huge = json!({"type": "object", "properties": (0..400).map(|i| (format!("f{i}"), json!({"type":"string","enum":["a".repeat(40)]}))).collect::<Map<String, Value>>()});
        let (schema, unavailable) = build_tool_schema(&huge, false, false, "x/y");
        assert!(unavailable);
        assert_eq!(schema, generic_schema("x/y"));
    }

    #[test]
    fn media_schema_strips_model_and_keeps_root_anyof() {
        let doc = json!({
            "paths": {"/v2/video/generations": {"post": {
                "requestBody": {"content": {"application/json": {"schema": {
                    "anyOf": [
                        {"type": "object", "properties": {"model": {"type": "string"}, "prompt": {"type": "string"}}, "required": ["model", "prompt"]},
                        {"type": "object", "properties": {"model": {"type": "string"}, "image_url": {"type": "string"}}, "required": ["model", "image_url"]}
                    ]
                }}}}
            }}}
        });
        let (schema, _, unavailable) =
            media_schema(&doc, MediaFlow::VideoGenerate, "minimax/h3-lite");
        assert!(!unavailable);
        let value: Value = serde_json::from_str(&schema).expect("json");
        assert_eq!(value["anyOf"].as_array().unwrap().len(), 2);
        for branch in value["anyOf"].as_array().unwrap() {
            assert!(branch["properties"].get("model").is_none());
        }
        let missing = json!({"paths": {"/x": {"post": {}}}});
        let (schema, _, unavailable) = media_schema(&missing, MediaFlow::Ocr, "m/x");
        assert!(unavailable);
        assert_eq!(schema, generic_schema("m/x"));
    }

    fn full_fixture() -> (Value, Value, Value, Value, Value) {
        let models = json!({"data": [
            chat_row("aimlapi/chat", "openai/chat-completions", 1.0, 0.1, 2.0),
            media_row("flux/schnell", "openai/image-generations", json!({
                "kind": "fixed",
                "units": [{"name": "megapixel", "measure": "output", "price": 0.003, "per": 1}]
            }))
        ]});
        let tools = json!({"data": [
            tool_item("accuweather/list-cities", json!({"type": "per_call", "amount_usd": 0.013, "requires_max_cost": false})),
            tool_item("apify/axesso-data-amazon-reviews-scraper", json!({"type": "per_call", "amount_usd": 0.01, "requires_max_cost": false}))
        ]});
        let docs = json!({"paths": {"/v1/images/generations": {"post": {
            "requestBody": {"content": {"application/json": {"schema": {
                "type": "object",
                "properties": {"model": {"type": "string"}, "prompt": {"type": "string"}},
                "required": ["model", "prompt"]
            }}}}
        }}}});
        let inspect_accu = json!({"status": "ok", "input_schema": {
            "type": "object",
            "required": ["country_code"],
            "properties": {"country_code": {"type": "string"}},
            "additionalProperties": false
        }});
        let inspect_apify = json!({"status": "ok", "input_schema": {
            "type": "object",
            "required": ["input"],
            "properties": {"input": {"type": "array", "items": {"type": "string"}}},
            "additionalProperties": false
        }});
        (models, tools, docs, inspect_accu, inspect_apify)
    }

    fn drive_sync(
        fetch: &mut MockFetch,
        now: &mut dyn FnMut() -> u64,
        waits: &mut Vec<u64>,
        key: Option<&str>,
        path: &Path,
        tmp: &Path,
    ) -> Result<(), ProviderError> {
        let mut wait = |ms: u64| waits.push(ms);
        sync_inner(
            key,
            "https://api.aimlapi.com/v1",
            "https://tools.aimlapi.com",
            fetch,
            &mut wait,
            now,
            path.to_str().unwrap(),
            tmp.to_str().unwrap(),
        )
    }

    #[test]
    fn sync_v2_round_trip_cache_reuse_and_v1_fallback() {
        let dir = std::env::temp_dir().join(format!("aimlapi-catalog-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        let (models, tools, docs, inspect_accu, inspect_apify) = full_fixture();
        let mut fetch = MockFetch::new();
        // lists, docsJson, two inspects (media then tools in order)
        fetch.push(200, models);
        fetch.push(200, tools);
        fetch.push(200, docs);
        fetch.push(200, inspect_accu);
        fetch.push(200, inspect_apify);
        let mut now = || 1_000u64;
        let mut waits = Vec::new();
        drive_sync(&mut fetch, &mut now, &mut waits, Some("key"), &path, &tmp).expect("sync");
        let contents = std::fs::read_to_string(&path).expect("snapshot");
        let root: Value = serde_json::from_str(&contents).expect("json");
        assert_eq!(root["schema_version"], 2);
        assert_eq!(root["models"].as_array().unwrap().len(), 1);
        let entries = root["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"aimlapi_image_generate_flux_schnell"));
        assert!(names.contains(&"aimlapi_tools_accuweather_list_cities"));
        let media = entries
            .iter()
            .find(|e| e["name"] == "aimlapi_image_generate_flux_schnell")
            .unwrap();
        let schema: Value = serde_json::from_str(media["input_schema"].as_str().unwrap()).unwrap();
        assert!(schema["properties"].get("model").is_none());
        assert_eq!(media["flow"], "image_generate");
        assert_eq!(media["model_id"], "flux/schnell");
        assert_eq!(media["price"]["rules"][0]["measure"], "megapixels");
        assert_eq!(media["timeout_ms"], 300_000);
        let accu = entries
            .iter()
            .find(|e| e["name"] == "aimlapi_tools_accuweather_list_cities")
            .unwrap();
        assert_eq!(accu["tool_id"], "accuweather/list-cities");
        assert_eq!(accu["nested"], false);
        let accu_schema: Value =
            serde_json::from_str(accu["input_schema"].as_str().unwrap()).unwrap();
        assert!(accu_schema["properties"]["country_code"].is_object());
        assert!(accu_schema["properties"]["max_cost_usd"].is_object());
        let apify = entries
            .iter()
            .find(|e| e["name"].as_str().unwrap().contains("apify"))
            .unwrap();
        assert_eq!(apify["nested"], true);
        let apify_schema: Value =
            serde_json::from_str(apify["input_schema"].as_str().unwrap()).unwrap();
        assert!(apify_schema["properties"]["input"]["properties"]["input"].is_object());

        // describe round-trip: schema v2 parses into models + entries.
        let parsed = parse_snapshot(&contents).expect("v2 parses");
        assert_eq!(parsed.models.len(), 1);
        assert_eq!(parsed.entries.len(), 3);
        assert_eq!(
            entry_meta_from_contents(&contents, "aimlapi_image_generate_flux_schnell")
                .unwrap()
                .flow,
            Some(MediaFlow::ImageGenerate)
        );
        assert_eq!(
            entry_meta_from_contents(&contents, "aimlapi_tools_accuweather_list_cities")
                .unwrap()
                .tool_id
                .as_deref(),
            Some("accuweather/list-cities")
        );

        // Second sync with unchanged lists: all schemas reused (no docs/inspect requests).
        let (models, tools, _, _, _) = full_fixture();
        let mut fetch2 = MockFetch::new();
        fetch2.push(200, models);
        fetch2.push(200, tools);
        let mut now2 = || 2_000u64;
        let mut waits2 = Vec::new();
        drive_sync(
            &mut fetch2,
            &mut now2,
            &mut waits2,
            Some("key"),
            &path,
            &tmp,
        )
        .expect("resync");
        assert_eq!(
            fetch2.requests.len(),
            2,
            "repeat sync reuses cached schemas"
        );
        let reused: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let reused_media = reused["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "aimlapi_image_generate_flux_schnell")
            .unwrap()
            .clone();
        assert_eq!(reused_media["input_schema"], media["input_schema"]);
        assert_eq!(reused_media["refreshed_ms"], 1_000);

        // v1 snapshot → baseline (parse returns None), malformed → None.
        assert!(parse_snapshot(r#"{"schema_version":1,"models":[],"entries":[]}"#).is_none());
        assert!(parse_snapshot("not json").is_none());

        // A later sync on a v1 snapshot refetches everything and writes v2.
        std::fs::write(&path, r#"{"schema_version":1,"models":[],"entries":[]}"#).unwrap();
        let (models, tools, docs, inspect_accu, inspect_apify) = full_fixture();
        let mut fetch3 = MockFetch::new();
        fetch3.push(200, models);
        fetch3.push(200, tools);
        fetch3.push(200, docs);
        fetch3.push(200, inspect_accu);
        fetch3.push(200, inspect_apify);
        drive_sync(
            &mut fetch3,
            &mut now2,
            &mut Vec::new(),
            Some("key"),
            &path,
            &tmp,
        )
        .expect("v1 upgrade");
        let upgraded: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(upgraded["schema_version"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn entry_meta_from_contents(contents: &str, name: &str) -> Option<EntryMeta> {
        let root: Value = serde_json::from_str(contents).ok()?;
        if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
            return None;
        }
        root.get("entries")?
            .as_array()?
            .iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
            .and_then(parse_entry)
            .map(|parsed| parsed.meta)
    }

    #[test]
    fn sync_retries_429_with_backoff_and_falls_back_on_failure() {
        let dir = std::env::temp_dir().join(format!("aimlapi-catalog-429-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        let (models, tools, docs, _inspect_accu, inspect_apify) = full_fixture();
        let mut fetch = MockFetch::new();
        fetch.push(200, models);
        fetch.push(200, tools);
        // docs: 429 with Retry-After: 2, then 200.
        fetch.push_headers(
            429,
            &[("Retry-After", "2")],
            json!({"error": {"message": "slow down"}}),
        );
        fetch.push(200, docs);
        // first inspect: 429, 429, 429 → after 3 attempts → generic + schema_unavailable.
        fetch.push(429, json!({"error": {"message": "slow down"}}));
        fetch.push(429, json!({"error": {"message": "slow down"}}));
        fetch.push(429, json!({"error": {"message": "slow down"}}));
        fetch.push(200, inspect_apify);
        let mut now = || 1_000u64;
        let mut waits = Vec::new();
        drive_sync(&mut fetch, &mut now, &mut waits, Some("key"), &path, &tmp).expect("sync");
        assert_eq!(waits.first().copied(), Some(2_000));
        assert_eq!(waits.len(), 3);
        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let entries = root["entries"].as_array().unwrap();
        let accu = entries
            .iter()
            .find(|e| e["name"] == "aimlapi_tools_accuweather_list_cities")
            .unwrap();
        assert_eq!(accu["schema_unavailable"], true);
        assert!(
            accu["tags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t == "schema_unavailable")
        );
        assert_eq!(
            accu["input_schema"],
            generic_schema("accuweather/list-cities")
        );
        let media = entries
            .iter()
            .find(|e| e["name"] == "aimlapi_image_generate_flux_schnell")
            .unwrap();
        assert_eq!(media["schema_unavailable"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_keeps_previous_snapshot_when_primary_list_fails_and_skips_inspect_without_key() {
        let dir = std::env::temp_dir().join(format!("aimlapi-catalog-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        std::fs::write(&path, "previous").unwrap();
        let mut fetch = MockFetch::new();
        fetch.push(500, json!({"error": {"message": "boom"}}));
        let mut now = || 1_000u64;
        let err = drive_sync(
            &mut fetch,
            &mut now,
            &mut Vec::new(),
            Some("key"),
            &path,
            &tmp,
        )
        .expect_err("models list failure");
        assert_eq!(err.status, 500);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous");

        // Keyless sync: lists + docs fetched, inspects skipped → generic + schema_unavailable.
        let (models, tools, docs, _, _) = full_fixture();
        let mut fetch = MockFetch::new();
        fetch.push(200, models);
        fetch.push(200, tools);
        fetch.push(200, docs);
        drive_sync(&mut fetch, &mut now, &mut Vec::new(), None, &path, &tmp).expect("keyless");
        assert_eq!(fetch.requests.len(), 3, "no inspect requests without a key");
        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for entry in root["entries"].as_array().unwrap() {
            if entry["kind"] == "tool" {
                assert_eq!(entry["schema_unavailable"], true);
                assert!(
                    entry["tags"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t == "schema_unavailable")
                );
            } else {
                assert_eq!(entry["schema_unavailable"], false);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn baseline_precedence_snapshot_wins_and_generics_stay() {
        let (models, tools, docs, inspect_accu, inspect_apify) = full_fixture();
        // The snapshot models + entries merge logic lives in lib.rs; here assert that the
        // snapshot carries live prices for a baseline id (openai/gpt-4o-mini is not in the
        // fixture, so use the round-trip parser on a crafted snapshot).
        let _ = (models, tools, docs, inspect_accu, inspect_apify);
        let snapshot = json!({
            "schema_version": 2,
            "models": [{
                "declared_name": "openai/gpt-4o-mini",
                "surface": "chat",
                "capabilities": ["streaming"],
                "price": {"currency": "USD", "rules": [{"measure": "input_tokens", "rate": 9.0, "per": 1000000}]}
            }],
            "entries": [{
                "kind": "media",
                "name": "aimlapi_image_generate_flux_schnell",
                "description": "image",
                "input_schema": "{\"type\":\"object\"}",
                "tags": ["aimlapi", "media"],
                "price": {"currency": "USD", "rules": [{"measure": "calls", "rate": 0.003, "per": 1}, {"measure": "usd", "rate": 1.0, "per": 1}]},
                "timeout_ms": 300000,
                "flow": "image_generate",
                "model_id": "flux/schnell",
                "cache_key": "media|openai/image-generations|flux/schnell",
                "fingerprint": "abc",
                "refreshed_ms": 1,
                "schema_unavailable": false
            }]
        });
        let parsed = parse_snapshot(&snapshot.to_string()).expect("parses");
        assert_eq!(parsed.models.len(), 1);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.models[0].price.rules[0].rate, 9.0);
        // generic names stay alongside snapshot entries (merged in lib.rs)
        assert_eq!(
            parsed.entries[0].manifest.name,
            "aimlapi_image_generate_flux_schnell"
        );
    }

    #[test]
    fn validate_snapshot_rejects_oversized_schema_and_duplicate_names() {
        let base_entry = |name: &str, schema: String| SnapshotEntry {
            kind: EntryKind::Tool,
            name: name.to_string(),
            description: "d".to_string(),
            input_schema: schema,
            output_schema: None,
            tags: vec!["aimlapi".to_string()],
            price: price(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]),
            timeout_ms: None,
            flow: None,
            model_id: None,
            tool_id: Some("t/id".to_string()),
            nested: false,
            requires_max_cost: false,
            cache_key: "tool|t/id".to_string(),
            fingerprint: "f".to_string(),
            refreshed_ms: 1,
            schema_unavailable: false,
        };
        let entry = base_entry("aimlapi_tools_x", r#"{"type":"object"}"#.to_string());
        assert!(validate_snapshot(&[], std::slice::from_ref(&entry)).is_ok());
        let dup = validate_snapshot(&[], &[entry.clone(), entry.clone()]).expect_err("dup");
        assert_eq!(dup.code, "internal");
        let big = format!(
            r#"{{"type":"object","description":"{}"}}"#,
            "x".repeat(MAX_SCHEMA_BYTES)
        );
        let err = validate_snapshot(&[], &[base_entry("aimlapi_tools_big", big)]).expect_err("big");
        assert!(err.message.contains("input_schema"));
        let mut too_many_tags = entry.clone();
        too_many_tags.tags = (0..17).map(|i| format!("t{i}")).collect();
        assert!(validate_snapshot(&[], &[too_many_tags]).is_err());
    }

    #[test]
    fn refresh_selection_picks_oldest_unchanged_only() {
        let mut cache = BTreeMap::new();
        for (key, fp, refreshed) in [
            ("media|a", "fp-a", 10u64),
            ("media|b", "fp-b", 30),
            ("media|c", "fp-c", 20),
            ("media|changed", "old", 5),
        ] {
            cache.insert(
                key.to_string(),
                CachedSchema {
                    input_schema: "{}".to_string(),
                    output_schema: None,
                    fingerprint: fp.to_string(),
                    refreshed_ms: refreshed,
                },
            );
        }
        let mut fps = BTreeMap::new();
        fps.insert("media|a".to_string(), "fp-a".to_string());
        fps.insert("media|b".to_string(), "fp-b".to_string());
        fps.insert("media|c".to_string(), "fp-c".to_string());
        fps.insert("media|changed".to_string(), "new".to_string());
        let selected = refresh_selection(&cache, &fps, 2);
        assert_eq!(
            selected.into_iter().collect::<Vec<_>>(),
            vec!["media|a".to_string(), "media|c".to_string()]
        );
    }

    #[test]
    fn keyless_sync_bounds_docs_fetch_but_keyed_sync_is_unbounded() {
        let dir =
            std::env::temp_dir().join(format!("aimlapi-catalog-keyless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        let (models, tools, _docs, _, _) = full_fixture();
        // Clock jumps past the keyless schema budget after the list fetches.
        let ticks = std::cell::Cell::new(0u64);
        let mut now = || {
            let value = ticks.get();
            ticks.set(value + 100_000);
            value
        };
        let mut fetch = MockFetch::new();
        fetch.push(200, models.clone());
        fetch.push(200, tools.clone());
        drive_sync(&mut fetch, &mut now, &mut Vec::new(), None, &path, &tmp).expect("keyless");
        assert_eq!(fetch.requests.len(), 2, "keyless docs skipped after budget");
        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for entry in root["entries"].as_array().unwrap() {
            assert_eq!(entry["schema_unavailable"], true, "{}", entry["name"]);
        }
        // A keyed sync with the same clock still fetches docs (and inspects).
        let (models, tools, docs, inspect_accu, inspect_apify) = full_fixture();
        let mut fetch = MockFetch::new();
        fetch.push(200, models);
        fetch.push(200, tools);
        fetch.push(200, docs);
        fetch.push(200, inspect_accu);
        fetch.push(200, inspect_apify);
        let mut now_keyed = || 1_000u64;
        drive_sync(
            &mut fetch,
            &mut now_keyed,
            &mut Vec::new(),
            Some("key"),
            &path,
            &tmp,
        )
        .expect("keyed");
        assert_eq!(fetch.requests.len(), 5, "keyed docs + inspects");
        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let media = root["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "aimlapi_image_generate_flux_schnell")
            .unwrap();
        assert_eq!(media["schema_unavailable"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unavailable_tag_keeps_its_slot_when_the_candidate_already_has_max_tags() {
        let mut tags: Vec<String> = (0..MAX_TAGS).map(|index| format!("tag{index}")).collect();
        push_unavailable_tag(&mut tags, true);
        tags.truncate(MAX_TAGS);
        assert_eq!(tags.len(), MAX_TAGS);
        assert_eq!(tags.last().map(String::as_str), Some("schema_unavailable"));
        assert!(!tags.iter().any(|tag| tag == "tag15"));
        // Existing marker and non-unavailable candidates are left untouched.
        let mut has = vec!["schema_unavailable".to_string()];
        push_unavailable_tag(&mut has, true);
        assert_eq!(has.len(), 1);
        let mut none = vec!["a".to_string()];
        push_unavailable_tag(&mut none, false);
        assert_eq!(none, vec!["a".to_string()]);
    }
}
