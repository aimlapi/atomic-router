//! OpenRouter provider module (`openrouter`) for atomic-router (D125).
//!
//! Covers `chat` (non-streaming + SSE streaming, tool calls, extensions passthrough for
//! reasoning controls, usage/cost) and `embedding` against the OpenAI-compatible API at
//! `https://openrouter.ai/api/v1`. Models and prices are static in `describe()` (D119),
//! taken from a live `GET /api/v1/models` and `GET /api/v1/embeddings/models` snapshot
//! (2026-12-24); no `/v1/models` call is made at describe/install/request time.
//! `invoke()` maps the normalized envelopes to upstream requests and parses upstream
//! responses back into normalized envelopes; no retries, no panics on malformed bodies.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
const CATALOG_TTL_S: u32 = 86400;
const SNAPSHOT_PATH: &str = "/data/catalog.json";
const SNAPSHOT_SCHEMA_VERSION: u64 = 1;
const MAX_MODELS: usize = 8192;
const CHAT_REQUEST_SCHEMA: &str = "atomic-router.chat.request/v1";
const CHAT_RESPONSE_SCHEMA: &str = "atomic-router.chat.response/v1";
const CHAT_EVENT_SCHEMA: &str = "atomic-router.chat.event/v1";
const EMBEDDING_REQUEST_SCHEMA: &str = "atomic-router.embedding.request/v1";
const EMBEDDING_RESPONSE_SCHEMA: &str = "atomic-router.embedding.response/v1";

fn price_rules(rules: &[(&str, f64, f64)]) -> Price {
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

/// A chat model priced per 1M tokens. `cached` is `None` when the live catalogue publishes
/// no `input_cache_read` rate; the price-rule convention then makes cached tokens cost 0
/// (a measure with no rule costs 0, `data-shapes.md` §3).
fn chat_model(
    name: &str,
    capabilities: &[&str],
    input: f64,
    cached: Option<f64>,
    output: f64,
) -> Model {
    let mut rules = vec![("input_tokens", input, 1_000_000.0)];
    if let Some(cached) = cached {
        rules.push(("cached_input_tokens", cached, 1_000_000.0));
    }
    rules.push(("output_tokens", output, 1_000_000.0));
    Model {
        declared_name: name.to_string(),
        surface: Surface::Chat,
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
        price: price_rules(&rules),
        timeout_ms: None,
    }
}

fn embedding_model(name: &str, input: f64) -> Model {
    Model {
        declared_name: name.to_string(),
        surface: Surface::Embedding,
        capabilities: vec![],
        price: price_rules(&[("input_tokens", input, 1_000_000.0)]),
        timeout_ms: None,
    }
}

fn setting(
    name: &str,
    kind: SettingKind,
    required: bool,
    default: Option<&str>,
    description: &str,
) -> Setting {
    Setting {
        name: name.to_string(),
        kind,
        required,
        default: default.map(str::to_string),
        description: Some(description.to_string()),
    }
}

fn static_models() -> Vec<Model> {
    vec![
        // Cheapest paid chat models (input / cached / output per 1M tokens):
        // deepseek/deepseek-v4.1-flash-1214 — ctx 1,048,576, text+image.
        chat_model(
            "deepseek/deepseek-v4.1-flash-1214",
            &["streaming", "tools", "vision", "reasoning"],
            0.02,
            Some(0.018),
            0.10,
        ),
        // qwen/qwen4-35b-a3b — ctx 1,048,576, text+image+video, no published cache rate.
        chat_model(
            "qwen/qwen4-35b-a3b",
            &["streaming", "tools", "vision", "reasoning"],
            0.02,
            None,
            0.15,
        ),
        // nvidia/nemotron-3.5-lightning — ctx 262,144, text.
        chat_model(
            "nvidia/nemotron-3.5-lightning",
            &["streaming", "tools", "reasoning"],
            0.025,
            Some(0.005),
            0.10,
        ),
        // mistralai/mistral-nemo — ctx 131,072, text, no published cache rate.
        chat_model(
            "mistralai/mistral-nemo",
            &["streaming", "tools"],
            0.029,
            None,
            0.03,
        ),
        // Strong popular models across vendors:
        // anthropic/claude-sonnet-4.6 — ctx 1,000,000.
        chat_model(
            "anthropic/claude-sonnet-4.6",
            &["streaming", "tools", "vision", "reasoning"],
            3.0,
            Some(0.30),
            15.0,
        ),
        // openai/gpt-5.5 — ctx 1,050,000 (base rate; >272k prompt tokens is tiered).
        chat_model(
            "openai/gpt-5.5",
            &["streaming", "tools", "vision", "reasoning"],
            5.0,
            Some(0.50),
            30.0,
        ),
        // google/gemini-3.5-flash — ctx 1,048,576, text+image+audio+video.
        chat_model(
            "google/gemini-3.5-flash",
            &["streaming", "tools", "vision", "reasoning", "audio_in"],
            1.5,
            Some(0.15),
            9.0,
        ),
        // deepseek/deepseek-v3.2 — ctx 163,840, text.
        chat_model(
            "deepseek/deepseek-v3.2",
            &["streaming", "tools", "reasoning"],
            0.26,
            Some(0.13),
            0.38,
        ),
        // meta-llama/llama-4-maverick — ctx 524,288, text+image.
        chat_model(
            "meta-llama/llama-4-maverick",
            &["streaming", "tools", "vision"],
            0.35,
            Some(0.17),
            1.0,
        ),
        // qwen/qwen3.8-max-0902 — ctx 1,000,000, text+image+video.
        chat_model(
            "qwen/qwen3.8-max-0902",
            &["streaming", "tools", "vision", "reasoning"],
            2.0,
            Some(0.25),
            6.0,
        ),
        // x-ai/grok-4.7 — ctx 500,000 (base rate; >=200k prompt tokens is tiered).
        chat_model(
            "x-ai/grok-4.7",
            &["streaming", "tools", "vision", "reasoning"],
            2.0,
            Some(0.50),
            6.0,
        ),
        // mistralai/mistral-large-4-0 — ctx 1,048,576, text+image.
        chat_model(
            "mistralai/mistral-large-4-0",
            &["streaming", "tools", "vision", "reasoning"],
            0.70,
            Some(0.07),
            2.10,
        ),
        // Free chat models (:free): zero prompt/completion price, no cache rate.
        // z-ai/glm-5.3:free — ctx 1,048,576, text.
        chat_model(
            "z-ai/glm-5.3:free",
            &["streaming", "tools", "reasoning"],
            0.0,
            None,
            0.0,
        ),
        // google/gemma-4-31b-it:free — ctx 262,144, text+image+video.
        chat_model(
            "google/gemma-4-31b-it:free",
            &["streaming", "tools", "vision", "reasoning"],
            0.0,
            None,
            0.0,
        ),
        // Cheap embedding models:
        // perplexity/pplx-embed-v1-0.6b — ctx 32,000.
        embedding_model("perplexity/pplx-embed-v1-0.6b", 0.004),
        // openai/text-embedding-3-small — ctx 8,192.
        embedding_model("openai/text-embedding-3-small", 0.02),
    ]
}

fn build_descriptor(models: Vec<Model>) -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models,
        entries: vec![],
        skills: vec![],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "OpenRouter API key (Authorization: Bearer)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "OpenRouter OpenAI-compatible base URL",
            ),
            setting(
                "http_referer",
                SettingKind::String,
                false,
                None,
                "Optional HTTP-Referer header for OpenRouter app attribution",
            ),
            setting(
                "title",
                SettingKind::String,
                false,
                None,
                "Optional X-Title header for OpenRouter app attribution",
            ),
        ],
        hosts: vec!["openrouter.ai".to_string()],
        dependencies: vec![],
        catalog_ttl_s: CATALOG_TTL_S,
        oauth: None,
    }
}

/// `describe()` returns the static descriptor plus the persisted live catalog snapshot
/// (D147); a missing or malformed snapshot falls back to the static baseline.
fn descriptor() -> Descriptor {
    let models = load_snapshot_models(Path::new(SNAPSHOT_PATH)).unwrap_or_else(static_models);
    build_descriptor(models)
}

fn surface_token(surface: Surface) -> Option<&'static str> {
    match surface {
        Surface::Chat => Some("chat"),
        Surface::Embedding => Some("embedding"),
        _ => None,
    }
}

fn surface_from_token(token: &str) -> Option<Surface> {
    match token {
        "chat" => Some(Surface::Chat),
        "embedding" => Some(Surface::Embedding),
        _ => None,
    }
}

fn is_valid_capability(value: &str) -> bool {
    matches!(
        value,
        "streaming" | "tools" | "vision" | "reasoning" | "audio_in" | "audio_out"
    )
}

