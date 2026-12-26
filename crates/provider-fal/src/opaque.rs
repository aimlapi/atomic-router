//! Opaque media entries on the fal.ai Queue API (D126).
//!
//! Eight entries, kind `media`: `image_generate`, `image_edit`, `video_generate`,
//! `audio_tts`, `audio_stt`, `upscale`, `background_remove` (submit + poll + result) and
//! `video_get` (free read by request id). Request `atomic-router.opaque.request/v1`
//! `{arguments}`; response `atomic-router.opaque.response/v1` with the upstream output
//! JSON as text content, `measures.calls = 1` and `measures.usd` equal to the entry's
//! static estimate (no `usd` on the free `video_get` read).

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

use crate::schemas::{
    COHERE_TRANSCRIBE_INPUT, COHERE_TRANSCRIBE_OUTPUT, ESRGAN_INPUT, ESRGAN_OUTPUT,
    FLUX_SCHNELL_INPUT, FLUX_SCHNELL_OUTPUT, HEYGEN_VOICE_TURBO_INPUT, HEYGEN_VOICE_TURBO_OUTPUT,
    IDEOGRAM_V46_EDIT_INPUT, IDEOGRAM_V46_EDIT_OUTPUT, PIXVERSE_V6_TEXT_TO_VIDEO_INPUT,
    PIXVERSE_V6_TEXT_TO_VIDEO_OUTPUT, REMBG_INPUT, REMBG_OUTPUT,
};
use crate::{
    CallResult, Invocation, OPAQUE_REQUEST_SCHEMA, OPAQUE_RESPONSE_SCHEMA, ProviderError,
    http_get_json, json_bytes, parse_envelope, parse_json_body, percent_encode, price_rules,
    provider_error, sleep_ms, truncate, upstream_http_error,
};

/// Poll budget stays inside the host `media_ms` deadline (300 s default).
const MEDIA_POLL_BUDGET_MS: u64 = 240_000;
/// Backoff cap floor when `poll_ms` is below 2000 ms.
const MAX_BACKOFF_MS: u64 = 2_000;
const DEFAULT_VIDEO_ENDPOINT_ID: &str = "fal-ai/pixverse/v6/text-to-video";

const VIDEO_GET_INPUT: &str = r###"{"type":"object","properties":{"id":{"type":"string","description":"fal queue request id returned by video_generate (or named in its timeout error)."},"status_url":{"type":"string","description":"Queue status_url returned by fal (verbatim); when omitted it is derived from endpoint_id + id."},"response_url":{"type":"string","description":"Queue response_url returned by fal (verbatim); when omitted the status body's response_url (or status_url without /status) is used."},"endpoint_id":{"type":"string","default":"fal-ai/pixverse/v6/text-to-video","description":"fal endpoint id whose first two path segments name the owner/app used to derive the queue URL when status_url is omitted."}},"required":["id"],"additionalProperties":true}"###;

pub(super) const ENTRY_NAMES: &[&str] = &[
    "image_generate",
    "image_edit",
    "video_generate",
    "video_get",
    "audio_tts",
    "audio_stt",
    "upscale",
    "background_remove",
];

struct EntrySpec {
    name: &'static str,
    endpoint_id: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    input_schema: &'static str,
    output_schema: Option<&'static str>,
    required: &'static [&'static str],
    estimate_usd: f64,
}

const ENTRY_SPECS: &[EntrySpec] = &[
    EntrySpec {
        name: "image_generate",
        endpoint_id: "fal-ai/flux/schnell",
        description: "Generate images from a text prompt (fal queue endpoint fal-ai/flux/schnell; static estimate $0.003 per call, exact for `image_size: square` — the 1 MP billing minimum).",
        tags: &["image", "media"],
        input_schema: FLUX_SCHNELL_INPUT,
        output_schema: Some(FLUX_SCHNELL_OUTPUT),
        required: &["prompt"],
        estimate_usd: 0.003,
    },
    EntrySpec {
        name: "image_edit",
        endpoint_id: "ideogram/v4.6/edit",
        description: "Edit an image from a text prompt and image_url (fal queue endpoint ideogram/v4.6/edit; static estimate $0.06 per output image — default quality medium at 2K or below; list unit $0.001).",
        tags: &["image", "media"],
        input_schema: IDEOGRAM_V46_EDIT_INPUT,
        output_schema: Some(IDEOGRAM_V46_EDIT_OUTPUT),
        required: &["prompt", "image_url"],
        estimate_usd: 0.06,
    },
    EntrySpec {
        name: "video_generate",
        endpoint_id: DEFAULT_VIDEO_ENDPOINT_ID,
        description: "Generate a video from a text prompt and poll the fal queue until COMPLETED (endpoint fal-ai/pixverse/v6/text-to-video; static estimate $0.225 per call — exact estimate for the default 5 s at 720p without audio, $0.045/s; list base $0.005/s). On timeout call video_get with the request id.",
        tags: &["video", "media"],
        input_schema: PIXVERSE_V6_TEXT_TO_VIDEO_INPUT,
        output_schema: Some(PIXVERSE_V6_TEXT_TO_VIDEO_OUTPUT),
        required: &["prompt"],
        estimate_usd: 0.225,
    },
    EntrySpec {
        name: "video_get",
        endpoint_id: DEFAULT_VIDEO_ENDPOINT_ID,
        description: "Read a fal video job by request id (GET status_url, then response_url when COMPLETED; pending returns the queue status JSON). Derives the queue URL from endpoint_id (default fal-ai/pixverse/v6/text-to-video) and id when status_url is omitted. Free read: measures.calls = 1, no measures.usd.",
        tags: &["video", "media"],
        input_schema: VIDEO_GET_INPUT,
        output_schema: None,
        required: &["id"],
        estimate_usd: 0.0,
    },
    EntrySpec {
        name: "audio_tts",
        endpoint_id: "heygen/heygen-voice/turbo",
        description: "Synthesize speech from text (fal queue endpoint heygen/heygen-voice/turbo; static estimate $0.004 per call — list $0.004 per 1,000 input characters, nominal 1,000-character call).",
        tags: &["audio", "media"],
        input_schema: HEYGEN_VOICE_TURBO_INPUT,
        output_schema: Some(HEYGEN_VOICE_TURBO_OUTPUT),
        required: &["text"],
        estimate_usd: 0.004,
    },
    EntrySpec {
        name: "audio_stt",
        endpoint_id: "fal-ai/cohere-transcribe",
        description: "Transcribe an audio URL to text (fal queue endpoint fal-ai/cohere-transcribe; static estimate $0.004167 per call — list $0.00006944444 per second times a nominal 60-second clip).",
        tags: &["audio", "media"],
        input_schema: COHERE_TRANSCRIBE_INPUT,
        output_schema: Some(COHERE_TRANSCRIBE_OUTPUT),
        required: &["audio_url"],
        estimate_usd: 0.004166667,
    },
    EntrySpec {
        name: "upscale",
        endpoint_id: "fal-ai/esrgan",
        description: "Upscale an image by a scale factor (fal queue endpoint fal-ai/esrgan; static estimate $0.000575 per call — list $0.000575 per compute second times a nominal 1-second call).",
        tags: &["image", "upscale", "media"],
        input_schema: ESRGAN_INPUT,
        output_schema: Some(ESRGAN_OUTPUT),
        required: &["image_url"],
        estimate_usd: 0.000575,
    },
    EntrySpec {
        name: "background_remove",
        endpoint_id: "fal-ai/imageutils/rembg",
        description: "Remove an image background (fal queue endpoint fal-ai/imageutils/rembg; static estimate $0.000575 per call — list $0.000575 per compute second times a nominal 1-second call).",
        tags: &["image", "background", "media"],
        input_schema: REMBG_INPUT,
        output_schema: Some(REMBG_OUTPUT),
        required: &["image_url"],
        estimate_usd: 0.000575,
    },
];

