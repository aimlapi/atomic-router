//! Opaque `tool` / `media` entries (D66, D90, D121).
//!
//! Nine entries: `image_generate`, `image_edit`, `video_generate`, `video_get`,
//! `audio_generate`, `ocr`, `mesh_generate` (surface `media`) and `tools_search`,
//! `tools_run` (surface `tool`, `tools.aimlapi.com`). Each maps
//! `atomic-router.opaque.request/v1` `arguments` to the aimlapi wire, polls async jobs
//! within a bounded budget, and answers `atomic-router.opaque.response/v1` with JSON
//! text content (+ `image` blocks where a base64 image is present), `measures.calls = 1`
//! and `measures.usd` when upstream reports a cost. `video_get` is a free read: it reports
//! `measures.calls = 1` only (its body echoes the generation's `usd_spent`; D122).

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use serde_json::{Map, Value, json};

use crate::catalog::{EntryMeta, MediaFlow, entry_meta, is_3d_model};
use crate::{
    CallResult, Invocation, ProviderError, base64_decode, header_value, http_get_json,
    http_post_json_accept, job_error_message, json_bytes, json_error, parse_envelope,
    parse_json_body, percent_encode, provider_error, sleep_ms, upstream_http_error,
};

const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";

/// The host surface default media deadline ([timeouts] media_ms 300 s) and the safety
/// margin subtracted from an entry's effective deadline for the poll budget (D295).
const DEFAULT_MEDIA_DEADLINE_MS: u64 = 300_000;
const POLL_MARGIN_MS: u64 = 15_000;
const MEDIA_POLL_START_MS: u64 = 2_000;
const MEDIA_POLL_MAX_MS: u64 = 10_000;
/// Tool runs keep the `tools_run` 55 s poll window inside `tool_run_ms` 60 s (D296).
const TOOL_POLL_BUDGET_MS: u64 = 55_000;
const TOOL_POLL_START_MS: u64 = 1_000;
const TOOL_POLL_MAX_MS: u64 = 10_000;
/// Multipart boundary for data-URI image-editing inputs (D295).
const MULTIPART_BOUNDARY: &str = "----atomicrouteraimlapiBoundary7f3c9a2d";

const ENTRY_NAMES: &[&str] = &[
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

#[derive(Debug)]
struct Outcome {
    content: Vec<Value>,
    is_error: bool,
    usd: Option<f64>,
}

#[derive(Debug)]
enum JobStep {
    Done,
    Pending(String),
    Failed(ProviderError),
}

pub(super) async fn opaque(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
    tools_base_url: &str,
) -> Result<CallResult, ProviderError> {
    let (args, entry) = opaque_call(call)?;
    let outcome = match entry.as_str() {
        "image_generate" => image_generate(&args, None, api_key, base_url)?,
        "image_edit" => image_edit(&args, None, api_key, base_url)?,
        "video_generate" => video_generate(&args, None, None, api_key, base_url).await?,
        "video_get" => video_get(&args, api_key, base_url)?,
        "audio_generate" => audio_generate(&args, None, None, api_key, base_url).await?,
        "ocr" => ocr(&args, None, api_key, base_url)?,
        "mesh_generate" => mesh_generate(&args, None, api_key, base_url)?,
        "tools_search" => tools_search(&args, api_key, tools_base_url)?,
        "tools_run" => tools_run(&args, api_key, tools_base_url, None, None).await?,
        other if other.starts_with(crate::catalog::TOOL_ENTRY_PREFIX) => {
            let meta = entry_meta(other).ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("unknown aimlapi_tools entry `{other}`"),
                )
            })?;
            let tool_id = meta.tool_id.as_deref().ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("aimlapi_tools entry `{other}` has no tool id"),
                )
            })?;
            tools_run(&args, api_key, tools_base_url, Some(tool_id), Some(&meta)).await?
        }
        other if other.starts_with("aimlapi_") => {
            let meta = entry_meta(other).ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("unknown aimlapi media entry `{other}`"),
                )
            })?;
            let flow = meta.flow.ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("aimlapi entry `{other}` has no media flow"),
                )
            })?;
            let model_id = meta.model_id.as_deref().ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("aimlapi entry `{other}` has no pinned model id"),
                )
            })?;
            media_flow_outcome(flow, model_id, meta.timeout_ms, &args, api_key, base_url).await?
        }
        other => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("unknown opaque entry `{other}`"),
            ));
        }
    };
    Ok(CallResult::Complete(opaque_bytes(&outcome)?))
}

async fn media_flow_outcome(
    flow: MediaFlow,
    model_id: &str,
    timeout_ms: Option<u64>,
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    match flow {
        MediaFlow::ImageGenerate if is_3d_model(model_id) => {
            mesh_generate(args, Some(model_id), api_key, base_url)
        }
        MediaFlow::ImageGenerate => image_generate(args, Some(model_id), api_key, base_url),
        MediaFlow::ImageEdit => image_edit(args, Some(model_id), api_key, base_url),
        MediaFlow::VideoGenerate => {
            video_generate(args, Some(model_id), timeout_ms, api_key, base_url).await
        }
        MediaFlow::AudioGenerate => {
            audio_generate(args, Some(model_id), timeout_ms, api_key, base_url).await
        }
        MediaFlow::AudioPreprocess => audio_preprocess(args, model_id, api_key, base_url),
        MediaFlow::Ocr => ocr(args, Some(model_id), api_key, base_url),
        MediaFlow::VideoMask => video_mask(args, model_id, api_key, base_url),
    }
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
    if !ENTRY_NAMES.contains(&entry) && !entry.starts_with("aimlapi_") {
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

fn image_block_from_base64(raw: &str, default_mime: &str) -> Value {
    let (data, mime) = match raw.strip_prefix("data:") {
        Some(rest) => match rest.split_once(',') {
            Some((meta, data)) => {
                let mime = meta.split(';').next().unwrap_or("").trim();
                (
                    data.to_string(),
                    if mime.is_empty() {
                        default_mime.to_string()
                    } else {
                        mime.to_string()
                    },
                )
            }
            None => (raw.to_string(), default_mime.to_string()),
        },
        None => (raw.to_string(), default_mime.to_string()),
    };
    json!({"type": "image", "data": data, "mimeType": mime})
}

/// Upstream-reported cost: `meta.usage.usd_spent` (media/decision responses) or
/// `cost.actual_usd` (Agent Tools run view).
fn usd_of(value: &Value) -> Option<f64> {
    value
        .pointer("/meta/usage/usd_spent")
        .or_else(|| value.pointer("/meta/usage/usd"))
        .or_else(|| value.pointer("/cost/actual_usd"))
        .or_else(|| value.pointer("/usage/usd_spent"))
        .and_then(Value::as_f64)
        .filter(|usd| usd.is_finite() && *usd >= 0.0)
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

fn default_model(args: &Map<String, Value>, default: &str) -> Result<String, ProviderError> {
    match args.get("model") {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(model)) if !model.is_empty() => Ok(model.clone()),
        Some(Value::String(_)) => Err(provider_error(
            400,
            "invalid_request",
            "`model` must not be empty",
        )),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            "`model` must be a string",
        )),
    }
}

fn args_with_model(args: &Map<String, Value>, model: &str) -> Value {
    let mut body = args.clone();
    body.retain(|_, value| !value.is_null());
    body.insert("model".to_string(), json!(model));
    Value::Object(body)
}