fn model_to_json(model: &Model) -> Value {
    json!({
        "declared_name": model.declared_name,
        "surface": surface_token(model.surface).unwrap_or("chat"),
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

fn model_from_json(value: &Value) -> Option<Model> {
    let declared_name = value.get("declared_name")?.as_str()?.trim();
    if declared_name.is_empty() || declared_name.chars().count() > 128 {
        return None;
    }
    let surface = surface_from_token(value.get("surface")?.as_str()?)?;
    let capabilities = value
        .get("capabilities")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .filter(|capability| is_valid_capability(capability))
        .map(str::to_string)
        .collect::<Vec<_>>();
    let price_value = value.get("price")?;
    if price_value.get("currency")?.as_str()? != "USD" {
        return None;
    }
    let rules_value = price_value.get("rules")?.as_array()?;
    if rules_value.len() > 64 {
        return None;
    }
    let mut rules = Vec::with_capacity(rules_value.len());
    for rule in rules_value {
        let measure = rule.get("measure")?.as_str()?.to_string();
        let rate = rule.get("rate")?.as_f64()?;
        let per = rule.get("per")?.as_f64()?;
        if measure.is_empty() || !rate.is_finite() || rate < 0.0 || !per.is_finite() || per <= 0.0 {
            return None;
        }
        rules.push(PriceRule { measure, rate, per });
    }
    Some(Model {
        declared_name: declared_name.to_string(),
        surface,
        capabilities,
        price: Price {
            currency: "USD".to_string(),
            rules,
        },
        timeout_ms: None,
    })
}

fn snapshot_value(models: &[Model]) -> Value {
    json!({
        "schema_version": SNAPSHOT_SCHEMA_VERSION,
        "models": models.iter().map(model_to_json).collect::<Vec<_>>(),
    })
}

fn parse_snapshot(value: &Value) -> Option<Vec<Model>> {
    if value.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return None;
    }
    let items = value.get("models")?.as_array()?;
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for item in items {
        let Some(model) = model_from_json(item) else {
            continue;
        };
        let token = surface_token(model.surface).unwrap_or("chat");
        if seen.insert((token, model.declared_name.clone())) {
            models.push(model);
        }
    }
    if models.is_empty() {
        return None;
    }
    models.sort_by(|a, b| {
        let a_surface = surface_token(a.surface).unwrap_or("");
        let b_surface = surface_token(b.surface).unwrap_or("");
        a_surface
            .cmp(b_surface)
            .then_with(|| a.declared_name.cmp(&b.declared_name))
    });
    Some(models)
}

fn load_snapshot_models(path: &Path) -> Option<Vec<Model>> {
    let contents = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&contents).ok()?;
    parse_snapshot(&value)
}

fn save_snapshot_models(path: &Path, models: &[Model]) -> Result<(), ProviderError> {
    let bytes = serde_json::to_vec(&snapshot_value(models))
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    let tmp = format!("{}.tmp", path.display());
    std::fs::write(&tmp, &bytes)
        .map_err(|error| provider_error(500, "io_error", format!("write {tmp}: {error}")))?;
    std::fs::rename(&tmp, path)
        .map_err(|error| provider_error(500, "io_error", format!("rename {tmp}: {error}")))?;
    Ok(())
}

/// Parses a per-token USD price string/number into a per-1M-token rate; negative values
/// (`-1` = variable/unknown) and missing fields yield `None`.
fn price_per_million(item: &Value, key: &str) -> Option<f64> {
    let raw = item.get("pricing")?.get(key)?;
    let value: f64 = match raw {
        Value::String(text) => text.trim().parse().ok()?,
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    if value.is_finite() && value >= 0.0 {
        let rate = value * 1_000_000.0;
        Some((rate * 1e9).round() / 1e9)
    } else {
        None
    }
}

fn string_items(value: Option<&Value>) -> Vec<&str> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn modality_has(part: &str, needle: &str) -> bool {
    part.split(['+', ',']).any(|token| token.trim() == needle)
}

fn chat_capabilities(item: &Value) -> Vec<String> {
    let mut capabilities = vec!["streaming".to_string()];
    let params = string_items(item.get("supported_parameters"));
    if params.contains(&"tools") {
        capabilities.push("tools".to_string());
    }
    let architecture = item.get("architecture");
    let input_modalities =
        string_items(architecture.and_then(|value| value.get("input_modalities")));
    let output_modalities =
        string_items(architecture.and_then(|value| value.get("output_modalities")));
    let modality = architecture
        .and_then(|value| value.get("modality"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let (modality_input, modality_output) = modality.split_once("->").unwrap_or((modality, ""));
    let vision = input_modalities.contains(&"image") || modality_has(modality_input, "image");
    if vision {
        capabilities.push("vision".to_string());
    }
    let reasoning = params.contains(&"reasoning")
        || params.contains(&"include_reasoning")
        || params.contains(&"reasoning_effort")
        || item
            .get("reasoning")
            .map(|value| !value.is_null())
            .unwrap_or(false);
    if reasoning {
        capabilities.push("reasoning".to_string());
    }
    if input_modalities.contains(&"audio") || modality_has(modality_input, "audio") {
        capabilities.push("audio_in".to_string());
    }
    if output_modalities.contains(&"audio") || modality_has(modality_output, "audio") {
        capabilities.push("audio_out".to_string());
    }
    capabilities
}

fn chat_price(item: &Value) -> Price {
    let mut rules = Vec::new();
    let mut push = |measure: &str, rate: Option<f64>| {
        if let Some(rate) = rate {
            rules.push(PriceRule {
                measure: measure.to_string(),
                rate,
                per: 1_000_000.0,
            });
        }
    };
    push("input_tokens", price_per_million(item, "prompt"));
    push(
        "cached_input_tokens",
        price_per_million(item, "input_cache_read"),
    );
    push("output_tokens", price_per_million(item, "completion"));
    Price {
        currency: "USD".to_string(),
        rules,
    }
}

fn embedding_price(item: &Value) -> Price {
    let mut rules = Vec::new();
    if let Some(rate) = price_per_million(item, "prompt") {
        rules.push(PriceRule {
            measure: "input_tokens".to_string(),
            rate,
            per: 1_000_000.0,
        });
    }
    Price {
        currency: "USD".to_string(),
        rules,
    }
}

fn model_name(item: &Value) -> Option<&str> {
    item.get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= 128)
}

fn map_chat_item(item: &Value) -> Option<Model> {
    Some(Model {
        declared_name: model_name(item)?.to_string(),
        surface: Surface::Chat,
        capabilities: chat_capabilities(item),
        price: chat_price(item),
        timeout_ms: None,
    })
}

fn map_embedding_item(item: &Value) -> Option<Model> {
    Some(Model {
        declared_name: model_name(item)?.to_string(),
        surface: Surface::Embedding,
        capabilities: Vec::new(),
        price: embedding_price(item),
        timeout_ms: None,
    })
}

fn surface_rank(surface: Surface) -> u8 {
    match surface {
        Surface::Chat => 0,
        Surface::Embedding => 1,
        _ => 2,
    }
}

/// Maps the live `/models` and `/embeddings/models` arrays into descriptor models,
/// deduplicated by `(surface, declared_name)` and capped at `MAX_MODELS`.
fn map_catalog(chat_items: &[Value], embedding_items: &[Value]) -> Vec<Model> {
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();
    for item in chat_items {
        if let Some(model) = map_chat_item(item)
            && seen.insert((surface_rank(model.surface), model.declared_name.clone()))
        {
            models.push(model);
        }
    }
    for item in embedding_items {
        if let Some(model) = map_embedding_item(item)
            && seen.insert((surface_rank(model.surface), model.declared_name.clone()))
        {
            models.push(model);
        }
    }
    models.sort_by(|a, b| {
        surface_rank(a.surface)
            .cmp(&surface_rank(b.surface))
            .then_with(|| a.declared_name.cmp(&b.declared_name))
    });
    models.truncate(MAX_MODELS);
    models
}

fn should_sync_with(api_key: Option<&str>) -> Option<String> {
    api_key
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

/// Public listing headers: the OpenRouter `/models` endpoints are public and the
/// authenticated response filters the list per account (measured 2026-12-24: 489 public
/// vs 457 with the dev key), so sync never sends `Authorization`.
fn public_request_headers(attribution: &Attribution, accept: &str) -> Vec<(String, String)> {
    let mut headers = vec![("accept".to_string(), accept.to_string())];
    if let Some(referer) = &attribution.http_referer {
        headers.push(("HTTP-Referer".to_string(), referer.clone()));
    }
    if let Some(title) = &attribution.title {
        headers.push(("X-Title".to_string(), title.clone()));
    }
    headers
}

/// The injectable host HTTP seam used by the sync path (production: `host_api::http_fetch`;
/// unit tests: canned responses).
type HostFetch<'a> = &'a dyn Fn(&host_api::HttpRequest) -> Result<host_api::HttpResponse, String>;

fn fetch_model_list_with(
    fetch: HostFetch<'_>,
    url: &str,
    attribution: &Attribution,
) -> Result<Vec<Value>, ProviderError> {
    let request = host_api::HttpRequest {
        method: "GET".to_string(),
        url: url.to_string(),
        headers: public_request_headers(attribution, "application/json"),
        body: None,
    };
    let response = fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let value = parse_json_body(&response.body)?;
    value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            provider_error(
                502,
                "upstream_error",
                "openrouter models response has no data array",
            )
        })
}

/// Fetches the live chat and embedding catalogs and maps them to descriptor models.
fn catalog_models_with(
    fetch: HostFetch<'_>,
    base_url: &str,
    attribution: &Attribution,
) -> Result<Vec<Model>, ProviderError> {
    let chat = fetch_model_list_with(fetch, &format!("{base_url}/models"), attribution)?;
    let embeddings =
        fetch_model_list_with(fetch, &format!("{base_url}/embeddings/models"), attribution)?;
    let models = map_catalog(&chat, &embeddings);
    if models.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "openrouter returned no models",
        ));
    }
    Ok(models)
}

/// `sync()`: fetch the live chat and embedding catalogs, map to descriptor models, and
/// write the snapshot atomically. A missing required `api_key` is a no-op (D147).
fn sync_catalog() -> Result<SyncReport, ProviderError> {
    let Some(_api_key) = should_sync_with(setting_nonempty("api_key").as_deref()) else {
        return Ok(SyncReport { message: None });
    };
    let base_url = setting_nonempty("base_url")
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let attribution = Attribution {
        http_referer: setting_nonempty("http_referer"),
        title: setting_nonempty("title"),
    };
    let fetch = |request: &host_api::HttpRequest| host_api::http_fetch(request);
    let models = catalog_models_with(&fetch, &base_url, &attribution)?;
    save_snapshot_models(Path::new(SNAPSHOT_PATH), &models)?;
    Ok(SyncReport {
        message: Some(format!("synced {} models", models.len())),
    })
}

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn setting_nonempty(name: &str) -> Option<String> {
    host_api::get_setting(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn valid_http_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.chars().any(char::is_whitespace) {
        return false;
    }
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    if hostport.is_empty() {
        return false;
    }
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((host, _)) => host,
            None => return false,
        }
    } else if let Some((host, port)) = hostport.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        host
    } else {
        hostport
    };
    !host.is_empty()
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}
#[derive(Default)]
struct Attribution {
    http_referer: Option<String>,
    title: Option<String>,
}

/// Validates the settings `install()` sees. Absent values are tolerated (D87); a present
/// empty `api_key` or a non-http(s) `base_url` is `invalid_setting`; attribution headers
/// must not carry control characters.
fn validate_settings(
    api_key: Option<&str>,
    base_url: Option<&str>,
    http_referer: Option<&str>,
    title: Option<&str>,
) -> Result<(), ProviderError> {
    if let Some(api_key) = api_key
        && api_key.trim().is_empty()
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "api_key must not be empty",
        ));
    }
    if let Some(base_url) = base_url {
        let trimmed = base_url.trim();
        if trimmed.is_empty() || !valid_http_url(trimmed) {
            return Err(provider_error(
                400,
                "invalid_setting",
                "base_url must be an http(s) URL",
            ));
        }
    }
    for (name, value) in [("http_referer", http_referer), ("title", title)] {
        if let Some(value) = value
            && value.chars().any(char::is_control)
        {
            return Err(provider_error(
                400,
                "invalid_setting",
                format!("{name} must not contain control characters"),
            ));
        }
    }
    Ok(())
}

fn request_headers(
    api_key: &str,
    attribution: &Attribution,
    accept: &str,
    content_type: Option<&str>,
) -> Vec<(String, String)> {
    let mut headers = vec![
        ("authorization".to_string(), format!("Bearer {api_key}")),
        ("accept".to_string(), accept.to_string()),
    ];
    if let Some(content_type) = content_type {
        headers.push(("content-type".to_string(), content_type.to_string()));
    }
    if let Some(referer) = &attribution.http_referer {
        headers.push(("HTTP-Referer".to_string(), referer.clone()));
    }
    if let Some(title) = &attribution.title {
        headers.push(("X-Title".to_string(), title.clone()));
    }
    headers
}

