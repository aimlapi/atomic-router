//! AI/ML API provider module (`aimlapi`) for atomic-router (D117, D121).
//!
//! Covers every standardized surface — chat, embedding, decision, audio_tts, audio_stt,
//! realtime — plus eight opaque `tool`/`media` entries (image generate/edit, video
//! generate/get, audio generate, OCR, Agent Tools search/run) against
//! `api.aimlapi.com` and `tools.aimlapi.com`. `describe()` returns the static 12-model
//! baseline plus the last `/data/catalog.json` snapshot written by `sync()` (D147):
//! `GET /v1/models?include=pricing` (1,511 rows / 793 unique ids → models on the
//! standardized surfaces with prices) and `GET tools.aimlapi.com/v1/tools` (979
//! `aimlapi_tools_<slug>` tool entries with the `tools_run` schema). `invoke()` maps the
//! normalized envelopes to upstream requests and parses upstream responses back into
//! normalized envelopes; no retries, no panics on malformed upstream bodies.

mod audio;
mod catalog;
mod decision;
mod opaque;
mod realtime;
mod schema;

// The workspace dependency allowlist test pins this crate's internal dependencies to
// `atomic-router-provider-sdk` only, so the descriptor validation test includes the
// shared `validate` modules directly (D310 note).
#[cfg(test)]
#[path = "../../shared/src/error.rs"]
#[allow(dead_code, unused_imports)]
mod error;
#[cfg(test)]
#[path = "../../shared/src/naming.rs"]
#[allow(dead_code, unused_imports)]
mod naming;
#[cfg(test)]
#[path = "../../shared/src/surface.rs"]
#[allow(dead_code, unused_imports)]
mod surface;
#[cfg(test)]
#[path = "../../shared/src/text.rs"]
#[allow(dead_code, unused_imports)]
mod text;
#[cfg(test)]
#[path = "../../shared/src/validate.rs"]
#[allow(dead_code, unused_imports)]
mod validate;

use std::collections::BTreeMap;

use base64::Engine as _;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::http_stream;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://api.aimlapi.com/v1";
const DEFAULT_TOOLS_BASE_URL: &str = "https://tools.aimlapi.com";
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

fn chat_model(name: &str, capabilities: &[&str], input: f64, cached: f64, output: f64) -> Model {
    Model {
        declared_name: name.to_string(),
        surface: Surface::Chat,
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
        price: price_rules(&[
            ("input_tokens", input, 1_000_000.0),
            ("output_tokens", output, 1_000_000.0),
            ("cached_input_tokens", cached, 1_000_000.0),
        ]),
        timeout_ms: None,
    }
}

fn surface_model(name: &str, surface: Surface, rules: &[(&str, f64, f64)]) -> Model {
    Model {
        declared_name: name.to_string(),
        surface,
        capabilities: vec![],
        price: price_rules(rules),
        timeout_ms: None,
    }
}

fn entry(kind: EntryKind, name: &str, description: &str, schema: Value, tags: &[&str]) -> Entry {
    Entry {
        kind,
        manifest: Manifest {
            name: name.to_string(),
            description: description.to_string(),
            input_schema: schema.to_string(),
            output_schema: None,
            tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
            // Actual cost is reported as `measures.usd`; a zero `calls` rule gives a
            // finite `sort_price` for tool/media surfaces (D121).
            price: price_rules(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]),
            timeout_ms: None,
        },
    }
}