fn entry_spec(name: &str) -> Option<&'static EntrySpec> {
    ENTRY_SPECS.iter().find(|spec| spec.name == name)
}

/// The endpoint ids served by the eight curated static entries (skipped by dynamic sync).
pub(super) fn endpoint_ids() -> impl Iterator<Item = &'static str> {
    ENTRY_SPECS.iter().map(|spec| spec.endpoint_id)
}

pub(super) fn entries() -> Vec<Entry> {
    ENTRY_SPECS
        .iter()
        .map(|spec| Entry {
            kind: EntryKind::Media,
            manifest: Manifest {
                name: spec.name.to_string(),
                description: spec.description.to_string(),
                input_schema: spec.input_schema.to_string(),
                output_schema: spec.output_schema.map(str::to_string),
                tags: spec.tags.iter().map(|tag| (*tag).to_string()).collect(),
                // One `calls` rule holds the static per-call USD estimate, so `sort_price`
                // is the estimated call cost; the module also reports `measures.usd` with
                // the same value, which has no rule and costs 0 (no double count).
                price: price_rules(&[("calls", spec.estimate_usd, 1.0)]),
                timeout_ms: None,
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub(super) struct QueueSettings {
    pub(super) start_timeout_s: f64,
    pub(super) poll_ms: u64,
}

#[derive(Debug)]
struct Outcome {
    content: Vec<Value>,
    is_error: bool,
    usd: Option<f64>,
}

#[derive(Debug)]
struct QueueState {
    status: String,
    request_id: String,
    status_url: Option<String>,
    response_url: Option<String>,
    raw: Value,
}

#[derive(Debug)]
enum PollOutcome {
    Completed(QueueState),
    Pending(QueueState),
}

pub(super) async fn opaque(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
    settings: &QueueSettings,
) -> Result<CallResult, ProviderError> {
    let (args, entry) = opaque_call(call)?;
    let outcome = if entry == "video_get" {
        video_get(&args, api_key, base_url)?
    } else if let Some(spec) = entry_spec(&entry) {
        generate(
            spec.endpoint_id,
            spec.name,
            spec.required,
            Some(spec.estimate_usd),
            &args,
            api_key,
            base_url,
            settings,
        )
        .await?
    } else if let Some(endpoint_id) = crate::dynamic_endpoint_for_entry(&entry) {
        generate(
            &endpoint_id,
            &entry,
            &[],
            None,
            &args,
            api_key,
            base_url,
            settings,
        )
        .await?
    } else {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("unknown opaque entry `{entry}`"),
        ));
    };
    Ok(CallResult::Complete(opaque_bytes(&outcome)?))
}

fn opaque_call(call: &Invocation) -> Result<(Map<String, Value>, String), ProviderError> {
    let request = parse_envelope(&call.payload, OPAQUE_REQUEST_SCHEMA, "opaque")?;
    let args = match request.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(object)) => object.clone(),
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                "opaque payload arguments must be a JSON object",
            ));
        }
    };
    let entry = call
        .entry
        .as_deref()
        .filter(|entry| !entry.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "opaque invocation has no entry"))?;
    if !ENTRY_NAMES.contains(&entry) && crate::dynamic_endpoint_for_entry(entry).is_none() {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("unknown opaque entry `{entry}`"),
        ));
    }
    Ok((args, entry.to_string()))
}

fn opaque_bytes(outcome: &Outcome) -> Result<Vec<u8>, ProviderError> {
    let mut measures = Map::new();
    measures.insert("calls".to_string(), json!(1));
    if let Some(usd) = outcome.usd.filter(|usd| usd.is_finite() && *usd >= 0.0) {
        measures.insert("usd".to_string(), json!(usd));
    }
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": outcome.content,
        "is_error": outcome.is_error,
        "usage": {"measures": Value::Object(measures)},
    });
    json_bytes(&out)
}

fn text_block(value: &Value) -> Value {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    json!({"type": "text", "text": text})
}