fn http_request(
    method: &str,
    url: &str,
    api_key: &str,
    attribution: &Attribution,
    accept: &str,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> Result<host_api::HttpResponse, ProviderError> {
    let headers = request_headers(api_key, attribution, accept, content_type);
    let request = host_api::HttpRequest {
        method: method.to_string(),
        url: url.to_string(),
        headers,
        body: body.map(<[u8]>::to_vec),
    };
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn http_post_json(
    url: &str,
    api_key: &str,
    attribution: &Attribution,
    stream: bool,
    body: &Value,
) -> Result<host_api::HttpResponse, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    let accept = if stream {
        "text/event-stream"
    } else {
        "application/json"
    };
    http_request(
        "POST",
        url,
        api_key,
        attribution,
        accept,
        Some("application/json"),
        Some(&bytes),
    )
}

fn parse_envelope(
    payload: &[u8],
    schema: &str,
    surface: &str,
) -> Result<Map<String, Value>, ProviderError> {
    let value: Value = serde_json::from_slice(payload).map_err(|error| {
        provider_error(
            400,
            "invalid_request",
            format!("invalid {surface} payload: {error}"),
        )
    })?;
    let request = value.as_object().ok_or_else(|| {
        provider_error(
            400,
            "invalid_request",
            format!("{surface} payload must be a JSON object"),
        )
    })?;
    match request.get("schema").and_then(Value::as_str) {
        Some(found) if found == schema => Ok(request.clone()),
        Some(other) => Err(provider_error(
            400,
            "invalid_request",
            format!("{surface} payload schema is `{other}`"),
        )),
        None => Err(provider_error(
            400,
            "invalid_request",
            format!("{surface} payload has no schema"),
        )),
    }
}

/// Forwards unknown top-level client fields (`normalized.extensions`) to the upstream
/// request body; mapped fields win on collision (D103, D108).
fn apply_extensions(body: &mut Map<String, Value>, request: &Map<String, Value>) {
    if let Some(extensions) = request.get("extensions").and_then(Value::as_object) {
        for (key, value) in extensions {
            if key != "extensions" && !body.contains_key(key) {
                body.insert(key.clone(), value.clone());
            }
        }
    }
}

fn parse_json_body(body: &[u8]) -> Result<Value, ProviderError> {
    serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("upstream returned invalid JSON: {error}"),
        )
    })
}

fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

fn text_of(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                if part.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(text) = part.get("text").and_then(Value::as_str)
                {
                    out.push_str(text);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn image_part(block: &Value) -> Option<Value> {
    let url = block
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let data = block
                .get("data_base64")
                .and_then(Value::as_str)
                .filter(|data| !data.is_empty())?;
            let mime = block
                .get("mime")
                .and_then(Value::as_str)
                .filter(|mime| !mime.is_empty())
                .unwrap_or("image/png");
            Some(format!("data:{mime};base64,{data}"))
        })?;
    Some(json!({"type": "image_url", "image_url": {"url": url}}))
}

fn parts_value(texts: &[String], images: &[Value]) -> Value {
    let mut parts = Vec::new();
    for text in texts {
        parts.push(json!({"type": "text", "text": text}));
    }
    parts.extend(images.iter().cloned());
    Value::Array(parts)
}

fn tool_result_message(block: &Value) -> Value {
    let tool_call_id = block
        .get("tool_call_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for item in block
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    texts.push(text.to_string());
                }
            }
            Some("image") => {
                if let Some(part) = image_part(item) {
                    images.push(part);
                }
            }
            _ => {}
        }
    }
    let content = if images.is_empty() {
        Value::String(texts.join("\n"))
    } else {
        parts_value(&texts, &images)
    };
    json!({"role": "tool", "tool_call_id": tool_call_id, "content": content})
}

fn convert_message(message: &Value, out: &mut Vec<Value>) {
    let Some(object) = message.as_object() else {
        return;
    };
    let role = object.get("role").and_then(Value::as_str).unwrap_or("user");
    let blocks = object
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut tool_results = Vec::new();
    let mut texts = Vec::new();
    let mut images = Vec::new();
    let mut tool_calls = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    texts.push(text.to_string());
                }
            }
            "image" => {
                if let Some(part) = image_part(block) {
                    images.push(part);
                }
            }
            "tool_call" => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let arguments = block
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}")
                    .to_string();
                tool_calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {"name": name, "arguments": arguments}
                }));
            }
            "tool_result" => tool_results.push(tool_result_message(block)),
            _ => {}
        }
    }
    let has_tool_results = !tool_results.is_empty();
    for tool_result in tool_results {
        out.push(tool_result);
    }
    if !texts.is_empty() || !images.is_empty() || !tool_calls.is_empty() {
        let text = texts.join("\n");
        if role == "assistant" {
            let content = if !tool_calls.is_empty() {
                if images.is_empty() {
                    if text.is_empty() {
                        Value::Null
                    } else {
                        Value::String(text)
                    }
                } else {
                    parts_value(&texts, &images)
                }
            } else if images.is_empty() {
                Value::String(text)
            } else {
                parts_value(&texts, &images)
            };
            let mut message = Map::new();
            message.insert("role".to_string(), Value::String("assistant".to_string()));
            message.insert("content".to_string(), content);
            if !tool_calls.is_empty() {
                message.insert("tool_calls".to_string(), Value::Array(tool_calls));
            }
            out.push(Value::Object(message));
        } else {
            let mapped_role = if role == "developer" { "system" } else { role };
            let content = if images.is_empty() {
                Value::String(text)
            } else {
                parts_value(&texts, &images)
            };
            out.push(json!({"role": mapped_role, "content": content}));
        }
    } else if !has_tool_results {
        // No representable content (e.g. only an unknown/raw block): keep the turn
        // with empty content rather than dropping the message.
        let mapped_role = if role == "developer" { "system" } else { role };
        out.push(json!({"role": mapped_role, "content": ""}));
    }
}

fn convert_tool(tool: &Value) -> Option<Value> {
    let name = tool
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())?;
    let mut function = Map::new();
    function.insert("name".to_string(), Value::String(name.to_string()));
    if let Some(description) = tool.get("description").and_then(Value::as_str) {
        function.insert(
            "description".to_string(),
            Value::String(description.to_string()),
        );
    }
    let parameters = tool
        .get("parameters")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| json!({"type": "object"}));
    function.insert("parameters".to_string(), parameters);
    Some(json!({"type": "function", "function": Value::Object(function)}))
}

fn convert_tool_choice(choice: &Value) -> Option<Value> {
    match choice {
        Value::String(choice) => Some(Value::String(choice.clone())),
        Value::Object(object) => {
            if let Some(name) = object.get("name").and_then(Value::as_str) {
                Some(json!({"type": "function", "function": {"name": name}}))
            } else if object.get("type").is_some() && object.get("function").is_some() {
                Some(choice.clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

fn build_chat_request(
    request: &Map<String, Value>,
    model: &str,
    stream: bool,
) -> Result<Value, ProviderError> {
    let messages = request
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(400, "invalid_request", "chat payload has no messages"))?;
    let mut converted = Vec::new();
    for message in messages {
        convert_message(message, &mut converted);
    }
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert("messages".to_string(), Value::Array(converted));
    for key in [
        "max_tokens",
        "temperature",
        "top_p",
        "stop",
        "presence_penalty",
        "frequency_penalty",
        "seed",
        "response_format",
    ] {
        if let Some(value) = request.get(key).filter(|value| !value.is_null()) {
            body.insert(key.to_string(), value.clone());
        }
    }
    if let Some(tools) = request.get("tools").and_then(Value::as_array) {
        let tools: Vec<Value> = tools.iter().filter_map(convert_tool).collect();
        if !tools.is_empty() {
            body.insert("tools".to_string(), Value::Array(tools));
        }
    }
    if let Some(choice) = request
        .get("tool_choice")
        .filter(|value| !value.is_null())
        .and_then(convert_tool_choice)
    {
        body.insert("tool_choice".to_string(), choice);
    }
    if stream {
        body.insert("stream".to_string(), Value::Bool(true));
        body.insert("stream_options".to_string(), json!({"include_usage": true}));
    }
    // Unknown top-level client fields (normalized `extensions`) are forwarded as
    // upstream top-level fields; mapped fields win on collision (D103, D108, D118).
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

fn extract_error(value: &Value) -> (String, String) {
    let mut code = "upstream_error".to_string();
    let mut message = String::new();
    if let Some(Value::Object(object)) = value.get("error") {
        match object.get("code") {
            Some(Value::String(found)) if !found.is_empty() => code = found.clone(),
            Some(Value::Number(found)) => code = found.to_string(),
            _ => {}
        }
        if code == "upstream_error"
            && let Some(found) = object
                .get("type")
                .and_then(Value::as_str)
                .filter(|kind| !kind.is_empty())
        {
            code = found.to_string();
        }
        if let Some(found) = object
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
        {
            message = found.to_string();
        } else if let Some(found) = object
            .get("detail")
            .and_then(Value::as_str)
            .filter(|detail| !detail.is_empty())
        {
            message = found.to_string();
        }
    } else if let Some(Value::String(text)) = value.get("error")
        && !text.is_empty()
    {
        message = text.clone();
    }
    if message.is_empty()
        && let Some(found) = value
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
    {
        message = found.to_string();
    }
    if message.is_empty()
        && let Some(found) = value
            .get("detail")
            .and_then(Value::as_str)
            .filter(|detail| !detail.is_empty())
    {
        message = found.to_string();
    }
    if message.is_empty() {
        message = "upstream error".to_string();
    }
    (code, truncate(&message, 500))
}

fn upstream_http_error(status: u16, body: &[u8]) -> ProviderError {
    let mut code = "upstream_error".to_string();
    let mut message = String::new();
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        let (found_code, found_message) = extract_error(&value);
        if found_code != "upstream_error" {
            code = found_code;
        }
        if found_message != "upstream error" {
            message = found_message;
        }
    }
    if message.is_empty() {
        let text = String::from_utf8_lossy(body).trim().to_string();
        message = if text.is_empty() {
            format!("upstream returned HTTP {status}")
        } else {
            truncate(&text, 500)
        };
    }
    ProviderError {
        status,
        code,
        message,
    }
}

fn normalize_usage(usage: &Value) -> Value {
    let object = usage.as_object();
    let get_u64 = |key: &str| {
        object
            .and_then(|object| object.get(key))
            .and_then(Value::as_u64)
    };
    let mut prompt = get_u64("prompt_tokens").or_else(|| get_u64("input_tokens"));
    let completion = get_u64("completion_tokens")
        .or_else(|| get_u64("output_tokens"))
        .unwrap_or(0);
    let mut cached = object
        .and_then(|object| object.get("prompt_tokens_details"))
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| {
            object
                .and_then(|object| object.get("input_tokens_details"))
                .and_then(|details| details.get("cached_tokens"))
                .and_then(Value::as_u64)
        })
        .or_else(|| get_u64("cached_tokens"))
        .or_else(|| get_u64("prompt_cache_hit_tokens"))
        .unwrap_or(0);
    if prompt.is_none() {
        let hit = get_u64("prompt_cache_hit_tokens");
        let miss = get_u64("prompt_cache_miss_tokens");
        if hit.is_some() || miss.is_some() {
            prompt = Some(hit.unwrap_or(0) + miss.unwrap_or(0));
            if cached == 0 {
                cached = hit.unwrap_or(0);
            }
        }
    }
    let prompt = prompt.unwrap_or(0);
    let cached = cached.min(prompt);
    let mut measures = Map::new();
    // OpenRouter reports the request's USD cost in `usage.cost` (also on the final
    // streaming chunk with `include_usage`); carry it as `measures.usd`. The token price
    // rules carry no `usd` rule, so `cost_usd` stays the descriptor-rate estimate
    // (`data-shapes.md` §3) while the upstream-reported USD is preserved on the attempt
    // usage (D125).
    if let Some(cost) = object
        .and_then(|object| object.get("cost"))
        .and_then(Value::as_f64)
        .filter(|cost| cost.is_finite())
    {
        measures.insert("usd".to_string(), json!(cost));
    }
    json!({
        "input_tokens": prompt - cached,
        "output_tokens": completion,
        "cached_input_tokens": cached,
        "measures": Value::Object(measures),
    })
}

fn normalized_finish_reason(raw: Option<&str>, had_tool_calls: bool) -> &'static str {
    match raw {
        Some("length") => "length",
        Some("tool_calls") | Some("function_call") => "tool_calls",
        Some("content_filter") => "content_filter",
        Some("error") => "error",
        Some("stop") | None => {
            if had_tool_calls {
                "tool_calls"
            } else {
                "stop"
            }
        }
        Some(_) => {
            if had_tool_calls {
                "tool_calls"
            } else {
                "stop"
            }
        }
    }
}

fn string_or_json(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(other) => serde_json::to_string(other).ok(),
    }
}

fn complete_response(body: &[u8]) -> Result<Vec<u8>, ProviderError> {
    let value = parse_json_body(body)?;
    if value.get("error").is_some_and(|error| !error.is_null()) && value.get("choices").is_none() {
        let (code, message) = extract_error(&value);
        return Err(ProviderError {
            status: 502,
            code,
            message,
        });
    }
    let choices = value
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "upstream response has no choices"))?;
    let choice = choices
        .iter()
        .find(|choice| choice.get("index").and_then(Value::as_u64).unwrap_or(0) == 0)
        .or_else(|| choices.first())
        .ok_or_else(|| provider_error(502, "upstream_error", "upstream response has no choices"))?;
    let message = choice.get("message").cloned().unwrap_or(Value::Null);
    let mut content = Vec::new();
    if let Some(text) = text_of(message.get("content"))
        && !text.is_empty()
    {
        content.push(json!({"type": "text", "text": text}));
    }
    let mut tool_calls = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if tool_calls.is_empty()
        && let Some(function_call) = message
            .get("function_call")
            .filter(|value| value.is_object())
    {
        tool_calls.push(json!({"function": function_call}));
    }
    let had_tool_calls = !tool_calls.is_empty();
    for (index, call) in tool_calls.iter().enumerate() {
        let function = call.get("function").unwrap_or(call);
        let name = function.get("name").and_then(Value::as_str).unwrap_or("");
        let arguments = string_or_json(function.get("arguments")).unwrap_or_default();
        let id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("call_{index}"));
        content.push(json!({
            "type": "tool_call",
            "id": id,
            "name": name,
            "arguments": arguments,
        }));
    }
    let usage = normalize_usage(value.get("usage").unwrap_or(&Value::Null));
    let finish_reason = normalized_finish_reason(
        choice.get("finish_reason").and_then(Value::as_str),
        had_tool_calls,
    );
    let response = json!({
        "schema": CHAT_RESPONSE_SCHEMA,
        "message": {"role": "assistant", "content": content},
        "finish_reason": finish_reason,
        "usage": usage,
    });
    serde_json::to_vec(&response)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