fn entries() -> Vec<Entry> {
    vec![
        entry(
            EntryKind::Media,
            "image_generate",
            "Generate images from a text prompt (aimlapi POST /v1/images/generations; default model flux/schnell, billed at cost: observed flat $0.003 per image; catalogue lists $0.003 per megapixel).",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "Text prompt describing the image."},
                    "model": {"type": "string", "default": "flux/schnell", "description": "aimlapi image model id (default flux/schnell: observed flat $0.003 per image; catalogue $0.003/MP)."},
                    "image_size": {"description": "flux: {width,height} (multiples of 32, max 1536) or square_hd|square|portrait_4_3|portrait_16_9|landscape_4_3|landscape_16_9."},
                    "n": {"type": "integer", "minimum": 1, "maximum": 10},
                    "num_images": {"type": "integer", "minimum": 1, "maximum": 4},
                    "response_format": {"type": "string", "enum": ["url", "b64_json"]},
                    "aspect_ratio": {"type": "string", "description": "e.g. 1:1, 3:4, 4:3, 9:16, 16:9."},
                    "resolution": {"type": "string", "description": "e.g. 1k or 2k."},
                    "seed": {"type": "integer"},
                    "quality": {"type": "string"}
                },
                "required": ["prompt"],
                "additionalProperties": true
            }),
            &["image", "media"],
        ),
        entry(
            EntryKind::Media,
            "image_edit",
            "Edit images from a prompt and one or more image URLs (aimlapi POST /v1/images/edits; default model x-ai/grok-imagine-image).",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "Text prompt describing the edit."},
                    "image": {
                        "description": "Input image URL strings (1..16); a single string is wrapped in an array.",
                        "oneOf": [
                            {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 16},
                            {"type": "string"}
                        ]
                    },
                    "model": {"type": "string", "default": "x-ai/grok-imagine-image", "description": "aimlapi image edit model id."},
                    "mask": {"type": "string"},
                    "n": {"type": "integer", "minimum": 1, "maximum": 10},
                    "response_format": {"type": "string", "enum": ["url", "b64_json"]},
                    "aspect_ratio": {"type": "string"},
                    "resolution": {"type": "string"},
                    "size": {"type": "string"},
                    "quality": {"type": "string"}
                },
                "required": ["prompt", "image"],
                "additionalProperties": true
            }),
            &["image", "media"],
        ),
        entry(
            EntryKind::Media,
            "video_generate",
            "Submit a video generation and poll until it completes (aimlapi POST /v2/video/generations; default model minimax/h3-lite).",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "Text description of the video."},
                    "model": {"type": "string", "default": "minimax/h3-lite", "description": "aimlapi video model id."},
                    "duration": {"type": "integer", "minimum": 4, "maximum": 15, "description": "Duration in seconds (model-dependent)."},
                    "resolution": {"type": "string", "description": "e.g. 480P|768P (minimax), 720p|1080p (wan)."},
                    "ratio": {"type": "string", "description": "Aspect ratio, e.g. 16:9."},
                    "image_url": {"type": "string", "description": "First-frame image URL or data URL."},
                    "last_image_url": {"type": "string"},
                    "reference_image_urls": {"type": "array", "items": {"type": "string"}},
                    "negative_prompt": {"type": "string"},
                    "generate_audio": {"type": "boolean"},
                    "seed": {"type": "integer"}
                },
                "required": ["prompt"],
                "additionalProperties": true
            }),
            &["video", "media"],
        ),
        entry(
            EntryKind::Media,
            "video_get",
            "Read a video generation job by id (aimlapi GET /v2/video/generations?id=; resume after a video_generate timeout).",
            json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "Video generation id returned by video_generate."}
                },
                "required": ["id"]
            }),
            &["video", "media"],
        ),
        entry(
            EntryKind::Media,
            "audio_generate",
            "Generate music/audio and poll until it completes (aimlapi POST /v2/generate/audio; default model stable-audio, billed at cost: catalogue $0.00125/s, observed minimum $0.0175 for a 1 s clip).",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "Music description."},
                    "model": {"type": "string", "default": "stable-audio", "description": "aimlapi audio generation model id (default stable-audio: catalogue $0.00125/s, observed minimum $0.0175 per job)."},
                    "lyrics": {"type": "string"},
                    "seconds_total": {"type": "integer", "minimum": 1, "maximum": 47},
                    "seconds_start": {"type": "integer", "minimum": 1, "maximum": 47},
                    "steps": {"type": "integer", "minimum": 1, "maximum": 1000},
                    "audio_setting": {"description": "Model-specific audio setting object."}
                },
                "required": ["prompt"],
                "additionalProperties": true
            }),
            &["audio", "media"],
        ),
        entry(
            EntryKind::Media,
            "ocr",
            "OCR a document or image URL (aimlapi POST /v1/ocr; default model mistral/mistral-ocr-2512).",
            json!({
                "type": "object",
                "properties": {
                    "document": {
                        "description": "A URL string (sent as document_url) or {type: document_url|image_url, document_url?|image_url?}.",
                        "oneOf": [
                            {"type": "string"},
                            {
                                "type": "object",
                                "properties": {
                                    "type": {"type": "string", "enum": ["document_url", "image_url"]},
                                    "document_url": {"type": "string"},
                                    "image_url": {"type": "string"}
                                },
                                "required": ["type"]
                            }
                        ]
                    },
                    "model": {"type": "string", "default": "mistral/mistral-ocr-2512", "description": "aimlapi OCR model id."},
                    "pages": {"description": "Page selection, e.g. [0] or \"0-2\"."},
                    "include_image_base64": {"type": "boolean"},
                    "image_limit": {"type": "integer"},
                    "image_min_size": {"type": "integer"},
                    "document_annotation_prompt": {"type": "string"}
                },
                "required": ["document"],
                "additionalProperties": true
            }),
            &["ocr", "media"],
        ),
        {
            let mut mesh = entry(
                EntryKind::Media,
                "mesh_generate",
                "Generate a 3D mesh (GLB) from a prompt or image (aimlapi POST /v1/images/generations; default model meshy/meshy-6-image-to-3d; meshy/* $0.80, magic/image-to-3d $0.50).",
                json!({
                    "type": "object",
                    "properties": {
                        "model": {"type": "string", "default": "meshy/meshy-6-image-to-3d", "description": "aimlapi 3D model id (default meshy/meshy-6-image-to-3d; also magic/image-to-3d)."},
                        "prompt": {"type": "string", "description": "Text prompt describing the mesh (text-to-3D)."},
                        "image_url": {"type": "string", "description": "Input image URL (mapped to front_image_url for magic/image-to-3d)."},
                        "front_image_url": {"type": "string", "description": "Front view image URL."},
                        "left_image_url": {"type": "string"},
                        "back_image_url": {"type": "string"},
                        "right_image_url": {"type": "string"},
                        "model_type": {"type": "string", "description": "e.g. standard, lowpoly, sculpture."},
                        "topology": {"type": "string", "description": "e.g. quad, triangle."},
                        "target_polycount": {"type": "integer"},
                        "symmetry_mode": {"type": "string"},
                        "should_remesh": {"type": "boolean"},
                        "should_texture": {"type": "boolean"},
                        "enable_pbr": {"type": "boolean"},
                        "pose_mode": {"type": "string"},
                        "texture_prompt": {"type": "string"},
                        "output_format": {"type": "string", "enum": ["glb"], "description": "Only glb is supported by mesh_generate."},
                        "face_count": {"type": "integer", "description": "Translated to target_polycount."},
                        "seed": {"type": "integer"}
                    },
                    "required": ["model"],
                    "anyOf": [
                        {"required": ["prompt"]},
                        {"required": ["image_url"]},
                        {"required": ["front_image_url"]}
                    ],
                    "additionalProperties": true
                }),
                &["3d", "media"],
            );
            mesh.manifest.timeout_ms = Some(1_800_000);
            mesh
        },
        entry(
            EntryKind::Tool,
            "tools_search",
            "Search Agent Tools (or list them when query is omitted) on tools.aimlapi.com.",
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "minLength": 1, "maxLength": 500, "description": "Search text; omit to list tools."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 40},
                    "provider": {"type": "string", "description": "Provider filter for the list call."}
                },
                "additionalProperties": true
            }),
            &["tools", "agent-tools"],
        ),
        entry(
            EntryKind::Tool,
            "tools_run",
            "Run an Agent Tools catalogue tool (POST /v1/tools/run; polls a 202 run until terminal).",
            json!({
                "type": "object",
                "properties": {
                    "tool": {"type": "string", "description": "Agent Tools catalogue id (e.g. akta/v1-filters-list)."},
                    "input": {"type": "object", "description": "Tool input object."},
                    "max_cost_usd": {"type": "number", "minimum": 0},
                    "wait_ms": {"type": "integer", "minimum": 0, "maximum": 120000},
                    "idempotency_key": {"type": "string"},
                    "store_output": {"type": "boolean"},
                    "prefer": {"type": "string"}
                },
                "required": ["tool", "input"],
                "additionalProperties": true
            }),
            &["tools", "agent-tools"],
        ),
    ]
}

/// Merges snapshot rows over the static baseline (D291): an existing v2 snapshot wins the
/// `(surface, declared_name)` and `(kind, local_name)` dedupe; the 12 static models and
/// 9 generic entries fill absent keys (and are the whole descriptor without a snapshot).
fn merge_catalog(
    snapshot_models: Vec<Model>,
    snapshot_entries: Vec<Entry>,
) -> (Vec<Model>, Vec<Entry>) {
    let mut models = snapshot_models;
    let mut seen_models: std::collections::BTreeSet<(String, String)> = models
        .iter()
        .map(|model| (format!("{:?}", model.surface), model.declared_name.clone()))
        .collect();
    for model in baseline_models() {
        if seen_models.insert((format!("{:?}", model.surface), model.declared_name.clone())) {
            models.push(model);
        }
    }
    let mut entries_out = snapshot_entries;
    let mut seen_entries: std::collections::BTreeSet<String> = entries_out
        .iter()
        .map(|entry| entry.manifest.name.clone())
        .collect();
    for entry in entries() {
        if seen_entries.insert(entry.manifest.name.clone()) {
            entries_out.push(entry);
        }
    }
    (models, entries_out)
}