fn required_string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<&'a str, ProviderError> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", format!("{entry} requires `{key}`")))
}

fn optional_string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<&'a str>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must not be empty"),
        )),
        Some(Value::String(text)) => Ok(Some(text.trim())),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be a string"),
        )),
    }
}

// ---------------------------------------------------------------------------------------
// Queue API request/response shapes
// ---------------------------------------------------------------------------------------

fn build_submit_request_for(
    endpoint_id: &str,
    entry: &str,
    required: &[&str],
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
    start_timeout_s: f64,
) -> Result<host_api::HttpRequest, ProviderError> {
    for key in required {
        required_string(args, key, entry)?;
    }
    let body = Value::Object(args.clone());
    let bytes = serde_json::to_vec(&body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    Ok(host_api::HttpRequest {
        method: "POST".to_string(),
        url: format!("{}/{}", base_url.trim_end_matches('/'), endpoint_id),
        headers: crate::request_headers(
            api_key,
            "application/json",
            Some("application/json"),
            Some(start_timeout_s),
        ),
        body: Some(bytes),
    })
}

#[cfg(test)]
fn build_submit_request(
    spec: &EntrySpec,
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
    start_timeout_s: f64,
) -> Result<host_api::HttpRequest, ProviderError> {
    build_submit_request_for(
        spec.endpoint_id,
        spec.name,
        spec.required,
        args,
        api_key,
        base_url,
        start_timeout_s,
    )
}

fn fetch(request: host_api::HttpRequest) -> Result<host_api::HttpResponse, ProviderError> {
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn parse_queue_state(body: &[u8]) -> Result<QueueState, ProviderError> {
    let raw = parse_json_body(body)?;
    let status = raw
        .get("status")
        .and_then(Value::as_str)
        .filter(|status| !status.is_empty())
        .ok_or_else(|| provider_error(502, "upstream_error", "fal queue response has no status"))?
        .to_string();
    let nonempty = |key: &str| {
        raw.get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Ok(QueueState {
        status,
        request_id: nonempty("request_id").unwrap_or_default(),
        status_url: nonempty("status_url"),
        response_url: nonempty("response_url"),
        raw,
    })
}

fn queue_status_from_submit(
    response: &host_api::HttpResponse,
) -> Result<QueueState, ProviderError> {
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let state = parse_queue_state(&response.body)?;
    if state.request_id.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "fal queue response has no request_id",
        ));
    }
    if state.status_url.is_none() {
        return Err(provider_error(
            502,
            "upstream_error",
            "fal queue response has no status_url",
        ));
    }
    if state.response_url.is_none() {
        return Err(provider_error(
            502,
            "upstream_error",
            "fal queue response has no response_url",
        ));
    }
    Ok(state)
}

/// A COMPLETED queue status carrying `error` / `error_type` is a failed generation
/// (failure status is 502; `code` is `error_type` when present, else `generation_error`).
fn queue_failure(value: &Value) -> Option<ProviderError> {
    let error_type = value
        .get("error_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|kind| !kind.is_empty());
    let error_message = match value.get("error").filter(|error| !error.is_null()) {
        None => None,
        Some(Value::String(text)) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        Some(Value::Object(object)) => object
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| object.get("detail").and_then(Value::as_str))
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string),
        Some(other) => Some(other.to_string()),
    };
    if error_type.is_none() && error_message.is_none() {
        return None;
    }
    let code = error_type.unwrap_or("generation_error");
    let message = error_message.unwrap_or_else(|| "fal generation failed".to_string());
    Some(provider_error(502, code, truncate(&message, 500)))
}

fn not_found_error(body: &[u8]) -> ProviderError {
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("detail")
                .and_then(Value::as_str)
                .or_else(|| value.get("error").and_then(Value::as_str))
                .map(str::trim)
                .filter(|message| !message.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "fal request not found or result expired".to_string());
    provider_error(404, "not_found", truncate(&message, 500))
}

fn classify_status_response(
    response: &host_api::HttpResponse,
) -> Result<PollOutcome, ProviderError> {
    match response.status {
        200 => {
            let state = parse_queue_state(&response.body)?;
            match state.status.as_str() {
                "COMPLETED" => {
                    if let Some(error) = queue_failure(&state.raw) {
                        return Err(error);
                    }
                    Ok(PollOutcome::Completed(state))
                }
                "IN_QUEUE" | "IN_PROGRESS" => Ok(PollOutcome::Pending(state)),
                other => {
                    if let Some(error) = queue_failure(&state.raw) {
                        Err(error)
                    } else {
                        Err(provider_error(
                            502,
                            "upstream_error",
                            format!("unexpected fal queue status `{other}`"),
                        ))
                    }
                }
            }
        }
        202 => Ok(PollOutcome::Pending(parse_queue_state(&response.body)?)),
        404 => Err(not_found_error(&response.body)),
        status => Err(upstream_http_error(status, &response.body)),
    }
}

fn parse_output_response(response: &host_api::HttpResponse) -> Result<Value, ProviderError> {
    match response.status {
        200 => parse_json_body(&response.body),
        404 => Err(not_found_error(&response.body)),
        status => Err(upstream_http_error(status, &response.body)),
    }
}

fn next_delay(delay: u64, cap: u64) -> u64 {
    (delay.saturating_mul(3) / 2).min(cap)
}

fn timeout_error(request_id: &str, status_url: &str) -> ProviderError {
    provider_error(
        504,
        "timeout",
        format!(
            "fal request `{request_id}` did not finish within {MEDIA_POLL_BUDGET_MS} ms; status_url {status_url}"
        ),
    )
}