// ---------------------------------------------------------------------------------------
// Upstream SSE -> chat.event/v1
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct StreamState {
    items: Vec<Vec<u8>>,
    seen_tools: BTreeMap<u32, (String, String)>,
    finish_reason: Option<String>,
    usage: Option<Value>,
    stream_error: Option<(String, String)>,
    saw_data: bool,
    done: bool,
    had_tool_calls: bool,
}

fn push_event(state: &mut StreamState, value: Value) {
    if let Ok(bytes) = serde_json::to_vec(&value) {
        state.items.push(bytes);
    }
}

fn push_text_delta(state: &mut StreamState, text: &str) {
    if !text.is_empty() {
        push_event(
            state,
            json!({"schema": CHAT_EVENT_SCHEMA, "type": "text_delta", "text": text}),
        );
    }
}

fn push_reasoning_delta(state: &mut StreamState, text: &str) {
    if !text.is_empty() {
        push_event(
            state,
            json!({"schema": CHAT_EVENT_SCHEMA, "type": "reasoning_delta", "text": text}),
        );
    }
}

fn consume_tool_call_delta(state: &mut StreamState, call: &Value, fallback_index: u32) {
    let index = call
        .get("index")
        .and_then(Value::as_u64)
        .map(|index| index as u32)
        .unwrap_or(fallback_index);
    let function = call.get("function").unwrap_or(call);
    let id = call.get("id").and_then(Value::as_str).unwrap_or("");
    let name = function.get("name").and_then(Value::as_str).unwrap_or("");
    let arguments = string_or_json(function.get("arguments"));
    state.had_tool_calls = true;
    match state.seen_tools.get(&index).cloned() {
        None => {
            push_event(
                state,
                json!({
                    "schema": CHAT_EVENT_SCHEMA,
                    "type": "tool_call_start",
                    "index": index,
                    "id": id,
                    "name": name,
                }),
            );
            state
                .seen_tools
                .insert(index, (id.to_string(), name.to_string()));
        }
        Some((old_id, old_name)) => {
            let new_id = if id.is_empty() {
                old_id
            } else {
                id.to_string()
            };
            let new_name = if name.is_empty() {
                old_name
            } else {
                name.to_string()
            };
            if state.seen_tools.get(&index) != Some(&(new_id.clone(), new_name.clone())) {
                push_event(
                    state,
                    json!({
                        "schema": CHAT_EVENT_SCHEMA,
                        "type": "tool_call_start",
                        "index": index,
                        "id": new_id,
                        "name": new_name,
                    }),
                );
                state.seen_tools.insert(index, (new_id, new_name));
            }
        }
    }
    if let Some(arguments) = arguments
        && !arguments.is_empty()
    {
        push_event(
            state,
            json!({
                "schema": CHAT_EVENT_SCHEMA,
                "type": "tool_call_delta",
                "index": index,
                "arguments_delta": arguments,
            }),
        );
    }
}

fn consume_delta(state: &mut StreamState, delta: &Value) {
    if !delta.is_object() {
        return;
    }
    if let Some(text) = text_of(delta.get("content")) {
        push_text_delta(state, &text);
    }
    if let Some(refusal) = delta
        .get("refusal")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        push_text_delta(state, refusal);
    }
    let reasoning = delta
        .get("reasoning_content")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .or_else(|| {
            delta
                .get("reasoning")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        });
    if let Some(text) = reasoning {
        push_reasoning_delta(state, text);
    }
    if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
        for (position, call) in tool_calls.iter().enumerate() {
            consume_tool_call_delta(state, call, position as u32);
        }
    }
}

fn dispatch_stream_data(payload: &str, state: &mut StreamState) {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed == "[DONE]" {
        state.done = true;
        return;
    }
    state.saw_data = true;
    let value: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => {
            if state.stream_error.is_none() {
                state.stream_error = Some((
                    "upstream_error".to_string(),
                    "invalid JSON frame in upstream stream".to_string(),
                ));
            }
            return;
        }
    };
    if value.get("error").is_some_and(|error| !error.is_null()) && value.get("choices").is_none() {
        state.stream_error = Some(extract_error(&value));
        return;
    }
    if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
        state.usage = Some(normalize_usage(usage));
    }
    if let Some(choices) = value.get("choices").and_then(Value::as_array) {
        for choice in choices {
            let index = choice.get("index").and_then(Value::as_u64).unwrap_or(0);
            if index != 0 {
                continue;
            }
            if let Some(delta) = choice.get("delta") {
                consume_delta(state, delta);
            } else if let Some(message) = choice.get("message") {
                consume_delta(state, message);
            }
            if let Some(reason) = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty())
            {
                state.finish_reason = Some(reason.to_string());
            }
        }
    }
}

fn consume_completion_as_stream(value: &Value, state: &mut StreamState) {
    if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
        state.usage = Some(normalize_usage(usage));
    }
    if let Some(choices) = value.get("choices").and_then(Value::as_array) {
        for choice in choices {
            let index = choice.get("index").and_then(Value::as_u64).unwrap_or(0);
            if index != 0 {
                continue;
            }
            if let Some(message) = choice.get("message") {
                consume_delta(state, message);
            }
            if let Some(reason) = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty())
            {
                state.finish_reason = Some(reason.to_string());
            }
        }
    }
}

fn stream_events(body: &[u8]) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(body);
    let mut state = StreamState::default();
    let mut data_lines: Vec<String> = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            if !data_lines.is_empty() {
                let payload = data_lines.join("\n");
                data_lines.clear();
                dispatch_stream_data(&payload, &mut state);
                if state.done {
                    break;
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }
    if !state.done && !data_lines.is_empty() {
        let payload = data_lines.join("\n");
        dispatch_stream_data(&payload, &mut state);
    }
    if !state.saw_data && !state.done {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            state.stream_error = Some((
                "upstream_error".to_string(),
                "upstream returned an empty stream".to_string(),
            ));
        } else {
            match serde_json::from_str::<Value>(trimmed) {
                Ok(value)
                    if value.get("error").is_some_and(|error| !error.is_null())
                        && value.get("choices").is_none() =>
                {
                    state.stream_error = Some(extract_error(&value));
                }
                Ok(value) if value.get("choices").is_some() => {
                    consume_completion_as_stream(&value, &mut state);
                }
                Ok(_) => {
                    state.stream_error = Some((
                        "upstream_error".to_string(),
                        "upstream returned a non-SSE stream".to_string(),
                    ));
                }
                Err(_) => {
                    state.stream_error = Some((
                        "upstream_error".to_string(),
                        "upstream returned a non-SSE stream".to_string(),
                    ));
                }
            }
        }
    }
    if let Some(usage) = state.usage.take() {
        let mut usage_object = match usage {
            Value::Object(object) => object,
            _ => Map::new(),
        };
        usage_object.insert(
            "schema".to_string(),
            Value::String(CHAT_EVENT_SCHEMA.to_string()),
        );
        usage_object.insert("type".to_string(), Value::String("usage".to_string()));
        push_event(&mut state, Value::Object(usage_object));
    }
    let finish = if let Some((code, message)) = state.stream_error.take() {
        json!({
            "schema": CHAT_EVENT_SCHEMA,
            "type": "finish",
            "reason": "error",
            "error": {"code": code, "message": message},
        })
    } else {
        let reason = normalized_finish_reason(state.finish_reason.as_deref(), state.had_tool_calls);
        json!({
            "schema": CHAT_EVENT_SCHEMA,
            "type": "finish",
            "reason": reason,
        })
    };
    push_event(&mut state, finish);
    state.items
}

fn spawn_stream(items: Vec<Vec<u8>>) -> CallResult {
    let (mut writer, reader) = atomic_router_provider_sdk::wit_stream::new::<Vec<u8>>();
    atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
        let _ = writer.write_all(items).await;
    });
    CallResult::Stream(reader)
}