fn merged_catalog() -> (Vec<Model>, Vec<Entry>) {
    let (snapshot_models, snapshot_entries) = catalog::snapshot_data();
    merge_catalog(snapshot_models, snapshot_entries)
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

fn baseline_models() -> Vec<Model> {
    vec![
        // Chat prices are aimlapi catalogue list prices (`?include=pricing`, D121).
        chat_model(
            "deepseek/deepseek-v4.1-flash",
            &["streaming", "tools", "reasoning"],
            0.0675,
            0.00135,
            0.27,
        ),
        chat_model(
            "deepseek/deepseek-chat",
            &["streaming", "tools"],
            0.15,
            0.003,
            0.6,
        ),
        chat_model(
            "deepseek/deepseek-v4.1-flash-1214",
            &["streaming", "tools", "reasoning"],
            0.0675,
            0.00135,
            0.27,
        ),
        chat_model(
            "aimlapi/deepseek-v4.1-flash-1214-uncensored",
            &["streaming", "tools", "reasoning"],
            0.1,
            0.01,
            1.0,
        ),
        chat_model(
            "openai/gpt-4o-mini",
            &["streaming", "tools", "vision"],
            0.15,
            0.075,
            0.6,
        ),
        surface_model(
            "openai/text-embedding-3-small",
            Surface::Embedding,
            &[("input_tokens", 0.02, 1_000_000.0)],
        ),
        // Decision: $0.02/M input tokens ≈ $0.000001 per call; `requests` is the
        // required measure and keeps the cost single-counted.
        surface_model(
            "liquid/d1.2",
            Surface::Decision,
            &[("requests", 0.000001, 1.0)],
        ),
        surface_model(
            "scaledown/classify",
            Surface::Decision,
            &[("requests", 0.0, 1.0)],
        ),
        // TTS is billed per text token upstream; the module reports `seconds`
        // (required), converted at ~6 text tokens per audio second (D121).
        surface_model(
            "alibaba/qwen3-tts-flash",
            Surface::AudioTts,
            &[("seconds", 0.00006, 1.0)],
        ),
        surface_model(
            "openai/tts-1",
            Surface::AudioTts,
            &[("seconds", 0.00009, 1.0)],
        ),
        surface_model(
            "deepgram/whisper-tiny",
            Surface::AudioStt,
            &[("seconds", 0.000055, 1.0)],
        ),
        // Realtime is token-priced upstream; the host measures whole session
        // seconds, priced at a blended ~$0.06/min approximation (D121).
        surface_model(
            "openai/gpt-realtime-2.1-mini",
            Surface::Realtime,
            &[("seconds", 0.001, 1.0)],
        ),
    ]
}

fn descriptor() -> Descriptor {
    let (models, entries) = merged_catalog();
    Descriptor {
        contract: CONTRACT.to_string(),
        models,
        entries,
        skills: vec![],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "AI/ML API key (Authorization: Bearer)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "AI/ML API OpenAI-compatible base URL",
            ),
            setting(
                "tools_base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_TOOLS_BASE_URL),
                "AI/ML API Agent Tools base URL",
            ),
        ],
        hosts: vec![
            "api.aimlapi.com".to_string(),
            "tools.aimlapi.com".to_string(),
            // `/v1/tts` returns the audio as a `files.aimlapi.com` URL (D311).
            "files.aimlapi.com".to_string(),
        ],
        dependencies: vec![],
        catalog_ttl_s: catalog::CATALOG_TTL_S,
        oauth: None,
    }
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

// ---------------------------------------------------------------------------------------
// Upstream request mapping
// ---------------------------------------------------------------------------------------

fn build_http_request(
    method: &str,
    url: &str,
    api_key: &str,
    accept: &str,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> host_api::HttpRequest {
    let mut headers = Vec::new();
    if !api_key.is_empty() {
        headers.push(("authorization".to_string(), format!("Bearer {api_key}")));
    }
    headers.push(("accept".to_string(), accept.to_string()));
    if let Some(content_type) = content_type {
        headers.push(("content-type".to_string(), content_type.to_string()));
    }
    host_api::HttpRequest {
        method: method.to_string(),
        url: url.to_string(),
        headers,
        body: body.map(<[u8]>::to_vec),
    }
}

fn http_request(
    method: &str,
    url: &str,
    api_key: &str,
    accept: &str,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> Result<host_api::HttpResponse, ProviderError> {
    let request = build_http_request(method, url, api_key, accept, content_type, body);
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn http_post_json(
    url: &str,
    api_key: &str,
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
        accept,
        Some("application/json"),
        Some(&bytes),
    )
}

fn http_post_json_accept(
    url: &str,
    api_key: &str,
    accept: &str,
    body: &Value,
) -> Result<host_api::HttpResponse, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    http_request(
        "POST",
        url,
        api_key,
        accept,
        Some("application/json"),
        Some(&bytes),
    )
}

fn http_get_json(url: &str, api_key: &str) -> Result<host_api::HttpResponse, ProviderError> {
    http_request("GET", url, api_key, "application/json", None, None)
}

fn header_value<'a>(response: &'a host_api::HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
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

/// A 2xx upstream body carrying a non-null `error` object (shape from `extract_error`).
fn json_error(value: &Value) -> Option<ProviderError> {
    value.get("error").filter(|error| !error.is_null())?;
    let (code, message) = extract_error(value);
    Some(ProviderError {
        status: 502,
        code,
        message,
    })
}

/// Human message of a failed async job (`error` string or `{name, message}` object).
fn job_error_message(value: &Value, fallback: &str) -> String {
    let message = match value.get("error") {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        Some(Value::Object(object)) => object
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
            .or_else(|| {
                object
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
            }),
        _ => None,
    };
    message.unwrap_or_else(|| fallback.to_string())
}

fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()
}