async fn poll_until_completed(
    api_key: &str,
    state: &QueueState,
    poll_ms: u64,
) -> Result<QueueState, ProviderError> {
    let status_url = state.status_url.clone().unwrap_or_default();
    let request_id = state.request_id.clone();
    let started = host_api::now_ms();
    let mut delay = poll_ms;
    let cap = poll_ms.max(MAX_BACKOFF_MS);
    loop {
        let elapsed = host_api::now_ms().saturating_sub(started);
        if elapsed >= MEDIA_POLL_BUDGET_MS {
            return Err(timeout_error(&request_id, &status_url));
        }
        let remaining = MEDIA_POLL_BUDGET_MS - elapsed;
        sleep_ms(delay.min(remaining)).await;
        let response = http_get_json(&status_url, api_key)?;
        match classify_status_response(&response)? {
            PollOutcome::Completed(done) => return Ok(done),
            PollOutcome::Pending(_) => {
                delay = next_delay(delay, cap);
            }
        }
    }
}

fn response_url_or(
    status_response_url: Option<String>,
    fallback: Option<String>,
) -> Result<String, ProviderError> {
    status_response_url.or(fallback).ok_or_else(|| {
        provider_error(
            502,
            "upstream_error",
            "fal queue status has no response_url",
        )
    })
}

#[allow(clippy::too_many_arguments)]
async fn generate(
    endpoint_id: &str,
    entry: &str,
    required: &[&str],
    estimate_usd: Option<f64>,
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
    settings: &QueueSettings,
) -> Result<Outcome, ProviderError> {
    let request = build_submit_request_for(
        endpoint_id,
        entry,
        required,
        args,
        api_key,
        base_url,
        settings.start_timeout_s,
    )?;
    let response = fetch(request)?;
    let submitted = queue_status_from_submit(&response)?;
    let submitted_response_url = submitted.response_url.clone();
    let done = match submitted.status.as_str() {
        "COMPLETED" => {
            if let Some(error) = queue_failure(&submitted.raw) {
                return Err(error);
            }
            submitted
        }
        "IN_QUEUE" | "IN_PROGRESS" => {
            poll_until_completed(api_key, &submitted, settings.poll_ms).await?
        }
        other => {
            return Err(provider_error(
                502,
                "upstream_error",
                format!("unexpected fal queue status `{other}`"),
            ));
        }
    };
    let response_url = response_url_or(done.response_url, submitted_response_url)?;
    let result = http_get_json(&response_url, api_key)?;
    let output = parse_output_response(&result)?;
    Ok(Outcome {
        content: vec![text_block(&output)],
        is_error: false,
        usd: estimate_usd,
    })
}

/// Derived queue URLs for `endpoint_id` + request id: the owner/app are the first two
/// path segments (`fal-ai/pixverse/v6/text-to-video` -> `fal-ai/pixverse`).
fn queue_urls(
    base_url: &str,
    endpoint_id: &str,
    id: &str,
) -> Result<(String, String), ProviderError> {
    let mut parts = endpoint_id.split('/').filter(|part| !part.is_empty());
    let (Some(owner), Some(app)) = (parts.next(), parts.next()) else {
        return Err(provider_error(
            400,
            "invalid_request",
            "video_get `endpoint_id` must have at least two path segments",
        ));
    };
    let base = base_url.trim_end_matches('/');
    let id = percent_encode(id);
    Ok((
        format!("{base}/{owner}/{app}/requests/{id}/status"),
        format!("{base}/{owner}/{app}/requests/{id}"),
    ))
}

/// Derives the result URL from an explicit `status_url`: drops fragment/query and a
/// trailing `/`, then strips the `/status` suffix.
fn response_url_from_status(status_url: &str) -> Option<String> {
    let no_fragment = status_url.split('#').next().unwrap_or(status_url);
    let no_query = no_fragment.split('?').next().unwrap_or(no_fragment);
    no_query
        .trim_end_matches('/')
        .strip_suffix("/status")
        .map(str::to_string)
}

fn resolve_video_get_urls(
    args: &Map<String, Value>,
    base_url: &str,
) -> Result<(String, Option<String>), ProviderError> {
    let id = required_string(args, "id", "video_get")?.to_string();
    let status_url = optional_string(args, "status_url", "video_get")?.map(str::to_string);
    let response_url = optional_string(args, "response_url", "video_get")?.map(str::to_string);
    match status_url {
        Some(status_url) => {
            let fallback = response_url.or_else(|| response_url_from_status(&status_url));
            Ok((status_url, fallback))
        }
        None => {
            let endpoint_id = optional_string(args, "endpoint_id", "video_get")?
                .unwrap_or(DEFAULT_VIDEO_ENDPOINT_ID)
                .to_string();
            let (status_url, derived_response) = queue_urls(base_url, &endpoint_id, &id)?;
            Ok((status_url, response_url.or(Some(derived_response))))
        }
    }
}