/// API root without the `/v1` OpenAI-compatible base suffix: the `/v2/...` endpoints
/// live at the root (`https://api.aimlapi.com/v2/video/generations`), not under `/v1`.
fn api_root(base_url: &str) -> &str {
    base_url.strip_suffix("/v1").unwrap_or(base_url)
}

fn check_status(response: &host_api::HttpResponse) -> Result<(), ProviderError> {
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(upstream_http_error(response.status, &response.body))
    }
}

// ---------------------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------------------

fn image_generate_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<Value, ProviderError> {
    let model = match model_override {
        Some(model) => model.to_string(),
        None => {
            required_string(args, "prompt", "image_generate")?;
            default_model(args, "flux/schnell")?
        }
    };
    Ok(args_with_model(args, &model))
}

#[cfg(test)]
fn image_generate_request(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    image_generate_request_with(args, None)
}

fn image_generate(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = image_generate_request_with(args, model_override)?;
    let response = http_post_json_accept(
        &format!("{base_url}/images/generations"),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    image_outcome(&response.body)
}

fn normalize_image_field(value: Option<&Value>) -> Result<Vec<String>, ProviderError> {
    match value {
        Some(Value::String(url)) if !url.is_empty() => Ok(vec![url.clone()]),
        Some(Value::Array(items))
            if !items.is_empty()
                && items
                    .iter()
                    .all(|item| item.as_str().is_some_and(|text| !text.is_empty())) =>
        {
            Ok(items
                .iter()
                .map(|item| item.as_str().unwrap_or_default().to_string())
                .collect())
        }
        _ => Err(provider_error(
            400,
            "invalid_request",
            "image_edit requires `image` as a URL/data-URI string or non-empty array of strings",
        )),
    }
}

fn image_edit_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<Value, ProviderError> {
    if model_override.is_none() {
        required_string(args, "prompt", "image_edit")?;
    }
    let model = match model_override {
        Some(model) => model.to_string(),
        None => default_model(args, "x-ai/grok-imagine-image")?,
    };
    let image = normalize_image_field(args.get("image"))?;
    let mut body = args.clone();
    body.retain(|_, value| !value.is_null());
    body.insert("model".to_string(), json!(model));
    body.insert("image".to_string(), json!(image));
    Ok(Value::Object(body))
}

#[cfg(test)]
fn image_edit_request(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    image_edit_request_with(args, None)
}

fn file_fields(
    args: &Map<String, Value>,
) -> Result<Vec<(&'static str, Vec<String>)>, ProviderError> {
    let mut fields = Vec::new();
    for key in ["image", "mask", "markup"] {
        match args.get(key).filter(|value| !value.is_null()) {
            None => {}
            Some(value) if key == "image" => {
                fields.push(("image", normalize_image_field(Some(value))?))
            }
            Some(Value::String(text)) if !text.is_empty() => fields.push((key, vec![text.clone()])),
            Some(_) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("image_edit `{key}` must be a URL/data-URI string"),
                ));
            }
        }
    }
    Ok(fields)
}

fn decode_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim();
    if !parts.any(|part| part.eq_ignore_ascii_case("base64")) {
        return None;
    }
    let bytes = base64_decode(data)?;
    let mime = if mime.is_empty() {
        "application/octet-stream".to_string()
    } else {
        mime.to_string()
    };
    Some((mime, bytes))
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "bin",
    }
}

fn push_text_part(body: &mut Vec<u8>, name: &str, value: &Value) {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    };
    body.extend_from_slice(format!("--{MULTIPART_BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(text.as_bytes());
    body.extend_from_slice(b"\r\n");
}

fn push_file_part(body: &mut Vec<u8>, name: &str, index: usize, mime: &str, bytes: &[u8]) {
    let filename = format!("{name}-{index}.{}", extension_for_mime(mime));
    body.extend_from_slice(format!("--{MULTIPART_BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {mime}\r\n\r\n").as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
}

/// Builds the multipart `/v1/images/edits` body for data-URI inputs (D295): data URIs
/// become file parts (`image`/`mask`/`markup`), other fields are text parts.
fn image_edit_multipart_body(
    args: &Map<String, Value>,
    model: &str,
    fields: &[(&str, Vec<String>)],
) -> Result<Vec<u8>, ProviderError> {
    let mut body: Vec<u8> = Vec::new();
    let mut inserted_model = false;
    for (key, value) in args {
        if value.is_null() || matches!(key.as_str(), "image" | "mask" | "markup") {
            continue;
        }
        if key == "model" {
            inserted_model = true;
        }
        push_text_part(&mut body, key, value);
    }
    if !inserted_model {
        push_text_part(&mut body, "model", &json!(model));
    }
    for (name, values) in fields {
        for (index, uri) in values.iter().enumerate() {
            let (mime, bytes) = decode_data_uri(uri).ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!(
                        "image_edit `{name}` data URI must be base64 encoded (`data:<mime>;base64,...`)"
                    ),
                )
            })?;
            push_file_part(&mut body, name, index, &mime, &bytes);
        }
    }
    body.extend_from_slice(format!("--{MULTIPART_BOUNDARY}--\r\n").as_bytes());
    Ok(body)
}

fn image_edit(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let model = match model_override {
        Some(model) => model.to_string(),
        None => default_model(args, "x-ai/grok-imagine-image")?,
    };
    let fields = file_fields(args)?;
    let has_data = fields
        .iter()
        .any(|(_, values)| values.iter().any(|value| value.starts_with("data:")));
    if has_data {
        let all_data = fields
            .iter()
            .all(|(_, values)| values.iter().all(|value| decode_data_uri(value).is_some()));
        if !all_data {
            return Err(provider_error(
                400,
                "invalid_request",
                "image_edit cannot mix data-URI and http(s) URL image inputs in one call; use the generic `image_edit` entry",
            ));
        }
        let body = image_edit_multipart_body(args, &model, &fields)?;
        let content_type = format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}");
        let response = crate::http_request(
            "POST",
            &format!("{base_url}/images/edits"),
            api_key,
            "application/json",
            Some(&content_type),
            Some(&body),
        )?;
        check_status(&response)?;
        return image_outcome(&response.body);
    }
    let body = image_edit_request_with(args, Some(&model))?;
    let response = http_post_json_accept(
        &format!("{base_url}/images/edits"),
        api_key,
        "application/json",
        &body,
    )?;
    if !(200..300).contains(&response.status) {
        let error = upstream_http_error(response.status, &response.body);
        return Err(map_image_edit_json_error(response.status, error, &model));
    }
    image_outcome(&response.body)
}

/// A 4xx JSON-passthrough refusal from an editing model points the caller at the generic
/// `image_edit` entry (D295).
fn map_image_edit_json_error(status: u16, error: ProviderError, model: &str) -> ProviderError {
    if (400..500).contains(&status) && !matches!(status, 401 | 402 | 404 | 429) {
        provider_error(
            400,
            "invalid_request",
            format!(
                "image_edit model `{model}` rejected the JSON URL image inputs (HTTP {status}: {}); use the generic `image_edit` entry or data-URI inputs",
                error.message
            ),
        )
    } else {
        error
    }
}

fn image_outcome(body: &[u8]) -> Result<Outcome, ProviderError> {
    let value = parse_json_body(body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "image response has no data"))?;
    let mut content = vec![text_block(&value)];
    for item in data {
        if let Some(encoded) = item
            .get("b64_json")
            .and_then(Value::as_str)
            .filter(|encoded| !encoded.is_empty())
        {
            content.push(image_block_from_base64(encoded, "image/png"));
        }
    }
    Ok(Outcome {
        content,
        is_error: false,
        usd: usd_of(&value),
    })
}