/// Percent-encodes a URL query/path segment (unreserved `[A-Za-z0-9-._~]` kept).
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let c = byte as char;
        if c.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn sleep_ms(ms: u64) {
    atomic_router_provider_sdk::wasi::clocks::monotonic_clock::wait_for(
        ms.saturating_mul(1_000_000),
    )
    .await;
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
    // upstream top-level fields; mapped fields win on collision.
    if let Some(extensions) = request.get("extensions").and_then(Value::as_object) {
        for (key, value) in extensions {
            if key != "extensions" && !body.contains_key(key) {
                body.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(Value::Object(body))
}

// ---------------------------------------------------------------------------------------
// Upstream response mapping
// ---------------------------------------------------------------------------------------

fn extract_error(value: &Value) -> (String, String) {
    let mut code = "upstream_error".to_string();
    let mut message = String::new();
    match value.get("error") {
        Some(Value::Object(object)) => {
            if let Some(found) = object
                .get("code")
                .and_then(Value::as_str)
                .filter(|code| !code.is_empty())
            {
                code = found.to_string();
            } else if let Some(found) = object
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
        }
        Some(Value::String(text)) if !text.is_empty() => message = text.clone(),
        _ => {}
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

/// Normalizes an upstream `usage` block to the router's usage shape (D105, D294):
/// uncached `input_tokens`, `output_tokens`, `cached_input_tokens` and the additional
/// `measures` counters — `cache_write_tokens` / `cache_write_1h_tokens` (cache creation),
/// `reasoning_tokens` (completion/output token details), `audio_input_tokens` /
/// `audio_output_tokens` (prompt/completion token details audio), `image_tokens` /
/// `image_output_tokens` (prompt/completion token details image) and server-tool
/// `call_<slug>` counts. Detail tokens are subsets of the base prompt/completion counts
/// (the cost layer carves them out when priced separately, D336). Absent counters stay 0.
fn normalize_usage(usage: &Value) -> Value {
    let object = usage.as_object();
    let get_u64 = |key: &str| {
        object
            .and_then(|object| object.get(key))
            .and_then(Value::as_u64)
    };
    let detail = |parent: &str, key: &str| {
        object
            .and_then(|object| object.get(parent))
            .and_then(|details| details.get(key))
            .and_then(Value::as_u64)
    };
    let anthropic_style = get_u64("cache_read_input_tokens").is_some();
    let prompt_tokens = get_u64("prompt_tokens");
    let mut prompt = prompt_tokens.or_else(|| get_u64("input_tokens"));
    let completion = get_u64("completion_tokens")
        .or_else(|| get_u64("output_tokens"))
        .unwrap_or(0);
    let mut cached = detail("prompt_tokens_details", "cached_tokens")
        .or_else(|| detail("input_tokens_details", "cached_tokens"))
        .or_else(|| get_u64("cached_tokens"))
        .or_else(|| get_u64("prompt_cache_hit_tokens"))
        .or_else(|| get_u64("cache_read_input_tokens"))
        .unwrap_or(0);
    let cache_write = detail("prompt_tokens_details", "cache_write_tokens")
        .or_else(|| detail("input_tokens_details", "cache_write_tokens"))
        .or_else(|| get_u64("cache_creation_input_tokens"))
        .unwrap_or(0);
    let cache_write_1h = object
        .and_then(|object| object.get("cache_creation"))
        .and_then(|creation| creation.get("ephemeral_1h_input_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| get_u64("claude_cache_creation_1_h_tokens"))
        .unwrap_or(0)
        .min(cache_write);
    let cache_write_5m = cache_write.saturating_sub(cache_write_1h);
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
    // Anthropic-style input_tokens excludes cache reads, so cache_read_input_tokens may
    // legitimately exceed input_tokens; only clamp the OpenAI-style subset (D336).
    let cached = if anthropic_style {
        cached
    } else {
        cached.min(prompt)
    };
    // OpenAI-style prompt/input token counts include cached and cache-write subsets;
    // Anthropic-style input_tokens already excludes cache read/creation.
    let uncached = if anthropic_style {
        prompt
    } else {
        prompt
            .saturating_sub(cached)
            .saturating_sub(cache_write_5m + cache_write_1h)
    };
    let reasoning = detail("completion_tokens_details", "reasoning_tokens")
        .or_else(|| detail("output_tokens_details", "reasoning_tokens"))
        .unwrap_or(0);
    let audio_input = detail("prompt_tokens_details", "audio_tokens")
        .or_else(|| detail("input_tokens_details", "audio_tokens"))
        .unwrap_or(0);
    let audio_output = detail("completion_tokens_details", "audio_tokens")
        .or_else(|| detail("output_tokens_details", "audio_tokens"))
        .unwrap_or(0);
    let image_tokens = detail("prompt_tokens_details", "image_tokens")
        .or_else(|| detail("input_tokens_details", "image_tokens"))
        .unwrap_or(0);
    let image_output = detail("completion_tokens_details", "image_tokens")
        .or_else(|| detail("output_tokens_details", "image_tokens"))
        .unwrap_or(0);
    let mut measures = Map::new();
    measures.insert("cache_write_tokens".to_string(), json!(cache_write_5m));
    measures.insert("cache_write_1h_tokens".to_string(), json!(cache_write_1h));
    measures.insert("reasoning_tokens".to_string(), json!(reasoning));
    measures.insert("audio_input_tokens".to_string(), json!(audio_input));
    measures.insert("audio_output_tokens".to_string(), json!(audio_output));
    measures.insert("image_tokens".to_string(), json!(image_tokens));
    measures.insert("image_output_tokens".to_string(), json!(image_output));
    // Server-tool call counts from known upstream maps (`server_tool_use` Anthropic,
    // `server_tool_calls`/`server_tools` normalized variants); each numeric entry becomes
    // `call_<slug(name)>` with known upstream aliases mapped to catalog tag names.
    for map_key in ["server_tool_use", "server_tool_calls", "server_tools"] {
        if let Some(calls) = object
            .and_then(|object| object.get(map_key))
            .and_then(Value::as_object)
        {
            for (name, count) in calls {
                let Some(count) = count.as_u64() else {
                    continue;
                };
                if count == 0 {
                    continue;
                }
                let alias = name
                    .strip_suffix("_requests")
                    .or_else(|| name.strip_suffix("_calls"))
                    .unwrap_or(name);
                let canonical = match alias {
                    "web_search" => "websearch_tool",
                    "web_search_preview" => "websearch_tool",
                    "code_interpreter" => "code_interpreter",
                    other => other,
                };
                let slug = crate::schema::slug_tool(canonical);
                if slug.is_empty() {
                    continue;
                }
                measures.insert(format!("call_{slug}"), json!(count));
            }
        }
    }
    json!({
        "input_tokens": uncached,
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
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("upstream returned invalid JSON: {error}"),
        )
    })?;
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

#[cfg(test)]
fn stream_events(body: &[u8]) -> Vec<Vec<u8>> {
    let mut parser = StreamParser::new();
    let mut items = parser.feed(body);
    items.extend(parser.finish());
    items
}

struct StreamParser {
    state: StreamState,
    buffer: Vec<u8>,
    raw: Vec<u8>,
    data_lines: Vec<String>,
}

impl StreamParser {
    fn new() -> Self {
        Self {
            state: StreamState::default(),
            buffer: Vec::new(),
            raw: Vec::new(),
            data_lines: Vec::new(),
        }
    }

    fn done(&self) -> bool {
        self.state.done
    }

    /// Feeds one upstream body chunk and returns the chat events it completed (D348).
    fn feed(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.raw.extend_from_slice(chunk);
        self.buffer.extend_from_slice(chunk);
        while let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=position).collect();
            let text = String::from_utf8_lossy(&line[..line.len().saturating_sub(1)]).into_owned();
            self.line(text.strip_suffix('\r').unwrap_or(&text));
            if self.state.done {
                break;
            }
        }
        std::mem::take(&mut self.state.items)
    }

    fn line(&mut self, line: &str) {
        if line.is_empty() {
            if !self.data_lines.is_empty() {
                let payload = self.data_lines.join("\n");
                self.data_lines.clear();
                dispatch_stream_data(&payload, &mut self.state);
            }
            return;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            self.data_lines
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }

    /// Ends the stream: flush the last line, the non-SSE fallback, usage and finish.
    fn finish(mut self) -> Vec<Vec<u8>> {
        if !self.state.done && !self.buffer.is_empty() {
            let text = String::from_utf8_lossy(&self.buffer).into_owned();
            self.buffer.clear();
            if !text.is_empty() {
                self.line(text.strip_suffix('\r').unwrap_or(&text));
            }
        }
        if !self.state.done && !self.data_lines.is_empty() {
            let payload = self.data_lines.join("\n");
            self.data_lines.clear();
            dispatch_stream_data(&payload, &mut self.state);
        }
        if !self.state.saw_data && !self.state.done {
            let text = String::from_utf8_lossy(&self.raw).into_owned();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                self.state.stream_error = Some((
                    "upstream_error".to_string(),
                    "upstream returned an empty stream".to_string(),
                ));
            } else {
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(value)
                        if value.get("error").is_some_and(|error| !error.is_null())
                            && value.get("choices").is_none() =>
                    {
                        self.state.stream_error = Some(extract_error(&value));
                    }
                    Ok(value) if value.get("choices").is_some() => {
                        consume_completion_as_stream(&value, &mut self.state);
                    }
                    Ok(_) => {
                        self.state.stream_error = Some((
                            "upstream_error".to_string(),
                            "upstream returned a non-SSE stream".to_string(),
                        ));
                    }
                    Err(_) => {
                        self.state.stream_error = Some((
                            "upstream_error".to_string(),
                            "upstream returned a non-SSE stream".to_string(),
                        ));
                    }
                }
            }
        }
        if let Some(usage) = self.state.usage.take() {
            let mut usage_object = match usage {
                Value::Object(object) => object,
                _ => Map::new(),
            };
            usage_object.insert(
                "schema".to_string(),
                Value::String(CHAT_EVENT_SCHEMA.to_string()),
            );
            usage_object.insert("type".to_string(), Value::String("usage".to_string()));
            push_event(&mut self.state, Value::Object(usage_object));
        }
        let finish = if let Some((code, message)) = self.state.stream_error.take() {
            json!({
                "schema": CHAT_EVENT_SCHEMA,
                "type": "finish",
                "reason": "error",
                "error": {"code": code, "message": message},
            })
        } else {
            let reason = normalized_finish_reason(
                self.state.finish_reason.as_deref(),
                self.state.had_tool_calls,
            );
            json!({
                "schema": CHAT_EVENT_SCHEMA,
                "type": "finish",
                "reason": reason,
            })
        };
        push_event(&mut self.state, finish);
        self.state.items
    }
}

/// Streams a chat response as the upstream body arrives (D348): each completed SSE event
/// is written to the returned WIT stream immediately instead of after the body closes.
fn spawn_http_stream(handle: http_stream::HttpStreamHandle) -> CallResult {
    let (mut writer, reader) = atomic_router_provider_sdk::wit_stream::new::<Vec<u8>>();
    atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
        let mut parser = StreamParser::new();
        loop {
            match handle.next().await {
                Ok(Some(chunk)) => {
                    let items = parser.feed(&chunk);
                    if !items.is_empty() && !writer.write_all(items).await.is_empty() {
                        break;
                    }
                    if parser.done() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        let tail = parser.finish();
        if !tail.is_empty() {
            let _ = writer.write_all(tail).await;
        }
        handle.close();
    });
    CallResult::Stream(reader)
}

// ---------------------------------------------------------------------------------------
// Surface handlers
// ---------------------------------------------------------------------------------------

async fn chat(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let payload: Value = serde_json::from_slice(&call.payload).map_err(|error| {
        provider_error(
            400,
            "invalid_request",
            format!("invalid chat payload: {error}"),
        )
    })?;
    let request = payload.as_object().ok_or_else(|| {
        provider_error(400, "invalid_request", "chat payload must be a JSON object")
    })?;
    match request.get("schema").and_then(Value::as_str) {
        Some(CHAT_REQUEST_SCHEMA) => {}
        Some(other) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("chat payload schema is `{other}`"),
            ));
        }
        None => {
            return Err(provider_error(
                400,
                "invalid_request",
                "chat payload has no schema",
            ));
        }
    }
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
    let body = build_chat_request(request, &model, stream)?;
    if stream {
        let bytes = serde_json::to_vec(&body).map_err(|error| {
            provider_error(500, "internal", format!("serialize request: {error}"))
        })?;
        let request = build_http_request(
            "POST",
            &format!("{base_url}/chat/completions"),
            api_key,
            "text/event-stream",
            Some("application/json"),
            Some(&bytes),
        );
        let (head, handle) = http_stream::open(&request)
            .map_err(|error| provider_error(502, "upstream_error", error))?;
        if !(200..300).contains(&head.status) {
            let mut response_body = Vec::new();
            while let Ok(Some(chunk)) = handle.next().await {
                response_body.extend_from_slice(&chunk);
            }
            handle.close();
            return Err(upstream_http_error(head.status, &response_body));
        }
        return Ok(spawn_http_stream(handle));
    }
    let response = http_post_json(
        &format!("{base_url}/chat/completions"),
        api_key,
        stream,
        &body,
    )?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    Ok(CallResult::Complete(complete_response(&response.body)?))
}

fn embedding(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let payload: Value = serde_json::from_slice(&call.payload).map_err(|error| {
        provider_error(
            400,
            "invalid_request",
            format!("invalid embedding payload: {error}"),
        )
    })?;
    let request = payload.as_object().ok_or_else(|| {
        provider_error(
            400,
            "invalid_request",
            "embedding payload must be a JSON object",
        )
    })?;
    match request.get("schema").and_then(Value::as_str) {
        Some(EMBEDDING_REQUEST_SCHEMA) => {}
        Some(other) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("embedding payload schema is `{other}`"),
            ));
        }
        None => {
            return Err(provider_error(
                400,
                "invalid_request",
                "embedding payload has no schema",
            ));
        }
    }
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "embedding invocation has no model"))?
        .to_string();
    let input = request
        .get("input")
        .filter(|input| input.is_string() || input.is_array())
        .cloned()
        .ok_or_else(|| provider_error(400, "invalid_request", "embedding payload has no input"))?;
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model));
    body.insert("input".to_string(), input);
    if let Some(dimensions) = request
        .get("dimensions")
        .filter(|dimensions| !dimensions.is_null())
    {
        body.insert("dimensions".to_string(), dimensions.clone());
    }
    if let Some(extensions) = request.get("extensions").and_then(Value::as_object) {
        for (key, value) in extensions {
            if key != "extensions" && !body.contains_key(key) {
                body.insert(key.clone(), value.clone());
            }
        }
    }
    let response = http_post_json(
        &format!("{base_url}/embeddings"),
        api_key,
        false,
        &Value::Object(body),
    )?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("upstream returned invalid JSON: {error}"),
        )
    })?;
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
    serde_json::to_vec(&out)
        .map(CallResult::Complete)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        match host_api::get_setting("api_key") {
            Some(api_key) if api_key.trim().is_empty() => {
                return Err(provider_error(
                    400,
                    "invalid_setting",
                    "api_key must not be empty",
                ));
            }
            None => {
                host_api::log(
                    host_api::LogLevel::Warn,
                    "aimlapi: api_key is not set; set it before invoking",
                );
            }
            Some(_) => {}
        }
        for name in ["base_url", "tools_base_url"] {
            if let Some(value) = host_api::get_setting(name) {
                let trimmed = value.trim();
                if trimmed.is_empty() || !valid_http_url(trimmed) {
                    return Err(provider_error(
                        400,
                        "invalid_setting",
                        format!("{name} must be an http(s) URL"),
                    ));
                }
            }
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        catalog::sync(setting_nonempty("api_key").as_deref())?;
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        match call.surface {
            Surface::Chat => chat(&call, &api_key, &base_url).await,
            Surface::Embedding => embedding(&call, &api_key, &base_url),
            Surface::Decision => decision::decision(&call, &api_key, &base_url),
            Surface::AudioTts => audio::audio_tts(&call, &api_key, &base_url).await,
            Surface::AudioStt => audio::audio_stt(&call, &api_key, &base_url).await,
            Surface::Realtime => realtime::realtime(call, &api_key, &base_url),
            Surface::Tool | Surface::Media => {
                let tools_base_url = setting_nonempty("tools_base_url")
                    .unwrap_or_else(|| DEFAULT_TOOLS_BASE_URL.to_string())
                    .trim_end_matches('/')
                    .to_string();
                opaque::opaque(&call, &api_key, &base_url, &tools_base_url).await
            }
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

    #[test]
    fn descriptor_has_settings_models_and_hosts() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert_eq!(
            descriptor.hosts,
            vec![
                "api.aimlapi.com".to_string(),
                "tools.aimlapi.com".to_string(),
                "files.aimlapi.com".to_string()
            ]
        );
        assert_eq!(descriptor.settings.len(), 3);
        assert_eq!(descriptor.settings[0].name, "api_key");
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert_eq!(descriptor.settings[1].name, "base_url");
        assert_eq!(descriptor.settings[1].kind, SettingKind::Url);
        assert_eq!(
            descriptor.settings[1].default.as_deref(),
            Some(DEFAULT_BASE_URL)
        );
        assert_eq!(descriptor.settings[2].name, "tools_base_url");
        assert_eq!(descriptor.settings[2].kind, SettingKind::Url);
        assert!(!descriptor.settings[2].required);
        assert_eq!(
            descriptor.settings[2].default.as_deref(),
            Some(DEFAULT_TOOLS_BASE_URL)
        );
        assert_eq!(descriptor.models.len(), 12);
        let flash = model(&descriptor, Surface::Chat, "deepseek/deepseek-v4.1-flash");
        assert_eq!(rule_rate(flash, "input_tokens"), (0.0675, 1_000_000.0));
        assert_eq!(
            rule_rate(flash, "cached_input_tokens"),
            (0.00135, 1_000_000.0)
        );
        assert_eq!(rule_rate(flash, "output_tokens"), (0.27, 1_000_000.0));
        let flash_1214 = descriptor
            .models
            .iter()
            .find(|model| model.declared_name == "deepseek/deepseek-v4.1-flash-1214")
            .expect("deepseek/deepseek-v4.1-flash-1214 is declared");
        assert_eq!(flash_1214.surface, Surface::Chat);
        assert_eq!(
            flash_1214.capabilities,
            vec!["streaming", "tools", "reasoning"]
        );
        let chat = model(&descriptor, Surface::Chat, "deepseek/deepseek-chat");
        assert_eq!(rule_rate(chat, "input_tokens"), (0.15, 1_000_000.0));
        assert_eq!(rule_rate(chat, "output_tokens"), (0.6, 1_000_000.0));
        let uncensored = model(
            &descriptor,
            Surface::Chat,
            "aimlapi/deepseek-v4.1-flash-1214-uncensored",
        );
        assert_eq!(rule_rate(uncensored, "input_tokens"), (0.1, 1_000_000.0));
        assert_eq!(rule_rate(uncensored, "output_tokens"), (1.0, 1_000_000.0));
        let gpt_mini = model(&descriptor, Surface::Chat, "openai/gpt-4o-mini");
        assert_eq!(rule_rate(gpt_mini, "input_tokens"), (0.15, 1_000_000.0));
        assert_eq!(rule_rate(gpt_mini, "output_tokens"), (0.6, 1_000_000.0));

        let embedding = model(
            &descriptor,
            Surface::Embedding,
            "openai/text-embedding-3-small",
        );
        assert_eq!(rule_rate(embedding, "input_tokens"), (0.02, 1_000_000.0));
        let decision = model(&descriptor, Surface::Decision, "liquid/d1.2");
        assert_eq!(rule_rate(decision, "requests"), (0.000001, 1.0));
        let classify = model(&descriptor, Surface::Decision, "scaledown/classify");
        assert_eq!(rule_rate(classify, "requests"), (0.0, 1.0));
        let qwen = model(&descriptor, Surface::AudioTts, "alibaba/qwen3-tts-flash");
        assert_eq!(rule_rate(qwen, "seconds"), (0.00006, 1.0));
        let tts_1 = model(&descriptor, Surface::AudioTts, "openai/tts-1");
        assert_eq!(rule_rate(tts_1, "seconds"), (0.00009, 1.0));
        let stt = model(&descriptor, Surface::AudioStt, "deepgram/whisper-tiny");
        assert_eq!(rule_rate(stt, "seconds"), (0.000055, 1.0));
        let realtime = model(
            &descriptor,
            Surface::Realtime,
            "openai/gpt-realtime-2.1-mini",
        );
        assert_eq!(rule_rate(realtime, "seconds"), (0.001, 1.0));
    }

    #[test]
    fn entry_schemas_match_upstream_limits() {
        let descriptor = descriptor();
        let schema = |name: &str| -> Value {
            let entry = descriptor
                .entries
                .iter()
                .find(|entry| entry.manifest.name == name)
                .unwrap_or_else(|| panic!("missing entry {name}"));
            serde_json::from_str(&entry.manifest.input_schema).expect("schema JSON")
        };

        // Upstream tools/search caps `limit` at 40 (D122); the descriptor used to say 50.
        let search = schema("tools_search");
        assert_eq!(search["properties"]["limit"]["minimum"], 1);
        assert_eq!(search["properties"]["limit"]["maximum"], 40);
        assert_eq!(search["properties"]["query"]["maxLength"], 500);

        let image = schema("image_generate");
        assert_eq!(image["properties"]["num_images"]["minimum"], 1);
        assert_eq!(image["properties"]["num_images"]["maximum"], 4);
        assert_eq!(image["properties"]["n"]["maximum"], 10);

        let edit = schema("image_edit");
        assert_eq!(edit["properties"]["n"]["maximum"], 10);

        let video = schema("video_generate");
        assert_eq!(video["properties"]["duration"]["minimum"], 4);
        assert_eq!(video["properties"]["duration"]["maximum"], 15);

        let audio = schema("audio_generate");
        assert_eq!(audio["properties"]["seconds_total"]["minimum"], 1);
        assert_eq!(audio["properties"]["seconds_total"]["maximum"], 47);
        assert_eq!(audio["properties"]["seconds_start"]["minimum"], 1);
        assert_eq!(audio["properties"]["seconds_start"]["maximum"], 47);
        assert_eq!(audio["properties"]["steps"]["minimum"], 1);
        assert_eq!(audio["properties"]["steps"]["maximum"], 1000);

        let run = schema("tools_run");
        assert_eq!(run["properties"]["wait_ms"]["minimum"], 0);
        assert_eq!(run["properties"]["wait_ms"]["maximum"], 120000);
        assert_eq!(run["properties"]["max_cost_usd"]["minimum"], 0);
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
        assert!(descriptor.contract.chars().count() > 0);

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

        let mut entry_keys = std::collections::BTreeSet::new();
        let mut mcp_names = std::collections::BTreeSet::new();
        for entry in &descriptor.entries {
            assert!(matches!(entry.kind, EntryKind::Tool | EntryKind::Media));
            let manifest = &entry.manifest;
            assert!(!manifest.name.is_empty());
            assert!(manifest.name.chars().count() <= 128);
            assert!(entry_keys.insert((format!("{:?}", entry.kind), manifest.name.clone())));
            let raw_mcp = format!("local_atomic_router_provider_aimlapi__{}", manifest.name);
            assert!(!raw_mcp.is_empty());
            let mcp: String = raw_mcp
                .chars()
                .map(|c| {
                    let c = c.to_ascii_lowercase();
                    if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            assert!(mcp.len() <= 64, "mcp_name {mcp} is longer than 64");
            assert!(mcp_names.insert(mcp));
            assert!(!manifest.description.is_empty());
            let schema: Value = serde_json::from_str(&manifest.input_schema)
                .unwrap_or_else(|error| panic!("{} input_schema: {error}", manifest.name));
            assert!(schema.is_object());
            assert_eq!(schema["type"], "object");
            assert!(manifest.output_schema.is_none());
            valid_price(&manifest.price);
            assert_eq!(rule_rate_from_price(&manifest.price, "calls"), (0.0, 1.0));
            assert_eq!(rule_rate_from_price(&manifest.price, "usd"), (1.0, 1.0));
        }
        let names: Vec<&str> = descriptor
            .entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "image_generate",
                "image_edit",
                "video_generate",
                "video_get",
                "audio_generate",
                "ocr",
                "mesh_generate",
                "tools_search",
                "tools_run"
            ]
        );
        assert_eq!(
            descriptor
                .entries
                .iter()
                .filter(|entry| entry.kind == EntryKind::Media)
                .count(),
            7
        );
        assert_eq!(
            descriptor
                .entries
                .iter()
                .filter(|entry| entry.kind == EntryKind::Tool)
                .count(),
            2
        );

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
        assert!(descriptor.hosts.contains(&"api.aimlapi.com".to_string()));
        assert!(descriptor.hosts.contains(&"tools.aimlapi.com".to_string()));
    }

    fn rule_rate_from_price(price: &Price, measure: &str) -> (f64, f64) {
        price
            .rules
            .iter()
            .find(|rule| rule.measure == measure)
            .map(|rule| (rule.rate, rule.per))
            .unwrap_or_else(|| panic!("no {measure} rule"))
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
    fn base64_and_percent_encoding_helpers() {
        let encoded = base64_encode(b"hello");
        assert_eq!(encoded, "aGVsbG8=");
        assert_eq!(base64_decode("aGVs bG8=").expect("decode"), b"hello");
        assert!(base64_decode("!!!").is_none());
        assert_eq!(
            percent_encode("openai/gpt-realtime-2.1-mini"),
            "openai%2Fgpt-realtime-2.1-mini"
        );
        assert_eq!(percent_encode("a b~_.-"), "a%20b~_.-");
    }

    #[test]
    fn forwards_reasoning_effort_extension_top_level() {
        let request = json!({
            "schema": "atomic-router.chat.request/v1",
            "model": "deepseek/deepseek-v4.1-flash-1214",
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
            "extensions": {"reasoning_effort": "none"}
        });
        let body = build_chat_request(
            request.as_object().expect("object"),
            "deepseek/deepseek-v4.1-flash-1214",
            false,
        )
        .expect("request builds");
        assert_eq!(body["reasoning_effort"], "none");
        assert!(body.get("extensions").is_none());
    }

    #[test]
    fn validates_basic_urls() {
        assert!(valid_http_url("https://api.aimlapi.com/v1"));
        assert!(valid_http_url("https://tools.aimlapi.com"));
        assert!(valid_http_url("http://127.0.0.1:8080/v1"));
        assert!(!valid_http_url("ftp://api.aimlapi.com/v1"));
        assert!(!valid_http_url("https://"));
        assert!(!valid_http_url("https:///v1"));
        assert!(!valid_http_url("https://api.aimlapi.com:notaport/v1"));
    }

    #[test]
    fn maps_chat_request_to_openai_chat() {
        let request = json!({
            "schema": "atomic-router.chat.request/v1",
            "model": "deepseek/deepseek-v4.1-flash",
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
            "deepseek/deepseek-v4.1-flash",
            true,
        )
        .expect("request builds");
        assert_eq!(body["model"], "deepseek/deepseek-v4.1-flash");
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
    fn parses_sse_text_reasoning_tools_usage_and_finish() {
        let sse = r#"data: {"choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}

data: {"choices":[{"index":0,"delta":{"reasoning_content":"think"}}]}

data: {"choices":[{"index":0,"delta":{"content":"Hel"}}]}

data: {"choices":[{"index":0,"delta":{"content":"lo"}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"get_weather","arguments":""}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"city\":"}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Paris\"}"}}]}}]}