fn video_get(
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let (status_url, fallback_response_url) = resolve_video_get_urls(args, base_url)?;
    let response = http_get_json(&status_url, api_key)?;
    match classify_status_response(&response)? {
        PollOutcome::Completed(state) => {
            let response_url = state
                .response_url
                .or(fallback_response_url)
                .ok_or_else(|| {
                    provider_error(
                        502,
                        "upstream_error",
                        "fal queue status has no response_url",
                    )
                })?;
            let result = http_get_json(&response_url, api_key)?;
            let output = parse_output_response(&result)?;
            // A read is free: the generation was charged once by video_generate (D122).
            Ok(Outcome {
                content: vec![text_block(&output)],
                is_error: false,
                usd: None,
            })
        }
        PollOutcome::Pending(state) => Ok(Outcome {
            content: vec![text_block(&state.raw)],
            is_error: false,
            usd: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    fn http_response(status: u16, body: Value) -> host_api::HttpResponse {
        host_api::HttpResponse {
            status,
            headers: vec![],
            body: body.to_string().into_bytes(),
        }
    }

    fn whole_entry_price(entry: &Entry) -> (f64, f64) {
        entry
            .manifest
            .price
            .rules
            .iter()
            .find(|rule| rule.measure == "calls")
            .map(|rule| (rule.rate, rule.per))
            .expect("calls rule")
    }

    #[test]
    fn entries_match_specs_and_static_prices() {
        let curated = entries();
        let names: Vec<&str> = curated
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(names, ENTRY_NAMES);
        assert_eq!(curated.len(), 8);
        for entry in &curated {
            assert_eq!(entry.kind, EntryKind::Media);
            assert_eq!(entry.manifest.price.currency, "USD");
            assert_eq!(entry.manifest.price.rules.len(), 1);
            let spec = entry_spec(&entry.manifest.name).expect("spec");
            assert_eq!(
                whole_entry_price(entry),
                (spec.estimate_usd, 1.0),
                "{}",
                entry.manifest.name
            );
            // sort_price for a media entry is calls(1) * rate / per.
            let (rate, per) = whole_entry_price(entry);
            assert!((rate / per - spec.estimate_usd).abs() < 1e-12);
            let input: Value = serde_json::from_str(&entry.manifest.input_schema).expect("schema");
            assert_eq!(input["type"], "object");
            assert!(input["properties"].is_object());
            assert_eq!(
                input["required"],
                json!(spec.required.iter().collect::<Vec<_>>())
            );
            match spec.output_schema {
                Some(schema) => {
                    let output: Value = serde_json::from_str(schema).expect("output schema");
                    assert_eq!(output["type"], "object");
                    assert_eq!(entry.manifest.output_schema.as_deref(), Some(schema));
                }
                None => assert!(entry.manifest.output_schema.is_none()),
            }
            assert!(!entry.manifest.description.is_empty());
            assert!(!entry.manifest.tags.is_empty());
        }
        assert_eq!(
            entry_spec("image_generate").expect("spec").estimate_usd,
            0.003
        );
        assert_eq!(
            entry_spec("image_generate").expect("spec").endpoint_id,
            "fal-ai/flux/schnell"
        );
        assert_eq!(
            entry_spec("image_edit").expect("spec").endpoint_id,
            "ideogram/v4.6/edit"
        );
        assert_eq!(
            entry_spec("video_generate").expect("spec").endpoint_id,
            "fal-ai/pixverse/v6/text-to-video"
        );
        assert_eq!(
            entry_spec("audio_tts").expect("spec").endpoint_id,
            "heygen/heygen-voice/turbo"
        );
        assert_eq!(
            entry_spec("audio_stt").expect("spec").endpoint_id,
            "fal-ai/cohere-transcribe"
        );
        assert_eq!(
            entry_spec("upscale").expect("spec").endpoint_id,
            "fal-ai/esrgan"
        );
        assert_eq!(
            entry_spec("background_remove").expect("spec").endpoint_id,
            "fal-ai/imageutils/rembg"
        );
        assert_eq!(entry_spec("video_get").expect("spec").estimate_usd, 0.0);
        assert!(
            entry_spec("video_get")
                .expect("spec")
                .output_schema
                .is_none()
        );

        let descriptor = crate::descriptor();
        assert_eq!(descriptor.entries.len(), 9);
        let schema_entry = descriptor
            .entries
            .iter()
            .find(|entry| entry.manifest.name == "fal_schema")
            .expect("fal_schema static entry");
        assert_eq!(schema_entry.kind, EntryKind::Tool);
        assert_eq!(whole_entry_price(schema_entry), (0.0, 1.0));
        assert_eq!(schema_entry.manifest.tags, vec!["fal", "schema", "openapi"]);
    }

    #[test]
    fn entry_schemas_match_upstream_required_fields_and_limits() {
        let schema = |name: &str| -> Value {
            let entry = crate::descriptor()
                .entries
                .into_iter()
                .find(|entry| entry.manifest.name == name)
                .unwrap_or_else(|| panic!("missing entry {name}"));
            serde_json::from_str(&entry.manifest.input_schema).expect("schema JSON")
        };

        let image = schema("image_generate");
        assert_eq!(image["required"], json!(["prompt"]));
        assert_eq!(image["properties"]["num_inference_steps"]["minimum"], 1);
        assert_eq!(image["properties"]["num_inference_steps"]["maximum"], 12);
        assert_eq!(image["properties"]["num_images"]["maximum"], 4);
        assert_eq!(
            image["properties"]["image_size"]["default"],
            "landscape_4_3"
        );

        let edit = schema("image_edit");
        assert_eq!(edit["required"], json!(["prompt", "image_url"]));
        assert_eq!(edit["properties"]["num_images"]["maximum"], 8);
        assert_eq!(edit["properties"]["quality"]["default"], "medium");
        assert_eq!(edit["properties"]["edit_precision"]["default"], "regular");

        let video = schema("video_generate");
        assert_eq!(video["required"], json!(["prompt"]));
        assert_eq!(video["properties"]["duration"]["default"], 5);
        assert_eq!(video["properties"]["resolution"]["enum"][0], "360p");
        assert_eq!(video["properties"]["aspect_ratio"]["default"], "16:9");

        let tts = schema("audio_tts");
        assert_eq!(tts["required"], json!(["text"]));
        assert_eq!(tts["properties"]["voice"]["default"], "Jonah");
        assert_eq!(tts["properties"]["expressiveness_boost"]["maximum"], 1);

        let stt = schema("audio_stt");
        assert_eq!(stt["required"], json!(["audio_url"]));
        assert_eq!(stt["properties"]["language"]["default"], "en");
        assert_eq!(stt["properties"]["max_new_tokens"]["maximum"], 1014);

        let upscale = schema("upscale");
        assert_eq!(upscale["required"], json!(["image_url"]));
        assert_eq!(upscale["properties"]["scale"]["minimum"], 1);
        assert_eq!(upscale["properties"]["scale"]["maximum"], 8);
        assert_eq!(
            upscale["properties"]["model"]["default"],
            "RealESRGAN_x4plus"
        );

        let remove = schema("background_remove");
        assert_eq!(remove["required"], json!(["image_url"]));
        assert_eq!(remove["properties"]["crop_to_bbox"]["default"], false);

        let get = schema("video_get");
        assert_eq!(get["required"], json!(["id"]));
        assert_eq!(
            get["properties"]["endpoint_id"]["default"],
            "fal-ai/pixverse/v6/text-to-video"
        );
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
        let descriptor = crate::descriptor();
        assert_eq!(descriptor.contract, "atomic-router:provider@0.3.0");
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.entries.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.skills.len() <= 16);

        let mut entry_keys = std::collections::BTreeSet::new();
        let mut mcp_names = std::collections::BTreeSet::new();
        for entry in &descriptor.entries {
            assert!(matches!(entry.kind, EntryKind::Tool | EntryKind::Media));
            let manifest = &entry.manifest;
            assert!(!manifest.name.is_empty());
            assert!(manifest.name.chars().count() <= 128);
            assert!(entry_keys.insert((format!("{:?}", entry.kind), manifest.name.clone())));
            let raw_mcp = format!("local_atomic_router_provider_fal__{}", manifest.name);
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
            if let Some(output) = &manifest.output_schema {
                let output: Value =
                    serde_json::from_str(output).expect("output_schema parses as JSON");
                assert!(output.is_object());
            }
            valid_price(&manifest.price);
        }

        let mut setting_names = std::collections::BTreeSet::new();
        for setting in &descriptor.settings {
            assert!(!setting.name.is_empty());
            assert!(setting_names.insert(setting.name.clone()));
            if let Some(default) = &setting.default
                && setting.kind == SettingKind::Url
            {
                assert!(crate::valid_http_url(default));
            }
        }
        for host in &descriptor.hosts {
            assert!(valid_host(host), "bad host {host}");
        }
        assert_eq!(
            descriptor.hosts,
            vec![
                "queue.fal.run".to_string(),
                "api.fal.ai".to_string(),
                "fal.ai".to_string()
            ]
        );
        assert_eq!(descriptor.catalog_ttl_s, 86400);
        assert!(descriptor.dependencies.is_empty());
    }

    #[test]
    fn submit_request_builds_queue_post_and_checks_required_fields() {
        let spec = entry_spec("image_generate").expect("spec");
        let request = build_submit_request(
            spec,
            &args(json!({"prompt": "a red fox", "image_size": "square", "seed": null})),
            "secret",
            "https://queue.fal.run/",
            30.0,
        )
        .expect("request");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://queue.fal.run/fal-ai/flux/schnell");
        assert!(
            request
                .headers
                .contains(&("authorization".to_string(), "Key secret".to_string()))
        );
        assert!(
            request
                .headers
                .contains(&("x-fal-request-start-timeout".to_string(), "30".to_string()))
        );
        assert!(
            request
                .headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        let body: Value =
            serde_json::from_slice(request.body.as_deref().expect("body")).expect("JSON");
        assert_eq!(
            body,
            json!({"prompt": "a red fox", "image_size": "square", "seed": null})
        );

        let request = build_submit_request(
            spec,
            &args(json!({"prompt": "x"})),
            "secret",
            "https://queue.fal.run",
            12.5,
        )
        .expect("request");
        assert!(request.headers.contains(&(
            "x-fal-request-start-timeout".to_string(),
            "12.5".to_string()
        )));

        assert_eq!(
            build_submit_request(spec, &args(json!({})), "k", "https://queue.fal.run", 30.0)
                .expect_err("missing prompt")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_submit_request(
                spec,
                &args(json!({"prompt": ""})),
                "k",
                "https://queue.fal.run",
                30.0
            )
            .expect_err("empty prompt")
            .code,
            "invalid_request"
        );

        let edit = entry_spec("image_edit").expect("spec");
        let request = build_submit_request(
            edit,
            &args(json!({"prompt": "blue", "image_url": "https://x/a.png"})),
            "k",
            "https://queue.fal.run",
            30.0,
        )
        .expect("request");
        assert_eq!(request.url, "https://queue.fal.run/ideogram/v4.6/edit");
        assert_eq!(
            build_submit_request(
                edit,
                &args(json!({"prompt": "blue"})),
                "k",
                "https://queue.fal.run",
                30.0
            )
            .expect_err("missing image")
            .code,
            "invalid_request"
        );
        assert_eq!(
            build_submit_request(
                edit,
                &args(json!({"prompt": "blue", "image_url": 7})),
                "k",
                "https://queue.fal.run",
                30.0
            )
            .expect_err("non-string image")
            .code,
            "invalid_request"
        );

        for name in [
            "video_generate",
            "audio_tts",
            "audio_stt",
            "upscale",
            "background_remove",
        ] {
            let spec = entry_spec(name).expect("spec");
            assert_eq!(
                build_submit_request(spec, &args(json!({})), "k", "https://queue.fal.run", 30.0)
                    .expect_err("missing required")
                    .code,
                "invalid_request",
                "{name}"
            );
        }
    }

    #[test]
    fn queue_status_from_submit_requires_status_and_urls() {
        let response = http_response(
            200,
            json!({
                "status": "IN_QUEUE",
                "request_id": "req1",
                "status_url": "https://queue.fal.run/fal-ai/flux/requests/req1/status",
                "response_url": "https://queue.fal.run/fal-ai/flux/requests/req1",
                "cancel_url": "https://queue.fal.run/fal-ai/flux/requests/req1/cancel",
                "queue_position": 0
            }),
        );
        let state = queue_status_from_submit(&response).expect("state");
        assert_eq!(state.status, "IN_QUEUE");
        assert_eq!(state.request_id, "req1");
        assert_eq!(
            state.status_url.as_deref(),
            Some("https://queue.fal.run/fal-ai/flux/requests/req1/status")
        );
        assert_eq!(
            state.response_url.as_deref(),
            Some("https://queue.fal.run/fal-ai/flux/requests/req1")
        );

        let missing_status_url = http_response(
            200,
            json!({
                "status": "IN_QUEUE",
                "request_id": "req1",
                "response_url": "https://queue.fal.run/fal-ai/flux/requests/req1"
            }),
        );
        assert_eq!(
            queue_status_from_submit(&missing_status_url)
                .expect_err("no status_url")
                .code,
            "upstream_error"
        );

        let missing_response_url = http_response(
            200,
            json!({"status": "IN_QUEUE", "request_id": "req1", "status_url": "https://x/s"}),
        );
        assert_eq!(
            queue_status_from_submit(&missing_response_url)
                .expect_err("no response_url")
                .code,
            "upstream_error"
        );

        let missing_request_id = http_response(
            200,
            json!({
                "status": "IN_QUEUE",
                "status_url": "https://x/s",
                "response_url": "https://x/r"
            }),
        );
        assert_eq!(
            queue_status_from_submit(&missing_request_id)
                .expect_err("no request_id")
                .code,
            "upstream_error"
        );

        let unauthorized = http_response(401, json!({"detail": "Invalid API key"}));
        let error = queue_status_from_submit(&unauthorized).expect_err("401");
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "Invalid API key");
    }

    #[test]
    fn classify_status_response_handles_202_completed_error_and_404() {
        let pending = http_response(202, json!({"status": "IN_PROGRESS", "request_id": "r"}));
        assert!(matches!(
            classify_status_response(&pending).expect("pending"),
            PollOutcome::Pending(_)
        ));

        let queued = http_response(200, json!({"status": "IN_QUEUE", "request_id": "r"}));
        assert!(matches!(
            classify_status_response(&queued).expect("queued"),
            PollOutcome::Pending(_)
        ));

        let completed = http_response(
            200,
            json!({
                "status": "COMPLETED",
                "request_id": "r",
                "metrics": {"inference_time": 0.4}
            }),
        );
        match classify_status_response(&completed).expect("completed") {
            PollOutcome::Completed(state) => assert_eq!(state.request_id, "r"),
            PollOutcome::Pending(_) => panic!("completed expected"),
        }

        let failed = http_response(
            200,
            json!({
                "status": "COMPLETED",
                "request_id": "r",
                "error": "runner crashed",
                "error_type": "runner_server_error"
            }),
        );
        let error = classify_status_response(&failed).expect_err("failed");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "runner_server_error");
        assert_eq!(error.message, "runner crashed");

        let failed_default = http_response(
            200,
            json!({"status": "COMPLETED", "request_id": "r", "error": "startup timed out"}),
        );
        let error = classify_status_response(&failed_default).expect_err("failed");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "generation_error");
        assert_eq!(error.message, "startup timed out");

        let odd = http_response(200, json!({"status": "WEIRD", "request_id": "r"}));
        assert_eq!(
            classify_status_response(&odd).expect_err("odd").code,
            "upstream_error"
        );

        let not_found = http_response(404, json!({"status": "NOT_FOUND"}));
        let error = classify_status_response(&not_found).expect_err("404");
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "not_found");
        assert!(error.message.contains("not found"));

        let server = http_response(
            500,
            json!({"detail": "boom", "error_type": "internal_error"}),
        );
        let error = classify_status_response(&server).expect_err("500");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "internal_error");
        assert_eq!(error.message, "boom");
    }

    #[test]
    fn result_response_returns_output_json_and_maps_errors() {
        let output = json!({
            "images": [{"url": "https://v3b.fal.media/x.jpg", "width": 512, "height": 512}],
            "seed": 1
        });
        let ok = http_response(200, output.clone());
        assert_eq!(parse_output_response(&ok).expect("output"), output);

        let not_found = http_response(404, json!({"status": "NOT_FOUND"}));
        let error = parse_output_response(&not_found).expect_err("404");
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "not_found");

        let invalid = host_api::HttpResponse {
            status: 422,
            headers: vec![],
            body:
                br#"{"detail":[{"loc":["body","prompt"],"msg":"Field required","type":"missing"}]}"#
                    .to_vec(),
        };
        let error = parse_output_response(&invalid).expect_err("422");
        assert_eq!(error.status, 422);
        assert_eq!(error.code, "missing");
        assert_eq!(error.message, "Field required");

        let bad_json = host_api::HttpResponse {
            status: 200,
            headers: vec![],
            body: b"not json".to_vec(),
        };
        assert_eq!(
            parse_output_response(&bad_json).expect_err("bad json").code,
            "upstream_error"
        );
    }

    #[test]
    fn outcome_envelope_reports_calls_and_optional_usd() {
        let outcome = Outcome {
            content: vec![json!({"type": "text", "text": "{}"})],
            is_error: false,
            usd: Some(0.003),
        };
        let out: Value =
            serde_json::from_slice(&opaque_bytes(&outcome).expect("bytes")).expect("JSON");
        assert_eq!(out["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(out["content"][0]["type"], "text");
        assert_eq!(out["is_error"], false);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert_eq!(out["usage"]["measures"]["usd"], 0.003);

        let read = Outcome {
            content: vec![json!({"type": "text", "text": "{}"})],
            is_error: false,
            usd: None,
        };
        let out: Value =
            serde_json::from_slice(&opaque_bytes(&read).expect("bytes")).expect("JSON");
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
    }

    #[test]
    fn video_get_urls_derive_from_owner_app_or_use_explicit_urls() {
        assert_eq!(
            queue_urls(
                "https://queue.fal.run/",
                "fal-ai/pixverse/v6/text-to-video",
                "req-1"
            )
            .expect("urls"),
            (
                "https://queue.fal.run/fal-ai/pixverse/requests/req-1/status".to_string(),
                "https://queue.fal.run/fal-ai/pixverse/requests/req-1".to_string()
            )
        );
        assert_eq!(
            queue_urls("https://queue.fal.run", "pixverse/v7/text-to-video", "a/b")
                .expect("urls")
                .0,
            "https://queue.fal.run/pixverse/v7/requests/a%2Fb/status"
        );
        assert_eq!(
            queue_urls("https://queue.fal.run", "fal-ai", "x")
                .expect_err("one segment")
                .code,
            "invalid_request"
        );

        let (status_url, response_url) =
            resolve_video_get_urls(&args(json!({"id": "req-1"})), "https://queue.fal.run")
                .expect("derived");
        assert_eq!(
            status_url,
            "https://queue.fal.run/fal-ai/pixverse/requests/req-1/status"
        );
        assert_eq!(
            response_url.as_deref(),
            Some("https://queue.fal.run/fal-ai/pixverse/requests/req-1")
        );

        let (status_url, response_url) =
            resolve_video_get_urls(&args(json!({"id": "r"})), "https://queue.fal.run")
                .expect("derived");
        assert!(status_url.ends_with("/status"));
        assert!(response_url.is_some());

        let (status_url, response_url) = resolve_video_get_urls(
            &args(json!({
                "id": "r",
                "endpoint_id": "ideogram/v4.6/edit",
                "status_url": null
            })),
            "https://queue.fal.run",
        )
        .expect("explicit endpoint");
        assert_eq!(
            status_url,
            "https://queue.fal.run/ideogram/v4.6/requests/r/status"
        );
        assert_eq!(
            response_url.as_deref(),
            Some("https://queue.fal.run/ideogram/v4.6/requests/r")
        );

        let (status_url, response_url) = resolve_video_get_urls(
            &args(json!({
                "id": "r",
                "status_url": "https://queue.fal.run/fal-ai/flux/requests/r/status"
            })),
            "https://queue.fal.run",
        )
        .expect("explicit status url");
        assert_eq!(
            status_url,
            "https://queue.fal.run/fal-ai/flux/requests/r/status"
        );
        assert_eq!(
            response_url.as_deref(),
            Some("https://queue.fal.run/fal-ai/flux/requests/r")
        );

        let (_, response_url) = resolve_video_get_urls(
            &args(json!({
                "id": "r",
                "status_url": "https://queue.fal.run/fal-ai/flux/requests/r/status",
                "response_url": "https://queue.fal.run/fal-ai/flux/requests/r/out"
            })),
            "https://queue.fal.run",
        )
        .expect("explicit response url");
        assert_eq!(
            response_url.as_deref(),
            Some("https://queue.fal.run/fal-ai/flux/requests/r/out")
        );

        assert_eq!(
            resolve_video_get_urls(&args(json!({})), "https://queue.fal.run")
                .expect_err("missing id")
                .code,
            "invalid_request"
        );
        assert_eq!(
            resolve_video_get_urls(
                &args(json!({"id": "r", "status_url": "  "})),
                "https://queue.fal.run"
            )
            .expect_err("blank status_url")
            .code,
            "invalid_request"
        );
    }

    #[test]
    fn response_url_falls_back_to_the_submitted_url_and_handles_query_status_urls() {
        let completed = QueueState {
            status: "COMPLETED".to_string(),
            request_id: "r".to_string(),
            status_url: Some("https://queue.fal.run/fal-ai/flux/requests/r/status".to_string()),
            response_url: None,
            raw: json!({"status": "COMPLETED", "request_id": "r"}),
        };
        let url = response_url_or(
            completed.response_url.clone(),
            Some("https://queue.fal.run/fal-ai/flux/requests/r".to_string()),
        )
        .expect("fallback");
        assert_eq!(url, "https://queue.fal.run/fal-ai/flux/requests/r");
        assert_eq!(
            response_url_or(None, None).expect_err("missing").code,
            "upstream_error"
        );
        assert_eq!(
            response_url_or(
                completed.response_url,
                Some("https://queue.fal.run/x".to_string())
            )
            .expect("submitted fallback"),
            "https://queue.fal.run/x"
        );

        assert_eq!(
            response_url_from_status("https://queue.fal.run/fal-ai/flux/requests/r/status?logs=1"),
            Some("https://queue.fal.run/fal-ai/flux/requests/r".to_string())
        );
        assert_eq!(
            response_url_from_status("https://queue.fal.run/fal-ai/flux/requests/r/status/#frag"),
            Some("https://queue.fal.run/fal-ai/flux/requests/r".to_string())
        );
        assert_eq!(
            response_url_from_status("https://queue.fal.run/fal-ai/flux/requests/r"),
            None
        );
    }

    #[test]
    fn backoff_and_timeout_error() {
        assert_eq!(next_delay(1000, 2000), 1500);
        assert_eq!(next_delay(1500, 2000), 2000);
        assert_eq!(next_delay(2000, 2000), 2000);
        assert_eq!(next_delay(5000, 5000), 5000);
        let error = timeout_error(
            "req-1",
            "https://queue.fal.run/fal-ai/flux/requests/req-1/status",
        );
        assert_eq!(error.status, 504);
        assert_eq!(error.code, "timeout");
        assert!(error.message.contains("req-1"));
        assert!(error.message.contains("240000"));
    }

    fn invocation(entry: Option<&str>, payload: &[u8]) -> Invocation {
        Invocation {
            surface: Surface::Media,
            model: None,
            entry: entry.map(str::to_string),
            payload: payload.to_vec(),
            inbound: None,
        }
    }

    #[test]
    fn opaque_call_parses_arguments_and_rejects_unknown_entries() {
        let (parsed, entry) = opaque_call(&invocation(
            Some("image_generate"),
            br#"{"schema":"atomic-router.opaque.request/v1","arguments":{"prompt":"x"}}"#,
        ))
        .expect("parses");
        assert_eq!(entry, "image_generate");
        assert_eq!(parsed["prompt"], "x");

        assert_eq!(
            opaque_call(&invocation(
                Some("nope"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":{}}"#
            ))
            .expect_err("unknown")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                Some("image_generate"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":[]}"#
            ))
            .expect_err("bad args")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                None,
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":{}}"#
            ))
            .expect_err("no entry")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                Some("image_generate"),
                br#"{"schema":"wrong","arguments":{}}"#
            ))
            .expect_err("bad schema")
            .code,
            "invalid_request"
        );
    }
}