// ---------------------------------------------------------------------------------------
// Surface handlers
// ---------------------------------------------------------------------------------------

fn chat(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
    attribution: &Attribution,
) -> Result<CallResult, ProviderError> {
    let request = parse_envelope(&call.payload, CHAT_REQUEST_SCHEMA, "chat")?;
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .or_else(|| {
            request
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .ok_or_else(|| provider_error(400, "invalid_request", "chat payload has no model"))?
        .to_string();
    let stream = request
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let body = build_chat_request(&request, &model, stream)?;
    let response = http_post_json(
        &format!("{base_url}/chat/completions"),
        api_key,
        attribution,
        stream,
        &body,
    )?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    if stream {
        Ok(spawn_stream(stream_events(&response.body)))
    } else {
        Ok(CallResult::Complete(complete_response(&response.body)?))
    }
}

fn build_embedding_request(
    request: &Map<String, Value>,
    model: &str,
) -> Result<Value, ProviderError> {
    let input = request
        .get("input")
        .filter(|input| input.is_string() || input.is_array())
        .cloned()
        .ok_or_else(|| provider_error(400, "invalid_request", "embedding payload has no input"))?;
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert("input".to_string(), input);
    if let Some(dimensions) = request
        .get("dimensions")
        .filter(|dimensions| !dimensions.is_null())
    {
        body.insert("dimensions".to_string(), dimensions.clone());
    }
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

fn embedding_response(body: &[u8]) -> Result<Vec<u8>, ProviderError> {
    let value = parse_json_body(body)?;
    if value.get("error").is_some_and(|error| !error.is_null()) && value.get("data").is_none() {
        let (code, message) = extract_error(&value);
        return Err(ProviderError {
            status: 502,
            code,
            message,
        });
    }
    let data = value.get("data").and_then(Value::as_array).ok_or_else(|| {
        provider_error(
            502,
            "upstream_error",
            "upstream embedding response has no data",
        )
    })?;
    let mut entries: Vec<(u64, &Value)> = data
        .iter()
        .enumerate()
        .map(|(position, item)| {
            (
                item.get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(position as u64),
                item,
            )
        })
        .collect();
    entries.sort_by_key(|(index, _)| *index);
    let mut embeddings = Vec::new();
    for (_, item) in entries {
        let embedding = item
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                provider_error(
                    502,
                    "upstream_error",
                    "upstream embedding item has no embedding",
                )
            })?;
        embeddings.push(Value::Array(embedding.clone()));
    }
    let usage = normalize_usage(value.get("usage").unwrap_or(&Value::Null));
    let out = json!({
        "schema": EMBEDDING_RESPONSE_SCHEMA,
        "embeddings": embeddings,
        "usage": usage,
    });
    json_bytes(&out)
}

fn embedding(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
    attribution: &Attribution,
) -> Result<CallResult, ProviderError> {
    let request = parse_envelope(&call.payload, EMBEDDING_REQUEST_SCHEMA, "embedding")?;
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "embedding invocation has no model"))?
        .to_string();
    let body = build_embedding_request(&request, &model)?;
    let response = http_post_json(
        &format!("{base_url}/embeddings"),
        api_key,
        attribution,
        false,
        &body,
    )?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    Ok(CallResult::Complete(embedding_response(&response.body)?))
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let api_key = host_api::get_setting("api_key");
        let base_url = host_api::get_setting("base_url");
        let http_referer = host_api::get_setting("http_referer");
        let title = host_api::get_setting("title");
        validate_settings(
            api_key.as_deref(),
            base_url.as_deref(),
            http_referer.as_deref(),
            title.as_deref(),
        )?;
        if api_key.is_none() {
            host_api::log(
                host_api::LogLevel::Warn,
                "openrouter: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        sync_catalog()
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let attribution = Attribution {
            http_referer: setting_nonempty("http_referer"),
            title: setting_nonempty("title"),
        };
        match call.surface {
            Surface::Chat => chat(&call, &api_key, &base_url, &attribution),
            Surface::Embedding => embedding(&call, &api_key, &base_url, &attribution),
            _ => Err(provider_error(
                400,
                "unsupported_surface",
                "openrouter supports chat and embedding only",
            )),
        }
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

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

    fn parse_event(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).expect("event is JSON")
    }

    fn model<'a>(descriptor: &'a Descriptor, surface: Surface, name: &str) -> &'a Model {
        descriptor
            .models
            .iter()
            .find(|model| model.surface == surface && model.declared_name == name)
            .unwrap_or_else(|| panic!("missing {surface:?} model {name}"))
    }

    fn rule_rate(model: &Model, measure: &str) -> (f64, f64) {
        model
            .price
            .rules
            .iter()
            .find(|rule| rule.measure == measure)
            .map(|rule| (rule.rate, rule.per))
            .unwrap_or_else(|| panic!("model {} has no {measure} rule", model.declared_name))
    }

    fn has_rule(model: &Model, measure: &str) -> bool {
        model.price.rules.iter().any(|rule| rule.measure == measure)
    }

    #[test]
    fn descriptor_has_settings_models_and_hosts() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert_eq!(descriptor.hosts, vec!["openrouter.ai".to_string()]);
        assert_eq!(descriptor.settings.len(), 4);
        assert_eq!(descriptor.settings[0].name, "api_key");
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert!(descriptor.settings[0].default.is_none());
        assert_eq!(descriptor.settings[1].name, "base_url");
        assert_eq!(descriptor.settings[1].kind, SettingKind::Url);
        assert!(!descriptor.settings[1].required);
        assert_eq!(
            descriptor.settings[1].default.as_deref(),
            Some(DEFAULT_BASE_URL)
        );
        assert_eq!(descriptor.settings[2].name, "http_referer");
        assert_eq!(descriptor.settings[2].kind, SettingKind::String);
        assert!(!descriptor.settings[2].required);
        assert!(descriptor.settings[2].default.is_none());
        assert_eq!(descriptor.settings[3].name, "title");
        assert_eq!(descriptor.settings[3].kind, SettingKind::String);
        assert!(!descriptor.settings[3].required);
        assert!(descriptor.settings[3].default.is_none());

        assert_eq!(descriptor.models.len(), 16);
        assert_eq!(
            descriptor
                .models
                .iter()
                .filter(|model| model.surface == Surface::Chat)
                .count(),
            14
        );
        assert_eq!(
            descriptor
                .models
                .iter()
                .filter(|model| model.surface == Surface::Embedding)
                .count(),
            2
        );
        assert!(descriptor.entries.is_empty());
        assert!(descriptor.skills.is_empty());
        assert!(descriptor.dependencies.is_empty());
        assert_eq!(descriptor.catalog_ttl_s, CATALOG_TTL_S);
        assert_eq!(CATALOG_TTL_S, 86400);

        let cheap = model(
            &descriptor,
            Surface::Chat,
            "deepseek/deepseek-v4.1-flash-1214",
        );
        assert_eq!(rule_rate(cheap, "input_tokens"), (0.02, 1_000_000.0));
        assert_eq!(
            rule_rate(cheap, "cached_input_tokens"),
            (0.018, 1_000_000.0)
        );
        assert_eq!(rule_rate(cheap, "output_tokens"), (0.10, 1_000_000.0));
        assert_eq!(
            cheap.capabilities,
            vec!["streaming", "tools", "vision", "reasoning"]
        );
        let qwen = model(&descriptor, Surface::Chat, "qwen/qwen4-35b-a3b");
        assert_eq!(rule_rate(qwen, "input_tokens"), (0.02, 1_000_000.0));
        assert_eq!(rule_rate(qwen, "output_tokens"), (0.15, 1_000_000.0));
        assert!(!has_rule(qwen, "cached_input_tokens"));
        let nemo = model(&descriptor, Surface::Chat, "mistralai/mistral-nemo");
        assert_eq!(rule_rate(nemo, "input_tokens"), (0.029, 1_000_000.0));
        assert_eq!(rule_rate(nemo, "output_tokens"), (0.03, 1_000_000.0));
        assert!(!has_rule(nemo, "cached_input_tokens"));

        let sonnet = model(&descriptor, Surface::Chat, "anthropic/claude-sonnet-4.6");
        assert_eq!(rule_rate(sonnet, "input_tokens"), (3.0, 1_000_000.0));
        assert_eq!(
            rule_rate(sonnet, "cached_input_tokens"),
            (0.30, 1_000_000.0)
        );
        assert_eq!(rule_rate(sonnet, "output_tokens"), (15.0, 1_000_000.0));
        let gpt = model(&descriptor, Surface::Chat, "openai/gpt-5.5");
        assert_eq!(rule_rate(gpt, "input_tokens"), (5.0, 1_000_000.0));
        assert_eq!(rule_rate(gpt, "cached_input_tokens"), (0.50, 1_000_000.0));
        assert_eq!(rule_rate(gpt, "output_tokens"), (30.0, 1_000_000.0));
        let gemini = model(&descriptor, Surface::Chat, "google/gemini-3.5-flash");
        assert_eq!(rule_rate(gemini, "input_tokens"), (1.5, 1_000_000.0));
        assert_eq!(rule_rate(gemini, "output_tokens"), (9.0, 1_000_000.0));
        assert!(gemini.capabilities.contains(&"audio_in".to_string()));

        let free = model(&descriptor, Surface::Chat, "z-ai/glm-5.3:free");
        assert_eq!(rule_rate(free, "input_tokens"), (0.0, 1_000_000.0));
        assert_eq!(rule_rate(free, "output_tokens"), (0.0, 1_000_000.0));
        assert!(!has_rule(free, "cached_input_tokens"));
        let gemma = model(&descriptor, Surface::Chat, "google/gemma-4-31b-it:free");
        assert_eq!(rule_rate(gemma, "input_tokens"), (0.0, 1_000_000.0));
        assert!(gemma.capabilities.contains(&"vision".to_string()));

        let pplx = model(
            &descriptor,
            Surface::Embedding,
            "perplexity/pplx-embed-v1-0.6b",
        );
        assert_eq!(rule_rate(pplx, "input_tokens"), (0.004, 1_000_000.0));
        assert!(!has_rule(pplx, "output_tokens"));
        let openai_embed = model(
            &descriptor,
            Surface::Embedding,
            "openai/text-embedding-3-small",
        );
        assert_eq!(rule_rate(openai_embed, "input_tokens"), (0.02, 1_000_000.0));
    }

    fn valid_host(host: &str) -> bool {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
    }

    fn valid_price(price: &Price) {
        assert_eq!(price.currency, "USD");
        assert!(!price.rules.is_empty());
        assert!(price.rules.len() <= 64);
        for rule in &price.rules {
            assert!(!rule.measure.is_empty());
            assert!(rule.rate.is_finite() && rule.rate >= 0.0);
            assert!(rule.per.is_finite() && rule.per > 0.0);
        }
    }

    #[test]
    fn descriptor_validates_against_contract_limits() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, "atomic-router:provider@0.4.0");
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.entries.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.skills.len() <= 16);

        let capabilities = [
            "streaming",
            "tools",
            "vision",
            "reasoning",
            "audio_in",
            "audio_out",
        ];
        let mut model_keys = std::collections::BTreeSet::new();
        for model in &descriptor.models {
            assert!(!model.declared_name.is_empty());
            assert!(model.declared_name.chars().count() <= 128);
            assert!(!matches!(model.surface, Surface::Tool | Surface::Media));
            assert!(
                model_keys.insert((surface_token(model.surface), model.declared_name.clone())),
                "duplicate model {}",
                model.declared_name
            );
            for capability in &model.capabilities {
                assert!(capabilities.contains(&capability.as_str()));
            }
            valid_price(&model.price);
        }

        let mut setting_names = std::collections::BTreeSet::new();
        for setting in &descriptor.settings {
            assert!(!setting.name.is_empty());
            assert!(setting_names.insert(setting.name.clone()));
            if let Some(default) = &setting.default
                && setting.kind == SettingKind::Url
            {
                assert!(valid_http_url(default));
            }
        }
        for host in &descriptor.hosts {
            assert!(valid_host(host), "bad host {host}");
        }
        assert!(descriptor.hosts.contains(&"openrouter.ai".to_string()));
        assert_eq!(descriptor.hosts.len(), 1);
    }

    #[test]
    fn parse_envelope_checks_schema_and_shape() {
        assert!(parse_envelope(br#"{"schema":"a/v1","x":1}"#, "a/v1", "test").is_ok());
        let error = parse_envelope(br#"{"schema":"a/v2"}"#, "a/v1", "test").expect_err("schema");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("a/v2"));
        assert_eq!(
            parse_envelope(br#"{}"#, "a/v1", "test")
                .expect_err("missing")
                .code,
            "invalid_request"
        );
        assert_eq!(
            parse_envelope(b"[]", "a/v1", "test")
                .expect_err("shape")
                .code,
            "invalid_request"
        );
        assert_eq!(
            parse_envelope(b"not json", "a/v1", "test")
                .expect_err("json")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn forwards_reasoning_controls_and_other_extensions_top_level() {
        let request = json!({
            "schema": "atomic-router.chat.request/v1",
            "model": "openai/gpt-5.5",
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
            "temperature": 0.2,
            "extensions": {
                "reasoning_effort": "high",
                "reasoning": {"effort": "low", "exclude": true},
                "top_k": 5,
                "temperature": 9.0
            }
        });
        let body = build_chat_request(
            request.as_object().expect("object"),
            "openai/gpt-5.5",
            false,
        )
        .expect("request builds");
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["reasoning"], json!({"effort": "low", "exclude": true}));
        assert_eq!(body["top_k"], 5);
        assert_eq!(body["temperature"], 0.2);
        assert!(body.get("extensions").is_none());
    }

    #[test]
    fn validates_basic_urls() {
        assert!(valid_http_url("https://openrouter.ai/api/v1"));
        assert!(valid_http_url("http://127.0.0.1:8080/v1"));
        assert!(!valid_http_url("ftp://openrouter.ai/api/v1"));
        assert!(!valid_http_url("https://"));
        assert!(!valid_http_url("https:///v1"));
        assert!(!valid_http_url("https://openrouter.ai:notaport/v1"));
    }

    #[test]
    fn validates_settings() {
        assert!(validate_settings(None, None, None, None).is_ok());
        assert!(
            validate_settings(
                Some("key"),
                Some("https://openrouter.ai/api/v1"),
                Some("https://example.com/app"),
                Some("My App")
            )
            .is_ok()
        );
        for empty in ["", "   "] {
            let error = validate_settings(Some(empty), None, None, None).expect_err("api_key");
            assert_eq!(error.status, 400);
            assert_eq!(error.code, "invalid_setting");
            assert!(error.message.contains("api_key"));
        }
        for bad in ["", "   ", "ftp://openrouter.ai", "https://"] {
            let error =
                validate_settings(Some("key"), Some(bad), None, None).expect_err("base_url");
            assert_eq!(error.status, 400);
            assert_eq!(error.code, "invalid_setting");
            assert!(error.message.contains("base_url"));
        }
        let error = validate_settings(Some("key"), None, Some("a\nb"), None).expect_err("referer");
        assert_eq!(error.code, "invalid_setting");
        assert!(error.message.contains("http_referer"));
        let error = validate_settings(Some("key"), None, None, Some("a\rb")).expect_err("title");
        assert_eq!(error.code, "invalid_setting");
        assert!(error.message.contains("title"));
    }

    #[test]
    fn request_headers_include_attribution_only_when_set() {
        let default = request_headers("sk-test", &Attribution::default(), "application/json", None);
        assert_eq!(
            default[0],
            ("authorization".to_string(), "Bearer sk-test".to_string())
        );
        assert_eq!(
            default[1],
            ("accept".to_string(), "application/json".to_string())
        );
        assert_eq!(default.len(), 2);
        assert!(
            default
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("HTTP-Referer")
                    && !name.eq_ignore_ascii_case("X-Title"))
        );

        let attribution = Attribution {
            http_referer: Some("https://example.com".to_string()),
            title: Some("atomic-router".to_string()),
        };
        let headers = request_headers(
            "sk-test",
            &attribution,
            "text/event-stream",
            Some("application/json"),
        );
        assert!(headers.contains(&(
            "HTTP-Referer".to_string(),
            "https://example.com".to_string()
        )));
        assert!(headers.contains(&("X-Title".to_string(), "atomic-router".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
    }

    #[test]
    fn maps_chat_request_to_openai_chat() {
        let request = json!({
            "schema": "atomic-router.chat.request/v1",
            "model": "deepseek/deepseek-v4.1-flash-1214",
            "messages": [
                {"role": "system", "content": [{"type": "text", "text": "Be concise."}]},
                {"role": "user", "content": [
                    {"type": "text", "text": "look"},
                    {"type": "image", "mime": "image/png", "data_base64": "AA=="}
                ]},
                {"role": "assistant", "content": [
                    {"type": "tool_call", "id": "call_1", "name": "f", "arguments": "{\"a\":1}"}
                ]},
                {"role": "tool", "content": [{
                    "type": "tool_result",
                    "tool_call_id": "call_1",
                    "content": [{"type": "text", "text": "result"}],
                    "is_error": false
                }]}
            ],
            "tools": [{"name": "f", "description": "desc", "parameters": {"type": "object"}}],
            "tool_choice": {"name": "f"},
            "max_tokens": 256,
            "temperature": 0.2,
            "stream": true,
            "extensions": {"top_k": 5, "temperature": 9.0}
        });
        let body = build_chat_request(
            request.as_object().expect("object"),
            "deepseek/deepseek-v4.1-flash-1214",
            true,
        )
        .expect("request builds");
        assert_eq!(body["model"], "deepseek/deepseek-v4.1-flash-1214");
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(body["max_tokens"], 256);
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["top_k"], 5);
        assert!(body.get("extensions").is_none());
        assert_eq!(
            body["tools"][0],
            json!({
                "type": "function",
                "function": {"name": "f", "description": "desc", "parameters": {"type": "object"}}
            })
        );
        assert_eq!(
            body["tool_choice"],
            json!({"type": "function", "function": {"name": "f"}})
        );
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0]["content"], "Be concise.");
        assert_eq!(
            messages[1]["content"][1]["image_url"]["url"],
            "data:image/png;base64,AA=="
        );
        assert_eq!(messages[2]["content"], Value::Null);
        assert_eq!(messages[2]["tool_calls"][0]["id"], "call_1");
        assert_eq!(messages[2]["tool_calls"][0]["function"]["name"], "f");
        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_call_id"], "call_1");
        assert_eq!(messages[3]["content"], "result");
    }

    #[test]
    fn builds_embedding_request_with_dimensions_and_extensions() {
        let request = json!({
            "schema": "atomic-router.embedding.request/v1",
            "input": ["a", "b"],
            "dimensions": 1536,
            "extensions": {"provider": {"order": ["openai"]}, "model": "override"}
        });
        let body = build_embedding_request(
            request.as_object().expect("object"),
            "openai/text-embedding-3-small",
        )
        .expect("request builds");
        assert_eq!(body["model"], "openai/text-embedding-3-small");
        assert_eq!(body["input"], json!(["a", "b"]));
        assert_eq!(body["dimensions"], 1536);
        assert_eq!(body["provider"], json!({"order": ["openai"]}));
        assert!(body.get("extensions").is_none());

        let no_dimensions = json!({
            "schema": "atomic-router.embedding.request/v1",
            "input": "one",
            "dimensions": null
        });
        let body = build_embedding_request(
            no_dimensions.as_object().expect("object"),
            "perplexity/pplx-embed-v1-0.6b",
        )
        .expect("request builds");
        assert_eq!(body["input"], "one");
        assert!(body.get("dimensions").is_none());

        let missing = json!({"schema": "atomic-router.embedding.request/v1"});
        let error = build_embedding_request(missing.as_object().expect("object"), "m")
            .expect_err("no input");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");
    }

    #[test]
    fn parses_sse_text_reasoning_tools_usage_cost_and_finish() {
        let sse = r#": OPENROUTER PROCESSING

data: {"choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}

data: {"choices":[{"index":0,"delta":{"reasoning":"think"}}]}

data: {"choices":[{"index":0,"delta":{"content":"Hel"}}]}

data: {"choices":[{"index":0,"delta":{"content":"lo"}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"get_weather","arguments":""}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"city\":"}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Paris\"}"}}]}}]}