data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}

data: {"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":40}}}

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
        assert_eq!(events[7]["reason"], "tool_calls");
    }

    #[test]
    fn stream_error_and_malformed_sse_end_with_error_finish() {
        let events: Vec<Value> = stream_events(
            b"data: {\"error\":{\"message\":\"bad\",\"type\":\"invalid_request_error\"}}\n\n",
        )
        .iter()
        .map(|event| parse_event(event))
        .collect();
        assert_eq!(events.last().expect("finish")["type"], "finish");
        assert_eq!(events.last().expect("finish")["reason"], "error");
        assert_eq!(
            events.last().expect("finish")["error"]["code"],
            "invalid_request_error"
        );
        assert_eq!(events.last().expect("finish")["error"]["message"], "bad");

        let events: Vec<Value> = stream_events(b"data: not json\n\n")
            .iter()
            .map(|event| parse_event(event))
            .collect();
        assert_eq!(events.last().expect("finish")["reason"], "error");
        assert_eq!(
            events.last().expect("finish")["error"]["code"],
            "upstream_error"
        );
    }

    #[test]
    fn non_stream_response_maps_text_tool_calls_and_usage() {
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
                "prompt_tokens_details": {"cached_tokens": 40}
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

        let error = upstream_http_error(500, b"boom");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("boom"));
    }

    #[test]
    fn normalizes_deepseek_cache_usage() {
        let usage = normalize_usage(&json!({
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "prompt_cache_hit_tokens": 4,
            "prompt_cache_miss_tokens": 6
        }));
        assert_eq!(usage["input_tokens"], 6);
        assert_eq!(usage["cached_input_tokens"], 4);
        assert_eq!(usage["output_tokens"], 5);
    }

    #[test]
    fn normalize_usage_extracts_new_measures_from_upstream_details() {
        let usage = normalize_usage(&json!({
            "input_tokens": 100,
            "output_tokens": 40,
            "cache_read_input_tokens": 30,
            "cache_creation_input_tokens": 20,
            "cache_creation": {"ephemeral_1h_input_tokens": 5},
            "input_tokens_details": {"audio_tokens": 12, "image_tokens": 3},
            "output_tokens_details": {"reasoning_tokens": 7, "audio_tokens": 4},
            "server_tool_use": {"web_search_requests": 2, "code_execution_requests": 1}
        }));
        assert_eq!(usage["input_tokens"], 100);
        assert_eq!(usage["cached_input_tokens"], 30);
        assert_eq!(usage["output_tokens"], 40);
        let measures = &usage["measures"];
        assert_eq!(measures["cache_write_tokens"], 15);
        assert_eq!(measures["cache_write_1h_tokens"], 5);
        assert_eq!(measures["reasoning_tokens"], 7);
        assert_eq!(measures["audio_input_tokens"], 12);
        assert_eq!(measures["audio_output_tokens"], 4);
        assert_eq!(measures["image_tokens"], 3);
        assert_eq!(measures["image_output_tokens"], 0);
        assert_eq!(measures["call_websearch_tool"], 2);
        assert_eq!(measures["call_code_execution"], 1);

        // OpenAI chat style: prompt_tokens includes cached + cache-write subsets.
        let openai = normalize_usage(&json!({
            "prompt_tokens": 100,
            "completion_tokens": 10,
            "prompt_tokens_details": {
                "cached_tokens": 40,
                "cache_write_tokens": 10,
                "audio_tokens": 5
            },
            "completion_tokens_details": {"reasoning_tokens": 3, "image_tokens": 6}
        }));
        assert_eq!(openai["input_tokens"], 50);
        assert_eq!(openai["cached_input_tokens"], 40);
        assert_eq!(openai["measures"]["cache_write_tokens"], 10);
        assert_eq!(openai["measures"]["audio_input_tokens"], 5);
        assert_eq!(openai["measures"]["reasoning_tokens"], 3);
        assert_eq!(openai["measures"]["image_output_tokens"], 6);

        // Anthropic-style cache reads are not clamped to input_tokens (D336): input_tokens
        // excludes cache reads, so cache_read_input_tokens > input_tokens is valid.
        let anthropic = normalize_usage(&json!({
            "input_tokens": 10,
            "output_tokens": 20,
            "cache_read_input_tokens": 1000,
            "cache_creation_input_tokens": 50
        }));
        assert_eq!(anthropic["input_tokens"], 10);
        assert_eq!(anthropic["cached_input_tokens"], 1000);
        assert_eq!(anthropic["measures"]["cache_write_tokens"], 50);

        // Absent counters stay 0.
        let bare = normalize_usage(&json!({"prompt_tokens": 4, "completion_tokens": 2}));
        assert_eq!(bare["measures"]["cache_write_tokens"], 0);
        assert_eq!(bare["measures"]["reasoning_tokens"], 0);
        assert_eq!(bare["measures"]["audio_input_tokens"], 0);
    }

    fn descriptor_json_value(descriptor: &Descriptor) -> Value {
        let price_json = |price: &Price| {
            json!({
                "currency": price.currency,
                "rules": price.rules.iter().map(|rule| json!({
                    "measure": rule.measure,
                    "rate": rule.rate,
                    "per": rule.per,
                })).collect::<Vec<_>>(),
            })
        };
        json!({
            "contract": descriptor.contract,
            "models": descriptor.models.iter().map(|model| json!({
                "declared_name": model.declared_name,
                "surface": surface_token(model.surface),
                "capabilities": model.capabilities,
                "price": price_json(&model.price),
                "timeout_ms": model.timeout_ms,
            })).collect::<Vec<_>>(),
            "entries": descriptor.entries.iter().map(|entry| json!({
                "kind": match entry.kind { EntryKind::Tool => "tool", EntryKind::Media => "media" },
                "manifest": {
                    "name": entry.manifest.name,
                    "description": entry.manifest.description,
                    "input_schema": serde_json::from_str::<Value>(&entry.manifest.input_schema).unwrap_or(Value::Null),
                    "output_schema": entry.manifest.output_schema.as_deref().and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    "tags": entry.manifest.tags,
                    "price": price_json(&entry.manifest.price),
                    "timeout_ms": entry.manifest.timeout_ms,
                },
            })).collect::<Vec<_>>(),
            "skills": [],
            "settings": descriptor.settings.iter().map(|setting| json!({
                "name": setting.name,
                "kind": match setting.kind {
                    SettingKind::String => "string",
                    SettingKind::Secret => "secret",
                    SettingKind::Bool => "bool",
                    SettingKind::Number => "number",
                    SettingKind::Url => "url",
                    SettingKind::Oauth => "oauth",
                },
                "required": setting.required,
                "default": setting.default,
                "description": setting.description,
            })).collect::<Vec<_>>(),
            "hosts": descriptor.hosts,
            "dependencies": descriptor.dependencies,
            "catalog_ttl_s": descriptor.catalog_ttl_s,
        })
    }

    #[test]
    fn descriptor_validates_with_shared_validate() {
        let descriptor = descriptor();
        let value = descriptor_json_value(&descriptor);
        crate::validate::validate("local:aimlapi", &value).expect("shared validate");
    }

    #[test]
    fn merge_catalog_prefers_snapshot_rows_and_keeps_generics() {
        let snapshot_models = vec![Model {
            declared_name: "openai/gpt-4o-mini".to_string(),
            surface: Surface::Chat,
            capabilities: vec!["streaming".to_string()],
            price: price_rules(&[("input_tokens", 9.0, 1_000_000.0)]),
            timeout_ms: None,
        }];
        let snapshot_entries = vec![Entry {
            kind: EntryKind::Media,
            manifest: Manifest {
                name: "aimlapi_image_generate_flux_schnell".to_string(),
                description: "image".to_string(),
                input_schema: "{\"type\":\"object\"}".to_string(),
                output_schema: None,
                tags: vec!["aimlapi".to_string(), "media".to_string()],
                price: price_rules(&[("calls", 0.003, 1.0), ("usd", 1.0, 1.0)]),
                timeout_ms: Some(300_000),
            },
        }];
        let (models, entries) = merge_catalog(snapshot_models, snapshot_entries);
        assert_eq!(models.len(), 12);
        let mini = models
            .iter()
            .find(|model| model.declared_name == "openai/gpt-4o-mini")
            .expect("model");
        assert_eq!(
            mini.price
                .rules
                .iter()
                .find(|rule| rule.measure == "input_tokens")
                .map(|rule| rule.rate),
            Some(9.0)
        );
        assert_eq!(entries.len(), 10);
        assert_eq!(
            entries[0].manifest.name,
            "aimlapi_image_generate_flux_schnell"
        );
        for generic in [
            "image_generate",
            "image_edit",
            "video_generate",
            "video_get",
            "audio_generate",
            "ocr",
            "mesh_generate",
            "tools_search",
            "tools_run",
        ] {
            assert!(entries.iter().any(|entry| entry.manifest.name == generic));
        }
        // The merged descriptor (snapshot rows + baseline) still validates.
        let descriptor = Descriptor {
            contract: CONTRACT.to_string(),
            models,
            entries,
            skills: vec![],
            settings: descriptor().settings,
            hosts: vec![
                "api.aimlapi.com".to_string(),
                "tools.aimlapi.com".to_string(),
            ],
            dependencies: vec![],
            catalog_ttl_s: 86_400,
            oauth: None,
        };
        crate::validate::validate("local:aimlapi", &descriptor_json_value(&descriptor))
            .expect("merged shared validate");
    }
}