// ---------------------------------------------------------------------------------------
// 3D mesh generation (D278)
// ---------------------------------------------------------------------------------------

const MESH_DEFAULT_MODEL: &str = "meshy/meshy-6-image-to-3d";

fn has_text(args: &Map<String, Value>, key: &str) -> bool {
    args.get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

fn mesh_generate_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<(String, Value), ProviderError> {
    let model = match model_override {
        Some(model) => model.to_string(),
        None => default_model(args, MESH_DEFAULT_MODEL)?,
    };
    if !(has_text(args, "prompt")
        || has_text(args, "image_url")
        || has_text(args, "front_image_url"))
    {
        return Err(provider_error(
            400,
            "invalid_request",
            "mesh_generate requires one of `prompt`, `image_url` or `front_image_url`",
        ));
    }
    if let Some(format) = args.get("output_format").filter(|value| !value.is_null())
        && format.as_str() != Some("glb")
    {
        return Err(provider_error(
            400,
            "invalid_request",
            "mesh_generate supports only output_format \"glb\"",
        ));
    }
    let mut body = args.clone();
    body.retain(|_, value| !value.is_null());
    body.insert("model".to_string(), json!(model));
    if let Some(face_count) = body.remove("face_count")
        && !body.contains_key("target_polycount")
    {
        body.insert("target_polycount".to_string(), face_count);
    }
    if model == "magic/image-to-3d"
        && let Some(image_url) = body.remove("image_url")
        && !body.contains_key("front_image_url")
    {
        body.insert("front_image_url".to_string(), image_url);
    }
    Ok((model, Value::Object(body)))
}

#[cfg(test)]
fn mesh_generate_request(args: &Map<String, Value>) -> Result<(String, Value), ProviderError> {
    mesh_generate_request_with(args, None)
}

/// The GLB URL of a mesh response: `model_glb.url` → `model_urls.glb.url` →
/// `model_mesh.url` → `data[0].url`.
fn mesh_glb_url(value: &Value) -> Option<&str> {
    value
        .pointer("/model_glb/url")
        .or_else(|| value.pointer("/model_urls/glb/url"))
        .or_else(|| value.pointer("/model_mesh/url"))
        .or_else(|| value.pointer("/data/0/url"))
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
}

/// Static per-model fallback when upstream reports only `credits_used` (D278).
fn mesh_static_usd(model: &str) -> Option<f64> {
    if model.starts_with("meshy/") {
        Some(0.80)
    } else if model == "magic/image-to-3d" {
        Some(0.50)
    } else {
        None
    }
}

fn mesh_outcome(body: &[u8], model: &str) -> Result<Outcome, ProviderError> {
    let value = parse_json_body(body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    let glb = mesh_glb_url(&value);
    let mut content = vec![text_block(&value)];
    if let Some(url) = glb {
        content.push(json!({
            "type": "resource",
            "resource": {"uri": url, "mimeType": "model/gltf-binary"}
        }));
    }
    Ok(Outcome {
        content,
        is_error: false,
        usd: usd_of(&value).or_else(|| mesh_static_usd(model)),
    })
}

fn mesh_generate(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let (model, body) = mesh_generate_request_with(args, model_override)?;
    let response = http_post_json_accept(
        &format!("{base_url}/images/generations"),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    mesh_outcome(&response.body, &model)
}

// ---------------------------------------------------------------------------------------
// Video and audio generation (submit + poll)
// ---------------------------------------------------------------------------------------

fn video_generate_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<Value, ProviderError> {
    let model = match model_override {
        Some(model) => model.to_string(),
        None => {
            required_string(args, "prompt", "video_generate")?;
            default_model(args, "minimax/h3-lite")?
        }
    };
    Ok(args_with_model(args, &model))
}

#[cfg(test)]
fn video_generate_request(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    video_generate_request_with(args, None)
}

fn audio_generate_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<Value, ProviderError> {
    let model = match model_override {
        Some(model) => model.to_string(),
        None => {
            required_string(args, "prompt", "audio_generate")?;
            default_model(args, "stable-audio")?
        }
    };
    Ok(args_with_model(args, &model))
}

#[cfg(test)]
fn audio_generate_request(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    audio_generate_request_with(args, None)
}

/// Poll budget from the entry's effective deadline minus the 15 s safety margin (D295);
/// an explicit `timeout_ms: 0` means no deadline.
fn poll_budget_ms(timeout_ms: Option<u64>) -> u64 {
    match timeout_ms {
        Some(0) => u64::MAX,
        Some(ms) => ms.saturating_sub(POLL_MARGIN_MS),
        None => DEFAULT_MEDIA_DEADLINE_MS.saturating_sub(POLL_MARGIN_MS),
    }
}

/// Classifies a video/audio job body: `completed`, `error`/`failed` (→ 502
/// `generation_error`), else pending with its job id.
fn job_step(value: &Value) -> Result<JobStep, ProviderError> {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    match status {
        "completed" => Ok(JobStep::Done),
        "error" | "failed" => Ok(JobStep::Failed(provider_error(
            502,
            "generation_error",
            job_error_message(value, "generation failed"),
        ))),
        "" if value.get("error").is_some_and(|error| !error.is_null()) => {
            let (code, message) = crate::extract_error(value);
            Ok(JobStep::Failed(ProviderError {
                status: 502,
                code,
                message,
            }))
        }
        _ => {
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    provider_error(502, "upstream_error", "generation response has no id")
                })?;
            Ok(JobStep::Pending(id.to_string()))
        }
    }
}

fn done_outcome(value: &Value) -> Outcome {
    Outcome {
        content: vec![text_block(value)],
        is_error: false,
        usd: usd_of(value),
    }
}

/// A read-only outcome: `video_get` echoes the generation's `meta.usage.usd_spent` in its
/// body, but a read is free — the generation was charged once by `video_generate` (D122).
fn read_outcome(value: &Value) -> Outcome {
    Outcome {
        content: vec![text_block(value)],
        is_error: false,
        usd: None,
    }
}

/// The 504 message carries the job id (and the resume entry) so a timed-out video/audio
/// job can be read back without paying again (D295).
fn poll_timeout_error(
    label: &str,
    id: &str,
    budget_ms: u64,
    resume: Option<&str>,
) -> ProviderError {
    let message = match resume {
        Some(resume) => format!(
            "{label} `{id}` did not finish within {budget_ms} ms (job id `{id}`); resume with {resume} id={id}"
        ),
        None => format!("{label} `{id}` did not finish within {budget_ms} ms (job id `{id}`)"),
    };
    provider_error(504, "upstream_timeout", message)
}

async fn poll_job(
    api_key: &str,
    started: u64,
    budget_ms: u64,
    id: &str,
    label: &str,
    resume: Option<&str>,
    url_for: impl Fn(&str) -> String,
) -> Result<Value, ProviderError> {
    let mut delay = MEDIA_POLL_START_MS;
    loop {
        if host_api::now_ms().saturating_sub(started) >= budget_ms {
            return Err(poll_timeout_error(label, id, budget_ms, resume));
        }
        sleep_ms(delay).await;
        let response = http_get_json(&url_for(id), api_key)?;
        check_status(&response)?;
        let value = parse_json_body(&response.body)?;
        match job_step(&value)? {
            JobStep::Done => return Ok(value),
            JobStep::Pending(_) => {
                delay = (delay * 3 / 2).min(MEDIA_POLL_MAX_MS);
            }
            JobStep::Failed(error) => return Err(error),
        }
    }
}

async fn video_generate(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    timeout_ms: Option<u64>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = video_generate_request_with(args, model_override)?;
    let root = api_root(base_url);
    let started = host_api::now_ms();
    let response = http_post_json_accept(
        &format!("{root}/v2/video/generations"),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    let value = parse_json_body(&response.body)?;
    match job_step(&value)? {
        JobStep::Done => Ok(done_outcome(&value)),
        JobStep::Failed(error) => Err(error),
        JobStep::Pending(id) => {
            let done = poll_job(
                api_key,
                started,
                poll_budget_ms(timeout_ms),
                &id,
                "video generation",
                Some("video_get"),
                |id| format!("{root}/v2/video/generations?id={}", percent_encode(id)),
            )
            .await?;
            Ok(done_outcome(&done))
        }
    }
}

fn video_get(
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let id = required_string(args, "id", "video_get")?;
    let response = http_get_json(
        &format!(
            "{}/v2/video/generations?id={}",
            api_root(base_url),
            percent_encode(id)
        ),
        api_key,
    )?;
    check_status(&response)?;
    let value = parse_json_body(&response.body)?;
    match job_step(&value)? {
        JobStep::Failed(error) => Err(error),
        JobStep::Done | JobStep::Pending(_) => Ok(read_outcome(&value)),
    }
}

async fn audio_generate(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    timeout_ms: Option<u64>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = audio_generate_request_with(args, model_override)?;
    let root = api_root(base_url);
    let started = host_api::now_ms();
    let response = http_post_json_accept(
        &format!("{root}/v2/generate/audio"),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    let value = parse_json_body(&response.body)?;
    match job_step(&value)? {
        JobStep::Done => Ok(done_outcome(&value)),
        JobStep::Failed(error) => Err(error),
        JobStep::Pending(id) => {
            let done = poll_job(
                api_key,
                started,
                poll_budget_ms(timeout_ms),
                &id,
                "audio generation",
                None,
                |id| format!("{root}/v2/generate/audio?id={}", percent_encode(id)),
            )
            .await?;
            Ok(done_outcome(&done))
        }
    }
}

fn sync_json_outcome(body: &[u8], allow_usd: bool) -> Result<Outcome, ProviderError> {
    let value = parse_json_body(body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    Ok(Outcome {
        content: vec![text_block(&value)],
        is_error: false,
        usd: if allow_usd { usd_of(&value) } else { None },
    })
}

fn audio_preprocess(
    args: &Map<String, Value>,
    model: &str,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = args_with_model(args, model);
    let response = http_post_json_accept(
        &format!("{}/v2/generate/audio/preprocess", api_root(base_url)),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    sync_json_outcome(&response.body, false)
}

fn video_mask(
    args: &Map<String, Value>,
    model: &str,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = args_with_model(args, model);
    let response = http_post_json_accept(
        &format!("{}/v2/video/masks", api_root(base_url)),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    sync_json_outcome(&response.body, false)
}

// ---------------------------------------------------------------------------------------
// OCR
// ---------------------------------------------------------------------------------------

fn ocr_request_with(
    args: &Map<String, Value>,
    model_override: Option<&str>,
) -> Result<Value, ProviderError> {
    let document = match args.get("document") {
        Some(Value::String(url)) if !url.is_empty() => {
            json!({"type": "document_url", "document_url": url})
        }
        Some(Value::Object(object)) => {
            let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
            let url = match kind {
                "document_url" => object.get("document_url").and_then(Value::as_str),
                "image_url" => object.get("image_url").and_then(Value::as_str),
                _ => None,
            };
            if url.filter(|url| !url.is_empty()).is_none() {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "ocr document must be a URL string or {type: document_url|image_url, document_url?|image_url?}",
                ));
            }
            Value::Object(object.clone())
        }
        _ => {
            return Err(provider_error(
                400,
                "invalid_request",
                "ocr requires `document`",
            ));
        }
    };
    let model = match model_override {
        Some(model) => model.to_string(),
        None => default_model(args, "mistral/mistral-ocr-2512")?,
    };
    let mut body = args.clone();
    body.retain(|_, value| !value.is_null());
    body.insert("model".to_string(), json!(model));
    body.insert("document".to_string(), document);
    Ok(Value::Object(body))
}

#[cfg(test)]
fn ocr_request(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    ocr_request_with(args, None)
}

fn ocr_outcome(body: &[u8]) -> Result<Outcome, ProviderError> {
    let value = parse_json_body(body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    let pages = value
        .get("pages")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "ocr response has no pages"))?;
    let mut content = vec![text_block(&value)];
    for page in pages {
        for image in page
            .get("images")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(encoded) = image
                .get("image_base64")
                .and_then(Value::as_str)
                .filter(|encoded| !encoded.is_empty())
            {
                content.push(image_block_from_base64(encoded, "image/png"));
            }
        }
    }
    Ok(Outcome {
        content,
        is_error: false,
        usd: usd_of(&value),
    })
}

fn ocr(
    args: &Map<String, Value>,
    model_override: Option<&str>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let body = ocr_request_with(args, model_override)?;
    let response = http_post_json_accept(
        &format!("{base_url}/ocr"),
        api_key,
        "application/json",
        &body,
    )?;
    check_status(&response)?;
    ocr_outcome(&response.body)
}

// ---------------------------------------------------------------------------------------
// Agent Tools (tools.aimlapi.com)
// ---------------------------------------------------------------------------------------

struct HttpCall {
    method: &'static str,
    url: String,
    body: Option<Value>,
}

fn tools_search_call(
    args: &Map<String, Value>,
    tools_base_url: &str,
) -> Result<HttpCall, ProviderError> {
    match args
        .get("query")
        .and_then(Value::as_str)
        .filter(|query| !query.trim().is_empty())
    {
        Some(query) => {
            let mut body = Map::new();
            body.insert("query".to_string(), json!(query));
            if let Some(limit) = args.get("limit").filter(|limit| !limit.is_null()) {
                body.insert("limit".to_string(), limit.clone());
            }
            Ok(HttpCall {
                method: "POST",
                url: format!("{tools_base_url}/v1/tools/search"),
                body: Some(Value::Object(body)),
            })
        }
        None => {
            let mut url = format!("{tools_base_url}/v1/tools");
            if let Some(provider) = args
                .get("provider")
                .and_then(Value::as_str)
                .filter(|provider| !provider.is_empty())
            {
                url.push_str(&format!("?provider={}", percent_encode(provider)));
            }
            Ok(HttpCall {
                method: "GET",
                url,
                body: None,
            })
        }
    }
}

fn tools_search(
    args: &Map<String, Value>,
    api_key: &str,
    tools_base_url: &str,
) -> Result<Outcome, ProviderError> {
    let call = tools_search_call(args, tools_base_url)?;
    let response = match call.method {
        "POST" => {
            let body = call.body.unwrap_or(Value::Null);
            http_post_json_accept(&call.url, api_key, "application/json", &body)?
        }
        _ => http_get_json(&call.url, api_key)?,
    };
    check_status(&response)?;
    let value = parse_json_body(&response.body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    Ok(Outcome {
        content: vec![text_block(&value)],
        is_error: false,
        usd: None,
    })
}

fn tools_run_body(
    args: &Map<String, Value>,
    tool_override: Option<&str>,
) -> Result<Value, ProviderError> {
    let mut body = args.clone();
    body.retain(|_, value| !value.is_null());
    match tool_override {
        Some(tool) => {
            body.insert("tool".to_string(), json!(tool));
        }
        None => {
            required_string(args, "tool", "tools_run")?;
        }
    }
    match body.get("input") {
        None => {
            body.insert("input".to_string(), json!({}));
        }
        Some(Value::Object(_)) => {}
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                "tools_run `input` must be a JSON object",
            ));
        }
    }
    Ok(Value::Object(body))
}