data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}

data: {"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":40},"cost":0.00012}}

data: [DONE]

"#;
        let events: Vec<Value> = stream_events(sse.as_bytes())
            .iter()
            .map(|event| parse_event(event))
            .collect();
        let types: Vec<&str> = events
            .iter()
            .map(|event| event["type"].as_str().expect("type"))
            .collect();
        assert_eq!(
            types,
            vec![
                "reasoning_delta",
                "text_delta",
                "text_delta",
                "tool_call_start",
                "tool_call_delta",
                "tool_call_delta",
                "usage",
                "finish"
            ]
        );
        assert_eq!(events[0]["text"], "think");
        assert_eq!(events[1]["text"], "Hel");
        assert_eq!(events[3]["index"], 0);
        assert_eq!(events[3]["id"], "call_1");
        assert_eq!(events[3]["name"], "get_weather");
        assert_eq!(events[4]["arguments_delta"], "{\"city\":");
        assert_eq!(events[5]["arguments_delta"], "\"Paris\"}");
        assert_eq!(events[6]["input_tokens"], 60);
        assert_eq!(events[6]["cached_input_tokens"], 40);
        assert_eq!(events[6]["output_tokens"], 20);
        let cost = events[6]["measures"]["usd"].as_f64().expect("usd measure");
        assert!((cost - 0.00012).abs() < 1e-12);
        assert_eq!(events[7]["reason"], "tool_calls");
    }

    #[test]
    fn stream_error_and_malformed_sse_end_with_error_finish() {
        let events: Vec<Value> =
            stream_events(b"data: {\"error\":{\"message\":\"provider down\",\"code\":502}}\n\n")
                .iter()
                .map(|event| parse_event(event))
                .collect();
        assert_eq!(events.last().expect("finish")["type"], "finish");
        assert_eq!(events.last().expect("finish")["reason"], "error");
        assert_eq!(events.last().expect("finish")["error"]["code"], "502");
        assert_eq!(
            events.last().expect("finish")["error"]["message"],
            "provider down"
        );

        let events: Vec<Value> = stream_events(
            b"data: {\"error\":{\"message\":\"bad\",\"type\":\"invalid_request_error\"}}\n\n",
        )
        .iter()
        .map(|event| parse_event(event))
        .collect();
        assert_eq!(
            events.last().expect("finish")["error"]["code"],
            "invalid_request_error"
        );

        let events: Vec<Value> = stream_events(b"data: not json\n\n")
            .iter()
            .map(|event| parse_event(event))
            .collect();
        assert_eq!(events.last().expect("finish")["reason"], "error");
        assert_eq!(
            events.last().expect("finish")["error"]["code"],
            "upstream_error"
        );

        let events: Vec<Value> = stream_events(b"")
            .iter()
            .map(|event| parse_event(event))
            .collect();
        assert_eq!(events.last().expect("finish")["reason"], "error");
        assert!(
            events.last().expect("finish")["error"]["message"]
                .as_str()
                .expect("message")
                .contains("empty stream")
        );
    }

    #[test]
    fn stream_accepts_plain_json_completion_body() {
        let body = json!({
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "hello"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 3, "completion_tokens": 2, "cost": 0.0}
        });
        let events: Vec<Value> = stream_events(body.to_string().as_bytes())
            .iter()
            .map(|event| parse_event(event))
            .collect();
        let types: Vec<&str> = events
            .iter()
            .map(|event| event["type"].as_str().expect("type"))
            .collect();
        assert_eq!(types, vec!["text_delta", "usage", "finish"]);
        assert_eq!(events[0]["text"], "hello");
        assert_eq!(events[1]["input_tokens"], 3);
        assert_eq!(events[1]["output_tokens"], 2);
        assert_eq!(events[2]["reason"], "stop");
    }

    #[test]
    fn non_stream_response_maps_text_tool_calls_usage_and_cost() {
        let body = json!({
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "get_weather", "arguments": "{\"city\":\"Paris\"}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 20,
                "prompt_tokens_details": {"cached_tokens": 40},
                "cost": 0.0025
            }
        });
        let response: Value = serde_json::from_slice(
            &complete_response(body.to_string().as_bytes()).expect("complete"),
        )
        .expect("response JSON");
        assert_eq!(response["schema"], CHAT_RESPONSE_SCHEMA);
        assert_eq!(response["finish_reason"], "tool_calls");
        assert_eq!(response["message"]["content"][0]["type"], "tool_call");
        assert_eq!(response["message"]["content"][0]["name"], "get_weather");
        assert_eq!(
            response["message"]["content"][0]["arguments"],
            "{\"city\":\"Paris\"}"
        );
        assert_eq!(response["usage"]["input_tokens"], 60);
        assert_eq!(response["usage"]["cached_input_tokens"], 40);
        assert_eq!(response["usage"]["output_tokens"], 20);
        let cost = response["usage"]["measures"]["usd"].as_f64().expect("usd");
        assert!((cost - 0.0025).abs() < 1e-12);

        let text = json!({
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "hello"},
                "finish_reason": "stop"
            }]
        });
        let response: Value = serde_json::from_slice(
            &complete_response(text.to_string().as_bytes()).expect("complete"),
        )
        .expect("response JSON");
        assert_eq!(response["message"]["content"][0]["text"], "hello");
        assert_eq!(response["finish_reason"], "stop");
        assert_eq!(response["usage"]["input_tokens"], 0);
        assert_eq!(response["usage"]["measures"], json!({}));

        let error = complete_response(br#"{"error":{"message":"upstream exploded","code":500}}"#)
            .expect_err("error envelope");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "500");
        assert_eq!(error.message, "upstream exploded");
    }

    #[test]
    fn http_errors_preserve_upstream_code_and_message() {
        let error = upstream_http_error(
            429,
            br#"{"error":{"message":"rate limited","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#,
        );
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "rate_limit_exceeded");
        assert_eq!(error.message, "rate limited");

        let error = upstream_http_error(
            401,
            br#"{"error":{"message":"No auth credentials found","code":401}}"#,
        );
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "401");
        assert_eq!(error.message, "No auth credentials found");

        let error = upstream_http_error(
            400,
            br#"{"error":{"message":"bad","type":"invalid_request_error"}}"#,
        );
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request_error");
        assert_eq!(error.message, "bad");

        let error = upstream_http_error(500, b"boom");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("boom"));
    }

    #[test]
    fn normalizes_usage_cost_and_cache() {
        let usage = normalize_usage(&json!({
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "prompt_cache_hit_tokens": 4,
            "prompt_cache_miss_tokens": 6,
            "cost": 0.00001
        }));
        assert_eq!(usage["input_tokens"], 6);
        assert_eq!(usage["cached_input_tokens"], 4);
        assert_eq!(usage["output_tokens"], 5);
        assert_eq!(usage["measures"]["usd"], 0.00001);

        let empty = normalize_usage(&Value::Null);
        assert_eq!(empty["input_tokens"], 0);
        assert_eq!(empty["output_tokens"], 0);
        assert_eq!(empty["cached_input_tokens"], 0);
        assert_eq!(empty["measures"], json!({}));
    }

    #[test]
    fn embedding_response_maps_vectors_usage_and_cost() {
        let body = json!({
            "data": [
                {"index": 1, "embedding": [0.3, 0.4]},
                {"index": 0, "embedding": [0.1, 0.2]}
            ],
            "usage": {"prompt_tokens": 5, "total_tokens": 5, "cost": 0.0000002}
        });
        let response: Value = serde_json::from_slice(
            &embedding_response(body.to_string().as_bytes()).expect("embedding"),
        )
        .expect("response JSON");
        assert_eq!(response["schema"], EMBEDDING_RESPONSE_SCHEMA);
        assert_eq!(response["embeddings"][0], json!([0.1, 0.2]));
        assert_eq!(response["embeddings"][1], json!([0.3, 0.4]));
        assert_eq!(response["usage"]["input_tokens"], 5);
        assert_eq!(response["usage"]["output_tokens"], 0);
        assert_eq!(response["usage"]["cached_input_tokens"], 0);
        let cost = response["usage"]["measures"]["usd"].as_f64().expect("usd");
        assert!((cost - 0.0000002).abs() < 1e-15);

        let error = embedding_response(
            br#"{"error":{"message":"dimensions must be at least 128","code":400}}"#,
        )
        .expect_err("error envelope");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "400");
        assert!(error.message.contains("dimensions"));

        let error = embedding_response(br#"{"object":"list"}"#).expect_err("no data");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");

        let error = embedding_response(br#"{"data":[{"index":0}]}"#).expect_err("no embedding");
        assert_eq!(error.status, 502);
    }

    #[test]
    fn maps_finish_reasons() {
        assert_eq!(normalized_finish_reason(None, false), "stop");
        assert_eq!(normalized_finish_reason(Some("stop"), true), "tool_calls");
        assert_eq!(
            normalized_finish_reason(Some("tool_calls"), false),
            "tool_calls"
        );
        assert_eq!(normalized_finish_reason(Some("length"), false), "length");
        assert_eq!(
            normalized_finish_reason(Some("content_filter"), false),
            "content_filter"
        );
        assert_eq!(normalized_finish_reason(Some("error"), false), "error");
        assert_eq!(normalized_finish_reason(Some("weird"), false), "stop");
    }
    fn temp_snapshot(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "atomic-router-openrouter-test-{}-{name}.json",
            std::process::id()
        ))
    }

    fn approx(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn snapshot_round_trips_models_and_prices() {
        let path = temp_snapshot("round-trip");
        let _ = std::fs::remove_file(&path);
        assert!(load_snapshot_models(&path).is_none(), "absent snapshot");

        let models = vec![
            chat_model(
                "acme/vision-pro",
                &["streaming", "tools", "vision", "reasoning"],
                1.0,
                Some(0.1),
                2.0,
            ),
            Model {
                declared_name: "acme/embed".to_string(),
                surface: Surface::Embedding,
                capabilities: vec![],
                price: price_rules(&[]),
                timeout_ms: None,
            },
        ];
        save_snapshot_models(&path, &models).expect("save snapshot");
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(raw["schema_version"], 1);
        assert_eq!(raw["models"].as_array().expect("models").len(), 2);

        let loaded = load_snapshot_models(&path).expect("valid snapshot");
        assert_eq!(loaded.len(), 2);
        let chat = loaded
            .iter()
            .find(|model| model.surface == Surface::Chat)
            .expect("chat");
        assert_eq!(chat.declared_name, "acme/vision-pro");
        assert_eq!(chat.capabilities, models[0].capabilities);
        assert_eq!(chat.price.rules.len(), 3);
        approx(chat.price.rules[0].rate, 1.0);
        let embed = loaded
            .iter()
            .find(|model| model.surface == Surface::Embedding)
            .expect("embed");
        assert!(embed.price.rules.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn maps_live_catalog_items_with_capabilities_and_prices() {
        let chat = vec![
            json!({
                "id": "acme/vision-pro",
                "architecture": {
                    "modality": "text+image->text",
                    "input_modalities": ["text", "image"],
                    "output_modalities": ["text"]
                },
                "pricing": {
                    "prompt": "0.000001",
                    "completion": "0.000002",
                    "input_cache_read": "0.0000001"
                },
                "supported_parameters": ["tools", "reasoning"],
                "reasoning": {"mandatory": false}
            }),
            json!({
                "id": "acme/free",
                "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
                "pricing": {"prompt": "0", "completion": "0"},
                "supported_parameters": []
            }),
            json!({
                "id": "acme/router",
                "architecture": {"modality": "text->text"},
                "pricing": {"prompt": "-1", "completion": "-1"}
            }),
            json!({
                "id": "acme/audio",
                "architecture": {
                    "input_modalities": ["text", "audio"],
                    "output_modalities": ["text", "audio"]
                },
                "pricing": {"prompt": "0.0000005", "completion": "0.0000005"}
            }),
        ];
        let embeddings = vec![json!({
            "id": "acme/embed",
            "architecture": {"modality": "text->embeddings"},
            "pricing": {"prompt": "0.00000002", "completion": "0"}
        })];
        let models = map_catalog(&chat, &embeddings);
        assert_eq!(models.len(), 5);
        let find = |surface: Surface, name: &str| {
            models
                .iter()
                .find(|model| model.surface == surface && model.declared_name == name)
                .unwrap_or_else(|| panic!("missing {surface:?} {name}"))
        };

        let pro = find(Surface::Chat, "acme/vision-pro");
        assert_eq!(
            pro.capabilities,
            vec!["streaming", "tools", "vision", "reasoning"]
        );
        let rule = |model: &Model, measure: &str| {
            model
                .price
                .rules
                .iter()
                .find(|rule| rule.measure == measure)
                .map(|rule| (rule.rate, rule.per))
                .unwrap_or_else(|| panic!("{} missing {measure}", model.declared_name))
        };
        assert_eq!(rule(pro, "input_tokens"), (1.0, 1_000_000.0));
        assert_eq!(rule(pro, "cached_input_tokens"), (0.1, 1_000_000.0));
        assert_eq!(rule(pro, "output_tokens"), (2.0, 1_000_000.0));

        let free = find(Surface::Chat, "acme/free");
        assert_eq!(rule(free, "input_tokens"), (0.0, 1_000_000.0));
        assert_eq!(rule(free, "output_tokens"), (0.0, 1_000_000.0));
        assert!(
            !free
                .price
                .rules
                .iter()
                .any(|r| r.measure == "cached_input_tokens")
        );

        let router = find(Surface::Chat, "acme/router");
        assert!(router.price.rules.is_empty());
        assert_eq!(router.price.currency, "USD");

        let audio = find(Surface::Chat, "acme/audio");
        assert!(audio.capabilities.contains(&"audio_in".to_string()));
        assert!(audio.capabilities.contains(&"audio_out".to_string()));

        let embed = find(Surface::Embedding, "acme/embed");
        assert_eq!(rule(embed, "input_tokens"), (0.02, 1_000_000.0));
        assert!(embed.capabilities.is_empty());
        assert_eq!(embed.price.rules.len(), 1);
    }

    #[test]
    fn missing_or_malformed_snapshot_falls_back_to_static_baseline() {
        let path = temp_snapshot("fallback");
        let _ = std::fs::remove_file(&path);
        assert!(load_snapshot_models(&path).is_none());

        for (name, contents) in [
            ("bad-json", "not json"),
            ("wrong-version", r#"{"schema_version":2,"models":[]}"#),
            ("missing-models", r#"{"schema_version":1}"#),
            ("empty-models", r#"{"schema_version":1,"models":[]}"#),
            (
                "bad-surface",
                r#"{"schema_version":1,"models":[{"declared_name":"x","surface":"tool","capabilities":[],"price":{"currency":"USD","rules":[]}}]}"#,
            ),
        ] {
            let bad = temp_snapshot(name);
            std::fs::write(&bad, contents).expect("write snapshot");
            assert!(load_snapshot_models(&bad).is_none(), "{name}");
            let descriptor =
                build_descriptor(load_snapshot_models(&bad).unwrap_or_else(static_models));
            assert_eq!(descriptor.models.len(), 16, "{name}");
            assert_eq!(descriptor.catalog_ttl_s, 86400);
            assert_eq!(descriptor.hosts, vec!["openrouter.ai".to_string()]);
            let _ = std::fs::remove_file(&bad);
        }

        // A valid snapshot is authoritative (static baseline is the keyless fallback).
        let valid = temp_snapshot("authoritative");
        save_snapshot_models(
            &valid,
            &[Model {
                declared_name: "acme/only".to_string(),
                surface: Surface::Chat,
                capabilities: vec!["streaming".to_string()],
                price: price_rules(&[]),
                timeout_ms: None,
            }],
        )
        .expect("save");
        let loaded = load_snapshot_models(&valid).expect("valid");
        let descriptor = build_descriptor(loaded);
        assert_eq!(descriptor.models.len(), 1);
        assert_eq!(descriptor.models[0].declared_name, "acme/only");
        let _ = std::fs::remove_file(&valid);
    }

    #[test]
    fn catalog_and_descriptor_stay_within_caps() {
        let chat: Vec<Value> = (0..9000)
            .map(|index| {
                json!({
                    "id": format!("acme/model-{index}"),
                    "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
                    "pricing": {"prompt": "0.000001", "completion": "0.000002"}
                })
            })
            .collect();
        let models = map_catalog(&chat, &[]);
        assert_eq!(models.len(), MAX_MODELS);
        assert!(models.len() <= 8192);
        let descriptor = build_descriptor(models);
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.entries.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.skills.len() <= 16);
        assert!(descriptor.dependencies.len() <= 16);
        assert!(descriptor.catalog_ttl_s <= 2_592_000);
        let static_descriptor = build_descriptor(static_models());
        assert_eq!(static_descriptor.models.len(), 16);
        assert!(static_descriptor.models.len() <= 8192);
    }

    #[test]
    fn public_listing_headers_omit_authorization() {
        let headers = public_request_headers(&Attribution::default(), "application/json");
        assert_eq!(
            headers,
            vec![("accept".to_string(), "application/json".to_string())]
        );
        let attribution = Attribution {
            http_referer: Some("https://example.com".to_string()),
            title: Some("atomic-router".to_string()),
        };
        let headers = public_request_headers(&attribution, "application/json");
        assert!(headers.iter().all(|(name, _)| name != "authorization"));
        assert!(headers.contains(&(
            "HTTP-Referer".to_string(),
            "https://example.com".to_string()
        )));
        assert!(headers.contains(&("X-Title".to_string(), "atomic-router".to_string())));
    }

    #[test]
    fn sync_noop_without_key() {
        assert_eq!(should_sync_with(None), None);
        assert_eq!(should_sync_with(Some("   ")), None);
        assert_eq!(
            should_sync_with(Some(" sk-test ")),
            Some("sk-test".to_string())
        );
    }
}

#[cfg(test)]
mod catalog_sync_tests {
    use super::*;

    fn response(status: u16, body: Value) -> Result<host_api::HttpResponse, String> {
        Ok(host_api::HttpResponse {
            status,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(&body).expect("json"),
        })
    }

    #[test]
    fn sync_maps_chat_and_embedding_lists_and_sends_attribution() {
        let pages = std::cell::RefCell::new(vec![
            response(
                200,
                json!({"data": [
                    {
                        "id": "anthropic/claude-x",
                        "pricing": {"prompt": "0.000003", "completion": "0.000015", "input_cache_read": "0.0000003"},
                        "supported_parameters": ["tools", "reasoning"],
                        "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]}
                    },
                    {"id": "  ", "pricing": {"prompt": "1"}},
                    {"id": "openai/gpt-mini", "pricing": {"prompt": "-1", "completion": 0.000001}}
                ]}),
            ),
            response(
                200,
                json!({"data": [
                    {"id": "openai/text-embedding", "pricing": {"prompt": 0.0000001}},
                    {"id": "anthropic/claude-x", "pricing": {"prompt": "0.5"}}
                ]}),
            ),
        ]);
        let requests = std::cell::RefCell::new(Vec::new());
        let fetch = |request: &host_api::HttpRequest| {
            requests.borrow_mut().push(request.clone());
            pages.borrow_mut().remove(0)
        };
        let attribution = Attribution {
            http_referer: Some("https://referer.example".to_string()),
            title: Some("atomic-router".to_string()),
        };
        let models = catalog_models_with(&fetch, "https://openrouter.ai/api/v1", &attribution)
            .expect("sync models");
        let names: Vec<(Surface, &str)> = models
            .iter()
            .map(|model| (model.surface, model.declared_name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                (Surface::Chat, "anthropic/claude-x"),
                (Surface::Chat, "openai/gpt-mini"),
                (Surface::Embedding, "anthropic/claude-x"),
                (Surface::Embedding, "openai/text-embedding"),
            ]
        );
        let claude = &models[0];
        assert!(claude.capabilities.contains(&"tools".to_string()));
        assert!(claude.capabilities.contains(&"vision".to_string()));
        assert!(claude.capabilities.contains(&"reasoning".to_string()));
        assert_eq!(
            claude
                .price
                .rules
                .iter()
                .find(|rule| rule.measure == "input_tokens")
                .unwrap()
                .rate,
            3.0
        );
        // `-1` prompt price yields no input rule; completion is kept.
        let mini = &models[1];
        assert!(
            !mini
                .price
                .rules
                .iter()
                .any(|rule| rule.measure == "input_tokens"),
            "{:?}",
            mini.price.rules
        );
        assert!(
            mini.price
                .rules
                .iter()
                .any(|rule| rule.measure == "output_tokens")
        );

        let requests = requests.borrow();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].url, "https://openrouter.ai/api/v1/models");
        assert_eq!(
            requests[1].url,
            "https://openrouter.ai/api/v1/embeddings/models"
        );
        for request in requests.iter() {
            let headers = &request.headers;
            assert!(
                !headers
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("authorization")),
                "public listing sends no Authorization: {headers:?}"
            );
            assert!(headers.contains(&(
                "HTTP-Referer".to_string(),
                "https://referer.example".to_string()
            )));
            assert!(headers.contains(&("X-Title".to_string(), "atomic-router".to_string())));
        }
    }

    #[test]
    fn sync_errors_on_http_transport_and_empty_catalog() {
        // Non-2xx on the chat listing.
        let pages = std::cell::RefCell::new(vec![response(500, json!({"error": "boom"}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = catalog_models_with(&fetch, "https://x", &Attribution::default()).unwrap_err();
        assert_eq!(error.status, 500);

        // Non-2xx on the embedding listing.
        let pages = std::cell::RefCell::new(vec![
            response(200, json!({"data": [{"id": "a"}]})),
            response(404, json!({"error": "missing"})),
        ]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = catalog_models_with(&fetch, "https://x", &Attribution::default()).unwrap_err();
        assert_eq!(error.status, 404);

        // Missing `data` array.
        let pages = std::cell::RefCell::new(vec![response(200, json!({"models": []}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error =
            fetch_model_list_with(&fetch, "https://x/models", &Attribution::default()).unwrap_err();
        assert!(error.message.contains("no data array"), "{}", error.message);

        // Transport error → 502.
        let fetch = |_: &host_api::HttpRequest| Err("connect refused".to_string());
        let error =
            fetch_model_list_with(&fetch, "https://x/models", &Attribution::default()).unwrap_err();
        assert_eq!(error.status, 502);
        assert!(
            error.message.contains("connect refused"),
            "{}",
            error.message
        );

        // Both listings valid JSON but every item unmappable → "no models".
        let pages = std::cell::RefCell::new(vec![
            response(200, json!({"data": [{"id": ""}]})),
            response(200, json!({"data": []})),
        ]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = catalog_models_with(&fetch, "https://x", &Attribution::default()).unwrap_err();
        assert!(error.message.contains("no models"), "{}", error.message);
    }

    #[test]
    fn map_catalog_dedups_across_surfaces_and_caps_at_max_models() {
        let chat: Vec<Value> = (0..(MAX_MODELS + 8))
            .map(|index| json!({"id": format!("m{index:05}")}))
            .collect();
        let embeddings = vec![json!({"id": "m00000"})];
        let models = map_catalog(&chat, &embeddings);
        assert_eq!(models.len(), MAX_MODELS);
        assert_eq!(models[0].declared_name, "m00000");
        assert!(models.iter().all(|model| model.surface == Surface::Chat));
        // Same id on both surfaces is kept once per surface.
        let models = map_catalog(&[json!({"id": "shared"})], &[json!({"id": "shared"})]);
        assert_eq!(models.len(), 2);
        let surfaces: Vec<Surface> = models.iter().map(|model| model.surface).collect();
        assert_eq!(surfaces, vec![Surface::Chat, Surface::Embedding]);
    }
}