fn run_outcome(value: &Value) -> Outcome {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    let is_error = matches!(status, "failed" | "timed_out" | "stopped")
        || value
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    Outcome {
        content: vec![text_block(value)],
        is_error,
        usd: usd_of(value),
    }
}

fn is_run_terminal(value: &Value) -> bool {
    matches!(
        value.get("status").and_then(Value::as_str),
        Some("completed" | "failed" | "stopped" | "timed_out")
    )
}

fn retry_after_ms(header: Option<&str>) -> u64 {
    header
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| seconds.clamp(1, 5) * 1000)
        .unwrap_or(TOOL_POLL_START_MS)
}

fn is_runtime_control(key: &str) -> bool {
    matches!(
        key,
        "max_cost_usd" | "idempotency_key" | "wait_ms" | "store_output" | "prefer"
    )
}

/// Splits per-tool entry arguments into the Agent Tools request body `{tool, input, …}`
/// (D296): flattened entries move the tool's own properties into `input` and keep the
/// runtime controls top-level; collision entries use the nested `{input: {...}}` envelope.
/// Tools that `require_max_cost` default `max_cost_usd` to 0.25 when omitted.
fn tool_entry_body(
    args: &Map<String, Value>,
    tool_id: &str,
    meta: &EntryMeta,
) -> Result<Value, ProviderError> {
    let mut body = Map::new();
    body.insert("tool".to_string(), json!(tool_id));
    if meta.nested {
        let input = match args.get("input") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(object)) => Value::Object(object.clone()),
            Some(_) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "nested tool entry `input` must be a JSON object",
                ));
            }
        };
        body.insert("input".to_string(), input);
        for (key, value) in args {
            if value.is_null() || key == "input" {
                continue;
            }
            if is_runtime_control(key) {
                body.insert(key.clone(), value.clone());
            }
        }
    } else {
        let mut input = Map::new();
        for (key, value) in args {
            if value.is_null() {
                continue;
            }
            if is_runtime_control(key) {
                body.insert(key.clone(), value.clone());
            } else {
                input.insert(key.clone(), value.clone());
            }
        }
        body.insert("input".to_string(), Value::Object(input));
    }
    if meta.requires_max_cost && !body.contains_key("max_cost_usd") {
        body.insert("max_cost_usd".to_string(), json!(0.25));
    }
    Ok(Value::Object(body))
}

async fn tools_run(
    args: &Map<String, Value>,
    api_key: &str,
    tools_base_url: &str,
    tool_override: Option<&str>,
    meta: Option<&EntryMeta>,
) -> Result<Outcome, ProviderError> {
    let (body, force_usd) = match meta {
        Some(meta) => {
            let tool_id = meta.tool_id.as_deref().or(tool_override).ok_or_else(|| {
                provider_error(400, "invalid_request", "tool entry has no tool id")
            })?;
            (tool_entry_body(args, tool_id, meta)?, true)
        }
        None => (tools_run_body(args, tool_override)?, false),
    };
    let started = host_api::now_ms();
    let response = http_post_json_accept(
        &format!("{tools_base_url}/v1/tools/run"),
        api_key,
        "application/json",
        &body,
    )?;
    if response.status == 202 {
        let value = parse_json_body(&response.body)?;
        if let Some(error) = json_error(&value) {
            return Err(error);
        }
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                provider_error(502, "upstream_error", "tool run 202 response has no id")
            })?
            .to_string();
        let mut delay = retry_after_ms(header_value(&response, "retry-after"));
        loop {
            if host_api::now_ms().saturating_sub(started) >= TOOL_POLL_BUDGET_MS {
                return Err(provider_error(
                    504,
                    "upstream_timeout",
                    format!(
                        "tool run `{id}` still pending after {TOOL_POLL_BUDGET_MS} ms (run id `{id}`); resume with tools_run id={id}"
                    ),
                ));
            }
            sleep_ms(delay).await;
            let poll = http_get_json(
                &format!("{tools_base_url}/v1/tools/runs/{}", percent_encode(&id)),
                api_key,
            )?;
            check_status(&poll)?;
            let value = parse_json_body(&poll.body)?;
            if let Some(error) = json_error(&value) {
                return Err(error);
            }
            if is_run_terminal(&value) {
                return Ok(finish_tool_outcome(&value, force_usd));
            }
            delay = (delay * 3 / 2).min(TOOL_POLL_MAX_MS);
        }
    }
    check_status(&response)?;
    let value = parse_json_body(&response.body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    Ok(finish_tool_outcome(&value, force_usd))
}

fn finish_tool_outcome(value: &Value, force_usd: bool) -> Outcome {
    let mut outcome = run_outcome(value);
    // Only a failed run reports `usd: 0.0` (upstream charged nothing); a successful run
    // without an upstream cost leaves `usd` absent so the listed `calls` rule applies (D336).
    if force_usd && outcome.usd.is_none() && outcome.is_error {
        outcome.usd = Some(0.0);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_provider_sdk::atomic_router::provider::types::{Invocation, Surface};

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    #[test]
    fn builds_media_requests_with_defaults_and_validates() {
        let body = image_generate_request(&args(json!({"prompt": "a red dot", "seed": null})))
            .expect("builds");
        assert_eq!(body["model"], "flux/schnell");
        assert_eq!(body["prompt"], "a red dot");
        assert!(body.get("seed").is_none());
        assert_eq!(
            image_generate_request(&args(json!({})))
                .expect_err("rejected")
                .code,
            "invalid_request"
        );

        let body = image_edit_request(&args(json!({"prompt": "blue", "image": "https://x/a.png"})))
            .expect("builds");
        assert_eq!(body["model"], "x-ai/grok-imagine-image");
        assert_eq!(body["image"], json!(["https://x/a.png"]));
        let body = image_edit_request(&args(json!({
            "prompt": "blue", "image": ["https://x/a.png", "https://x/b.png"], "mask": "m"
        })))
        .expect("builds");
        assert_eq!(body["image"].as_array().expect("array").len(), 2);
        assert_eq!(body["mask"], "m");
        assert_eq!(
            image_edit_request(&args(json!({"prompt": "x", "image": []})))
                .expect_err("rejected")
                .code,
            "invalid_request"
        );

        let body = video_generate_request(&args(json!({
            "prompt": "cube", "duration": 4, "resolution": "480P", "ratio": "16:9"
        })))
        .expect("builds");
        assert_eq!(body["model"], "minimax/h3-lite");
        assert_eq!(body["duration"], 4);
        assert_eq!(body["resolution"], "480P");

        let body = audio_generate_request(&args(json!({"prompt": "loop", "seconds_total": 1})))
            .expect("builds");
        assert_eq!(body["model"], "stable-audio");
        assert_eq!(body["seconds_total"], 1);

        let body = ocr_request(&args(json!({"document": "https://x/doc.pdf"}))).expect("builds");
        assert_eq!(body["model"], "mistral/mistral-ocr-2512");
        assert_eq!(
            body["document"],
            json!({"type": "document_url", "document_url": "https://x/doc.pdf"})
        );
        let body = ocr_request(&args(json!({
            "document": {"type": "image_url", "image_url": "data:image/png;base64,AA=="},
            "include_image_base64": true
        })))
        .expect("builds");
        assert_eq!(body["document"]["type"], "image_url");
        assert_eq!(body["include_image_base64"], true);
        for bad in [
            json!({}),
            json!({"document": {"type": "image_url"}}),
            json!({"document": {"type": "x"}}),
        ] {
            assert_eq!(
                ocr_request(&args(bad)).expect_err("rejected").code,
                "invalid_request"
            );
        }
    }

    #[test]
    fn image_outcome_returns_text_json_and_image_blocks() {
        let body = json!({
            "data": [
                {"url": "https://cdn/a.png", "b64_json": null},
                {"url": null, "b64_json": "QUJD"}
            ],
            "meta": {"usage": {"credits_used": 1, "usd_spent": 0.0008}}
        });
        let outcome = image_outcome(body.to_string().as_bytes()).expect("outcome");
        assert!(!outcome.is_error);
        assert_eq!(outcome.usd, Some(0.0008));
        assert_eq!(outcome.content.len(), 2);
        let text: Value =
            serde_json::from_str(outcome.content[0]["text"].as_str().expect("text")).expect("json");
        assert_eq!(text["data"][0]["url"], "https://cdn/a.png");
        assert_eq!(
            outcome.content[1],
            json!({"type": "image", "data": "QUJD", "mimeType": "image/png"})
        );

        let error =
            image_outcome(br#"{"error":{"message":"bad prompt","code":"invalid_request"}}"#)
                .expect_err("error");
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.message, "bad prompt");
        assert_eq!(
            image_outcome(br#"{"meta":{}}"#).expect_err("error").status,
            502
        );
    }

    #[test]
    fn ocr_outcome_adds_page_image_blocks_and_errors() {
        let body = json!({
            "pages": [{
                "index": 0,
                "markdown": "# hi",
                "images": [{"image_base64": "data:image/jpeg;base64,QUJD"}]
            }],
            "model": "mistral/mistral-ocr-2512",
            "usage_info": {"pages_processed": 1},
            "meta": {"usage": {"usd_spent": 0.002}}
        });
        let outcome = ocr_outcome(body.to_string().as_bytes()).expect("outcome");
        assert_eq!(outcome.usd, Some(0.002));
        assert_eq!(outcome.content.len(), 2);
        assert_eq!(outcome.content[1]["mimeType"], "image/jpeg");
        assert_eq!(outcome.content[1]["data"], "QUJD");
        assert_eq!(
            ocr_outcome(br#"{"model":"x"}"#).expect_err("error").code,
            "upstream_error"
        );
    }

    #[test]
    fn job_step_classifies_completed_pending_and_error() {
        assert!(matches!(
            job_step(&json!({"id": "v1", "status": "completed", "video": {"url": "u"}}))
                .expect("step"),
            JobStep::Done
        ));
        match job_step(&json!({"id": "v1", "status": "queued"})).expect("step") {
            JobStep::Pending(id) => assert_eq!(id, "v1"),
            _ => panic!("pending expected"),
        }
        match job_step(&json!({
            "id": "v1", "status": "error", "error": {"name": "n", "message": "boom"}
        }))
        .expect("step")
        {
            JobStep::Failed(error) => {
                assert_eq!(error.status, 502);
                assert_eq!(error.code, "generation_error");
                assert_eq!(error.message, "boom");
            }
            _ => panic!("failed expected"),
        }
        assert_eq!(
            job_step(&json!({"status": "queued"}))
                .expect_err("no id")
                .code,
            "upstream_error"
        );
        match job_step(&json!({"error": {"message": "no model", "code": "model_not_found"}}))
            .expect("step")
        {
            JobStep::Failed(error) => assert_eq!(error.code, "model_not_found"),
            _ => panic!("failed expected"),
        }
        let outcome = done_outcome(&json!({
            "id": "v1", "status": "completed", "video": {"url": "u"},
            "meta": {"usage": {"usd_spent": 0.07}}
        }));
        assert_eq!(outcome.usd, Some(0.07));
        assert_eq!(outcome.content.len(), 1);
    }

    #[test]
    fn tools_search_selects_search_or_list_call() {
        let call = tools_search_call(
            &args(json!({"query": "company filters", "limit": 2})),
            "https://tools.aimlapi.com",
        )
        .expect("call");
        assert_eq!(call.method, "POST");
        assert_eq!(call.url, "https://tools.aimlapi.com/v1/tools/search");
        assert_eq!(
            call.body.expect("body"),
            json!({"query": "company filters", "limit": 2})
        );

        let call = tools_search_call(
            &args(json!({"provider": "akta/x y"})),
            "https://tools.aimlapi.com",
        )
        .expect("call");
        assert_eq!(call.method, "GET");
        assert_eq!(
            call.url,
            "https://tools.aimlapi.com/v1/tools?provider=akta%2Fx%20y"
        );
        assert!(call.body.is_none());

        let call = tools_search_call(&args(json!({})), "https://tools.aimlapi.com").expect("call");
        assert_eq!(call.method, "GET");
        assert_eq!(call.url, "https://tools.aimlapi.com/v1/tools");
    }

    #[test]
    fn tools_run_body_and_outcome() {
        let body =
            tools_run_body(&args(json!({"tool": "akta/v1-filters-list"})), None).expect("body");
        assert_eq!(body["input"], json!({}));
        let body = tools_run_body(
            &args(json!({
                "tool": "akta/v1-filters-list", "input": {}, "wait_ms": 15000, "prefer": null
            })),
            None,
        )
        .expect("body");
        assert_eq!(body["wait_ms"], 15000);
        assert!(body.get("prefer").is_none());
        assert_eq!(
            tools_run_body(&args(json!({"input": {}})), None)
                .expect_err("rejected")
                .code,
            "invalid_request"
        );
        assert_eq!(
            tools_run_body(&args(json!({"tool": "t", "input": "x"})), None)
                .expect_err("rejected")
                .code,
            "invalid_request"
        );
        let body = tools_run_body(
            &args(json!({"tool": "wrong", "input": {"q": "x"}})),
            Some("accuweather/list-cities"),
        )
        .expect("override");
        assert_eq!(body["tool"], "accuweather/list-cities");
        assert_eq!(body["input"], json!({"q": "x"}));

        let completed = run_outcome(&json!({
            "id": "r1", "tool": "akta/v1-filters-list", "status": "completed",
            "is_error": false, "cost": {"quoted_usd": 0, "actual_usd": 0}
        }));
        assert!(!completed.is_error);
        assert_eq!(completed.usd, Some(0.0));
        assert!(is_run_terminal(&json!({"status": "completed"})));
        assert!(is_run_terminal(&json!({"status": "failed"})));
        assert!(!is_run_terminal(&json!({"status": "running"})));
        assert!(!is_run_terminal(&json!({"status": "pending_confirmation"})));
        let failed = run_outcome(&json!({"status": "failed", "is_error": false}));
        assert!(failed.is_error);
        let provider_error_flag = run_outcome(&json!({"status": "completed", "is_error": true}));
        assert!(provider_error_flag.is_error);
        // Per-tool entries: only failed runs force `usd: 0.0`; a successful run without an
        // upstream cost leaves `usd` absent so the listed `calls` rule applies (D336).
        let no_cost = finish_tool_outcome(
            &json!({"id": "r2", "status": "completed", "is_error": false}),
            true,
        );
        assert_eq!(no_cost.usd, None);
        let failed_cost = finish_tool_outcome(
            &json!({"id": "r3", "status": "failed", "is_error": true}),
            true,
        );
        assert_eq!(failed_cost.usd, Some(0.0));
        let reported = finish_tool_outcome(
            &json!({
                "id": "r4", "status": "completed", "is_error": false,
                "cost": {"actual_usd": 0.25}
            }),
            true,
        );
        assert_eq!(reported.usd, Some(0.25));
        let not_forced = finish_tool_outcome(
            &json!({"id": "r5", "status": "completed", "is_error": false}),
            false,
        );
        assert_eq!(not_forced.usd, None);
        assert_eq!(retry_after_ms(Some("3")), 3000);
        assert_eq!(retry_after_ms(Some("30")), 5000);
        assert_eq!(retry_after_ms(Some("0")), 1000);
        assert_eq!(retry_after_ms(Some("nope")), 1000);
        assert_eq!(retry_after_ms(None), 1000);
    }

    #[test]
    fn video_get_read_does_not_report_the_echoed_generation_usd() {
        let body = json!({
            "id": "DhgxSYs5A2P8wA7BZRpJZ",
            "status": "completed",
            "video": {"url": "https://files.aimlapi.com/x.mp4"},
            "meta": {"usage": {"credits_used": 140000, "usd_spent": 0.07}}
        });
        let outcome = read_outcome(&body);
        assert!(!outcome.is_error);
        assert_eq!(outcome.usd, None);
        let out: Value =
            serde_json::from_slice(&opaque_bytes(&outcome).expect("bytes")).expect("JSON");
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
        assert_eq!(out["content"][0]["type"], "text");
        let text: Value = serde_json::from_str(out["content"][0]["text"].as_str().expect("text"))
            .expect("text JSON");
        assert_eq!(text["meta"]["usage"]["usd_spent"], 0.07);
    }

    #[test]
    fn response_envelope_has_calls_and_optional_usd() {
        let outcome = Outcome {
            content: vec![json!({"type": "text", "text": "{}"})],
            is_error: false,
            usd: Some(0.0125),
        };
        let bytes = opaque_bytes(&outcome).expect("bytes");
        let out: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(out["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(out["content"][0]["type"], "text");
        assert_eq!(out["is_error"], false);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert_eq!(out["usage"]["measures"]["usd"], 0.0125);

        let free = Outcome {
            content: vec![],
            is_error: true,
            usd: None,
        };
        let out: Value =
            serde_json::from_slice(&opaque_bytes(&free).expect("bytes")).expect("JSON");
        assert_eq!(out["is_error"], true);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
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
    }

    #[test]
    fn v2_endpoints_strip_the_v1_base_suffix() {
        assert_eq!(
            api_root("https://api.aimlapi.com/v1"),
            "https://api.aimlapi.com"
        );
        assert_eq!(
            api_root("http://127.0.0.1:8080/v1"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            api_root("https://api.aimlapi.com"),
            "https://api.aimlapi.com"
        );
    }

    #[test]
    fn image_block_handles_data_urls_and_default_mime() {
        assert_eq!(
            image_block_from_base64("data:image/jpeg;base64,QUJD", "image/png"),
            json!({"type": "image", "data": "QUJD", "mimeType": "image/jpeg"})
        );
        assert_eq!(
            image_block_from_base64("QUJD", "image/png"),
            json!({"type": "image", "data": "QUJD", "mimeType": "image/png"})
        );
    }

    #[test]
    fn entry_names_match_descriptor_entries() {
        let descriptor = crate::descriptor();
        let names: Vec<String> = descriptor
            .entries
            .iter()
            .map(|entry| entry.manifest.name.clone())
            .collect();
        assert!(names.len() >= ENTRY_NAMES.len());
        for name in ENTRY_NAMES {
            assert!(names.iter().any(|found| found == name), "missing {name}");
        }
        assert!(
            opaque_call(&invocation(
                Some("aimlapi_tools_accuweather_list_cities"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":{"input":{}}}"#
            ))
            .is_ok()
        );
    }

    #[test]
    fn builds_mesh_requests_and_translates_openrouter_fields() {
        let (model, body) =
            mesh_generate_request(&args(json!({"prompt": "a cube", "seed": null}))).expect("ok");
        assert_eq!(model, MESH_DEFAULT_MODEL);
        assert_eq!(body["model"], MESH_DEFAULT_MODEL);
        assert_eq!(body["prompt"], "a cube");
        assert!(body.get("seed").is_none());

        let (_, body) = mesh_generate_request(&args(json!({
            "model": "meshy/meshy-6-image-to-3d",
            "image_url": "https://x/a.png",
            "face_count": 5000,
            "output_format": "glb",
            "enable_pbr": true
        })))
        .expect("ok");
        assert_eq!(body["target_polycount"], 5000);
        assert!(body.get("face_count").is_none());
        assert_eq!(body["output_format"], "glb");
        assert_eq!(body["enable_pbr"], true);

        let (model, body) = mesh_generate_request(&args(json!({
            "model": "magic/image-to-3d",
            "image_url": "https://x/front.png"
        })))
        .expect("ok");
        assert_eq!(model, "magic/image-to-3d");
        assert_eq!(body["front_image_url"], "https://x/front.png");
        assert!(body.get("image_url").is_none());

        // Explicit target_polycount wins over face_count.
        let (_, body) = mesh_generate_request(&args(json!({
            "prompt": "x", "face_count": 100, "target_polycount": 200
        })))
        .expect("ok");
        assert_eq!(body["target_polycount"], 200);

        for bad in [
            json!({}),
            json!({"model": "meshy/meshy-6-image-to-3d"}),
            json!({"prompt": "x", "output_format": "usdz"}),
        ] {
            let error = mesh_generate_request(&args(bad)).expect_err("rejected");
            assert_eq!(error.code, "invalid_request");
        }
    }

    #[test]
    fn mesh_outcome_extracts_glb_and_reports_cost() {
        let meshy = json!({
            "id": "m1",
            "model_glb": {"url": "https://cdn/model.glb"},
            "meta": {"usage": {"usd_spent": 0.8}}
        });
        let outcome = mesh_outcome(&serde_json::to_vec(&meshy).unwrap(), MESH_DEFAULT_MODEL)
            .expect("outcome");
        assert_eq!(outcome.usd, Some(0.8));
        assert_eq!(outcome.content[0]["type"], "text");
        assert_eq!(
            outcome.content[1]["resource"]["uri"],
            "https://cdn/model.glb"
        );

        // Magic returns only credits_used: static fallback $0.50.
        let magic = json!({"id": "m2", "model_mesh": {"url": "https://cdn/mesh.obj"}});
        let outcome = mesh_outcome(&serde_json::to_vec(&magic).unwrap(), "magic/image-to-3d")
            .expect("outcome");
        assert_eq!(outcome.usd, Some(0.50));
        assert_eq!(
            outcome.content[1]["resource"]["uri"],
            "https://cdn/mesh.obj"
        );

        // model_urls.glb and data[0].url fallbacks; unknown model with no usd → None.
        let magic_urls = json!({"model_urls": {"glb": {"url": "https://cdn/glb.glb"}}});
        assert_eq!(
            mesh_outcome(
                &serde_json::to_vec(&magic_urls).unwrap(),
                MESH_DEFAULT_MODEL
            )
            .unwrap()
            .usd,
            Some(0.80)
        );
        let data = json!({"data": [{"url": "https://cdn/data.glb"}]});
        let outcome =
            mesh_outcome(&serde_json::to_vec(&data).unwrap(), "other/model").expect("outcome");
        assert_eq!(outcome.usd, None);
        assert_eq!(
            outcome.content[1]["resource"]["uri"],
            "https://cdn/data.glb"
        );
    }

    #[test]
    fn per_model_requests_pin_the_model_and_skip_generic_required_checks() {
        let body = image_generate_request_with(
            &args(json!({"image_url": "https://x/a.png"})),
            Some("meshy/v6/image-to-3d"),
        )
        .expect("pinned image");
        assert_eq!(body["model"], "meshy/v6/image-to-3d");
        let body = video_generate_request_with(
            &args(json!({"image_url": "https://x/a.png"})),
            Some("minimax/h3-lite"),
        )
        .expect("pinned video");
        assert_eq!(body["model"], "minimax/h3-lite");
        let body =
            audio_generate_request_with(&args(json!({"prompt": "loop"})), Some("stable-audio"))
                .expect("pinned audio");
        assert_eq!(body["model"], "stable-audio");
        let body = ocr_request_with(
            &args(json!({"document": "https://x/doc.pdf"})),
            Some("mistral/mistral-ocr-4"),
        )
        .expect("pinned ocr");
        assert_eq!(body["model"], "mistral/mistral-ocr-4");
        let body = image_edit_request_with(
            &args(json!({"image": ["https://x/a.png"]})),
            Some("x-ai/grok-imagine-image"),
        )
        .expect("pinned edit");
        assert_eq!(body["model"], "x-ai/grok-imagine-image");
        assert_eq!(body["image"], json!(["https://x/a.png"]));
    }

    #[test]
    fn poll_budget_derives_from_entry_timeout_and_timeout_error_carries_the_job_id() {
        assert_eq!(poll_budget_ms(Some(1_800_000)), 1_785_000);
        assert_eq!(poll_budget_ms(Some(900_000)), 885_000);
        assert_eq!(poll_budget_ms(Some(600_000)), 585_000);
        assert_eq!(poll_budget_ms(Some(300_000)), 285_000);
        assert_eq!(poll_budget_ms(None), 285_000);
        assert_eq!(poll_budget_ms(Some(0)), u64::MAX);
        let error = poll_timeout_error("video generation", "job-123", 1_785_000, Some("video_get"));
        assert_eq!(error.status, 504);
        assert_eq!(error.code, "upstream_timeout");
        assert!(error.message.contains("job-123"));
        assert!(error.message.contains("video_get"));
        let error = poll_timeout_error("audio generation", "a-9", 885_000, None);
        assert_eq!(error.status, 504);
        assert!(error.message.contains("a-9"));
    }

    #[test]
    fn image_edit_data_uris_map_to_multipart_and_json_refusals_point_at_generic() {
        let (mime, bytes) = decode_data_uri("data:image/png;base64,QUJD").expect("data uri");
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, b"ABC");
        assert!(decode_data_uri("data:image/png,raw").is_none());
        let fields = file_fields(&args(json!({
            "prompt": "make it blue",
            "image": ["data:image/png;base64,QUJD", "data:image/jpeg;base64,REVG"],
            "mask": "data:image/png;base64,TUFTSw=="
        })))
        .expect("fields");
        let body = image_edit_multipart_body(
            &args(
                json!({"prompt": "make it blue", "n": 2, "image": ["data:image/png;base64,QUJD"]}),
            ),
            "x-ai/grok-imagine-image",
            &fields,
        )
        .expect("multipart");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains(&format!("--{MULTIPART_BOUNDARY}")));
        assert!(text.contains("name=\"image\"; filename=\"image-0.png\""));
        assert!(text.contains("name=\"image\"; filename=\"image-1.jpg\""));
        assert!(text.contains("name=\"mask\"; filename=\"mask-0.png\""));
        assert!(text.contains("name=\"prompt\""));
        assert!(text.starts_with(&format!("--{MULTIPART_BOUNDARY}")));
        assert!(text.contains(&format!("--{MULTIPART_BOUNDARY}--\r\n")));
        assert!(text.contains("name=\"model\""));
        assert!(text.contains("x-ai/grok-imagine-image"));

        let refusal = map_image_edit_json_error(
            422,
            provider_error(422, "unprocessable", "image must be a file"),
            "x-ai/grok-imagine-image",
        );
        assert_eq!(refusal.status, 400);
        assert_eq!(refusal.code, "invalid_request");
        assert!(refusal.message.contains("generic `image_edit`"));
        let auth =
            map_image_edit_json_error(401, provider_error(401, "unauthorized", "bad key"), "m");
        assert_eq!(auth.status, 401);
    }

    #[test]
    fn tool_entry_body_flattens_nested_collisions_and_defaults_max_cost() {
        let flat = EntryMeta {
            tool_id: Some("accuweather/list-cities".to_string()),
            requires_max_cost: true,
            ..EntryMeta::default()
        };
        let body = tool_entry_body(
            &args(json!({"country_code": "us", "wait_ms": 1500, "max_cost_usd": 0.02})),
            "accuweather/list-cities",
            &flat,
        )
        .expect("flat");
        assert_eq!(body["tool"], "accuweather/list-cities");
        assert_eq!(body["input"], json!({"country_code": "us"}));
        assert_eq!(body["wait_ms"], 1500);
        assert_eq!(body["max_cost_usd"], 0.02);
        let defaulted = tool_entry_body(
            &args(json!({"country_code": "us"})),
            "accuweather/list-cities",
            &flat,
        )
        .expect("default max cost");
        assert_eq!(defaulted["max_cost_usd"], 0.25);
        assert_eq!(defaulted["input"], json!({"country_code": "us"}));

        let nested = EntryMeta {
            tool_id: Some("apify/x".to_string()),
            nested: true,
            requires_max_cost: false,
            ..EntryMeta::default()
        };
        let body = tool_entry_body(
            &args(json!({"input": {"input": ["a"]}, "wait_ms": 5})),
            "apify/x",
            &nested,
        )
        .expect("nested");
        assert_eq!(body["input"], json!({"input": ["a"]}));
        assert_eq!(body["wait_ms"], 5);
        assert!(body.get("max_cost_usd").is_none());
        assert_eq!(
            tool_entry_body(&args(json!({"input": "nope"})), "apify/x", &nested)
                .expect_err("nested input must be object")
                .code,
            "invalid_request"
        );
        let flat_no_cost = EntryMeta {
            tool_id: Some("akta/v1-filters-list".to_string()),
            requires_max_cost: false,
            ..EntryMeta::default()
        };
        let body = tool_entry_body(&args(json!({})), "akta/v1-filters-list", &flat_no_cost)
            .expect("empty input");
        assert_eq!(body["input"], json!({}));
        assert!(body.get("max_cost_usd").is_none());
    }
}
