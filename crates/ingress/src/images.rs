//! `POST /v1/images/generations` (D143): OpenAI Images request → catalog media entry
//! (`image_generate` on fal/aimlapi) → the opaque media invoke path → OpenAI Images
//! response `{created, data: [{url}]}`. Resolves `model` like `tools/call` (registered
//! `mcp_name`, else a unique declared entry name), requires a media entry, runs one lazy
//! refresh on a miss, and records the request with its `media_output` URLs/metadata.

use std::sync::Arc;
use std::time::{Duration, Instant};

use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_catalog::{ToolEntry, ToolResolution};
use atomic_router_provider_host::{CallOutcome, HostInvocation};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::media::{extract_media_outputs, media_output_json};
use atomic_router_shared::naming;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, EntryKind, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, RequestDraft, Usage};
use atomic_router_translation::opaque_request;
use axum::extract::Request;
use axum::response::Response;
use serde_json::{Map, Value, json};

use crate::attempts::{self, AttemptFailure};
use crate::{IngressState, errors, now_ms, opt_ms, routes};

/// Fallback example used when no media entry is registered at all (D201).
const IMAGE_ENTRY_HINT: &str = "image_generate";

pub(crate) async fn handle(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
) -> Response {
    let started_at = now_ms();
    let total_deadline =
        opt_ms(state.config.total_ms).map(|duration| tokio::time::Instant::now() + duration);
    match run(
        state,
        request_id.clone(),
        request,
        started_at,
        total_deadline,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => routes::wire_error_response(WireFormat::OpenaiImages, &error, &request_id),
    }
}

fn invalid(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

#[derive(Debug)]
struct ImageRequest {
    model: String,
    prompt: String,
    n: Option<u64>,
    size: Option<(u64, u64)>,
}

fn parse_request(body: &Value, example: &str) -> Result<ImageRequest, RouterError> {
    let object = body.as_object().ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            "images request body must be a JSON object",
        )
    })?;
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
        .ok_or_else(|| {
            invalid(
                "model",
                format!("missing or empty `model` (for example `{example}`)"),
            )
        })?
        .to_string();
    let prompt = object
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|prompt| !prompt.trim().is_empty())
        .ok_or_else(|| invalid("prompt", "`prompt` must be a non-empty string"))?
        .to_string();
    let n = match object.get("n") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let n = value
                .as_u64()
                .filter(|n| *n >= 1)
                .ok_or_else(|| invalid("n", "`n` must be a positive integer"))?;
            Some(n)
        }
    };
    let size = match object.get("size") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            let parsed = text.split_once('x').and_then(|(w, h)| {
                let w: u64 = w.trim().parse().ok()?;
                let h: u64 = h.trim().parse().ok()?;
                (w > 0 && h > 0 && w <= 14142 && h <= 14142).then_some((w, h))
            });
            Some(parsed.ok_or_else(|| {
                invalid(
                    "size",
                    "`size` must be `<width>x<height>` with positive integers (e.g. 1024x1024)",
                )
            })?)
        }
        Some(_) => {
            return Err(invalid(
                "size",
                "`size` must be a string `<width>x<height>` (e.g. 1024x1024)",
            ));
        }
    };
    if let Some(format) = object.get("response_format") {
        match format {
            Value::Null => {}
            Value::String(format) if format == "url" => {}
            Value::String(format) => {
                return Err(invalid(
                    "response_format",
                    format!(
                        "unsupported `response_format` {format:?}: /v1/images/generations returns URLs (use \"url\")"
                    ),
                ));
            }
            _ => {
                return Err(invalid(
                    "response_format",
                    "`response_format` must be \"url\"",
                ));
            }
        }
    }
    Ok(ImageRequest {
        model,
        prompt,
        n,
        size,
    })
}

fn schema_property<'a>(entry: &'a ToolEntry, property: &str) -> Option<&'a Value> {
    entry
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .and_then(|properties| properties.get(property))
}

fn schema_has(entry: &ToolEntry, property: &str) -> bool {
    schema_property(entry, property).is_some()
}

/// Maps the OpenAI Images fields onto the media entry's opaque arguments (D143): `prompt`;
/// `n` → `n` when the entry declares it, else `num_images`; `size` → `image_size`
/// `{width, height}`. The entry's own schema is the source of truth for which name it takes.
fn entry_arguments(entry: &ToolEntry, request: &ImageRequest) -> Result<Value, RouterError> {
    let mut arguments = Map::new();
    arguments.insert("prompt".to_string(), Value::String(request.prompt.clone()));
    if let Some(n) = request.n {
        let (key, default_max) = if schema_has(entry, "n") {
            ("n", 10)
        } else if schema_has(entry, "num_images") {
            ("num_images", 4)
        } else {
            ("n", 10)
        };
        let max = schema_property(entry, key)
            .and_then(|property| property.get("maximum"))
            .and_then(Value::as_u64)
            .unwrap_or(default_max);
        if n > max {
            return Err(invalid(
                "n",
                format!(
                    "`n` must be between 1 and {max} for entry `{}`",
                    entry.local_name
                ),
            ));
        }
        arguments.insert(key.to_string(), json!(n));
    }
    if let Some((width, height)) = request.size {
        arguments.insert(
            "image_size".to_string(),
            json!({"width": width, "height": height}),
        );
    }
    Ok(Value::Object(arguments))
}

async fn resolve_media_entry(
    state: &Arc<IngressState>,
    model: &str,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<ToolEntry, RouterError> {
    let lookup = |state: &Arc<IngressState>| state.catalog.resolve_tool(model);
    let mut resolution = lookup(state)?;
    if let ToolResolution::NotFound(_) = resolution {
        let refreshed = crate::timeout_opt(
            total_deadline,
            lazy_refresh(
                state.catalog.db(),
                &state.host,
                &state.managed_dir,
                state.config.refresh_min_interval_ms,
                now_ms(),
            ),
        )
        .await;
        match refreshed {
            Ok(result) => {
                result?;
            }
            Err(()) => {
                return Err(AttemptFailure::Timeout {
                    deadline: "total_ms",
                }
                .to_router_error());
            }
        }
        resolution = lookup(state)?;
    }
    let example = state
        .catalog
        .media_example()?
        .unwrap_or_else(|| IMAGE_ENTRY_HINT.to_string());
    let suggestions = match resolution {
        ToolResolution::Found(entry) => {
            if entry.kind != EntryKind::Media {
                return Err(invalid(
                    "model",
                    format!(
                        "model `{model}` resolves to tool entry `{}`; /v1/images/generations requires a media entry (for example `{example}`)",
                        entry.local_name
                    ),
                ));
            }
            return Ok(entry);
        }
        ToolResolution::Ambiguous {
            candidates,
            example: candidate_example,
        } => {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!(
                    "model `{model}` is ambiguous: matches {}; use a provider-qualified name such as `{candidate_example}` or one of the registered names",
                    candidates.join(", ")
                ),
            )
            .with_details(json!({
                "field": "model",
                "candidates": candidates,
                "example": candidate_example,
            })));
        }
        ToolResolution::NotFound(suggestions) => suggestions,
    };
    let mut message = format!(
        "unknown model `{model}`: /v1/images/generations resolves `model` to a catalog media entry (for example `{example}`); use search_tool to list them"
    );
    if !suggestions.is_empty() {
        message.push_str(&format!("; did you mean: {}?", suggestions.join(", ")));
    }
    Err(RouterError::new(ErrorKind::UnknownModel, message))
}

fn attempt_draft(
    entry: &ToolEntry,
    attempt_index: i64,
    started_at: i64,
    started: Instant,
    status: AttemptStatus,
    usage: Option<Usage>,
    failure: Option<&AttemptFailure>,
) -> AttemptDraft {
    AttemptDraft {
        attempt_index,
        kind: AttemptKind::Media,
        plugin_id: Some(entry.plugin_id.clone()),
        provider_model: None,
        entry: Some(entry.local_name.clone()),
        status,
        http_status: failure.and_then(AttemptFailure::http_status),
        latency_ms: started.elapsed().as_millis() as i64,
        usage,
        price: Some(entry.price.clone()),
        error_code: failure.map(AttemptFailure::error_code),
        error_message: failure.map(AttemptFailure::error_message),
        started_at,
    }
}

fn opaque_error(blocks: &[Value]) -> (String, String) {
    for block in blocks {
        if let Some(text) = block.get("text").and_then(Value::as_str) {
            if let Ok(parsed) = serde_json::from_str::<Value>(text)
                && let Some(error) = parsed.get("error").filter(|error| error.is_object())
            {
                let code = error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("provider_error")
                    .to_string();
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(text)
                    .to_string();
                return (code, message);
            }
            return ("provider_error".to_string(), text.to_string());
        }
    }
    (
        "provider_error".to_string(),
        "media entry returned an error".to_string(),
    )
}

enum ImageOutcome {
    Done {
        data: Vec<Value>,
        media_output: Option<Value>,
        usage: Usage,
    },
    Failed {
        failure: AttemptFailure,
    },
}

#[allow(clippy::too_many_arguments)]
async fn invoke_entry(
    state: &Arc<IngressState>,
    entry: &ToolEntry,
    arguments: Value,
    attempt_index: i64,
    started_at: i64,
    started: Instant,
    total_deadline: Option<tokio::time::Instant>,
    tracker: &attempts::CallTracker,
) -> (ImageOutcome, AttemptDraft) {
    let slug = naming::slug(&entry.plugin_key);
    let module_path = state
        .managed_dir
        .join("plugins")
        .join(&slug)
        .join("module.wasm");
    let wasm = match state
        .host
        .load_module_async(&entry.plugin_key, &module_path)
        .await
    {
        Ok(wasm) => wasm,
        Err(error) => {
            let failure = AttemptFailure::Protocol(error);
            let draft = attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                failure.status(),
                None,
                Some(&failure),
            );
            return (ImageOutcome::Failed { failure }, draft);
        }
    };
    let hosts = match state.catalog.plugin_hosts(&entry.plugin_key) {
        Ok(hosts) => hosts.unwrap_or_default(),
        Err(error) => {
            let failure = AttemptFailure::Protocol(error.message);
            let draft = attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                failure.status(),
                None,
                Some(&failure),
            );
            return (ImageOutcome::Failed { failure }, draft);
        }
    };
    let payload = match serde_json::to_vec(&opaque_request(arguments)) {
        Ok(payload) => payload,
        Err(error) => {
            let failure = AttemptFailure::Protocol(format!("serialize opaque request: {error}"));
            let draft = attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                failure.status(),
                None,
                Some(&failure),
            );
            return (ImageOutcome::Failed { failure }, draft);
        }
    };
    let data_dir = atomic_router_provider_host::data_dir(&state.managed_dir, &slug);
    let invocation = HostInvocation {
        surface: Surface::Media,
        model: None,
        entry: Some(entry.local_name.clone()),
        payload,
        context: tracker.context.clone(),
    };
    let attempt_deadline = match entry.timeout_ms {
        Some(0) => None,
        Some(value) => Some(Duration::from_millis(
            (value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS),
        )),
        None => opt_ms(state.config.media_ms),
    };
    let outcome = crate::timeout_opt(
        total_deadline,
        state.host.invoke_with_deadline(
            &entry.plugin_key,
            &wasm.bytes,
            &data_dir,
            &hosts,
            &invocation,
            attempt_deadline,
        ),
    )
    .await;
    let failed = |failure: AttemptFailure| {
        let draft = attempt_draft(
            entry,
            attempt_index,
            started_at,
            started,
            failure.status(),
            None,
            Some(&failure),
        );
        (ImageOutcome::Failed { failure }, draft)
    };
    match outcome {
        Err(()) => failed(AttemptFailure::Timeout {
            deadline: "total_ms",
        }),
        Ok(Err(host_error)) => {
            let failure = match host_error {
                atomic_router_provider_host::HostError::Timeout => AttemptFailure::Timeout {
                    deadline: "media_ms",
                },
                other => {
                    attempts::classify_host_error_with_deadline(&entry.plugin_id, other, "media_ms")
                }
            };
            failed(failure)
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => {
            let response = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .filter(|value| {
                    value.get("schema").and_then(Value::as_str)
                        == Some("atomic-router.opaque.response/v1")
                });
            let Some(response) = response else {
                return failed(AttemptFailure::Protocol(
                    "invalid opaque response envelope".to_string(),
                ));
            };
            let blocks = response
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let is_error = response
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if is_error {
                let (code, message) = opaque_error(&blocks);
                return failed(AttemptFailure::Provider(
                    RouterError::provider_error(502, code, message)
                        .with_details(json!({ "provider": entry.plugin_id })),
                ));
            }
            let data: Vec<Value> = extract_media_outputs(&blocks)
                .into_iter()
                .filter(|item| item.kind == "image")
                .map(|item| json!({"url": item.url}))
                .collect();
            if data.is_empty() {
                return failed(AttemptFailure::Protocol(
                    "media entry returned no image URL".to_string(),
                ));
            }
            let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
            let media_output = media_output_json(&blocks);
            let draft = attempt_draft(
                entry,
                attempt_index,
                started_at,
                started,
                AttemptStatus::Ok,
                Some(usage.clone()),
                None,
            );
            (
                ImageOutcome::Done {
                    data,
                    media_output,
                    usage,
                },
                draft,
            )
        }
        Ok(Ok(CallOutcome::Stream(_))) | Ok(Ok(CallOutcome::Session(_))) => failed(
            AttemptFailure::Protocol("tool invoke returned a non-complete result".to_string()),
        ),
    }
}

async fn read_json_body(
    state: &IngressState,
    request: Request,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<Value, RouterError> {
    let content_type = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if !media_type.eq_ignore_ascii_case("application/json") {
        return Err(RouterError::new(
            ErrorKind::UnsupportedMediaType,
            "images requests must use Content-Type: application/json",
        ));
    }
    let raw = match crate::timeout_opt(
        total_deadline,
        routes::read_body(request, state.config.body_limit_bytes),
    )
    .await
    {
        Ok(result) => result?,
        Err(()) => {
            return Err(AttemptFailure::Timeout {
                deadline: "total_ms",
            }
            .to_router_error());
        }
    };
    serde_json::from_slice(&raw).map_err(|error| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            format!("body is not valid JSON: {error}"),
        )
    })
}

async fn run(
    state: Arc<IngressState>,
    request_id: String,
    request: Request,
    started_at: i64,
    total_deadline: Option<tokio::time::Instant>,
) -> Result<Response, RouterError> {
    let body = read_json_body(&state, request, total_deadline).await?;
    let example = state
        .catalog
        .media_example()?
        .unwrap_or_else(|| IMAGE_ENTRY_HINT.to_string());
    let parsed = parse_request(&body, &example)?;
    let entry = resolve_media_entry(&state, &parsed.model, total_deadline).await?;
    let arguments = entry_arguments(&entry, &parsed)?;
    let tracker = attempts::CallTracker::new(&request_id, crate::tracker_deadline(total_deadline));
    let attempt_index = tracker.next_attempt_index();
    let started = Instant::now();
    let (outcome, draft) = invoke_entry(
        &state,
        &entry,
        arguments,
        attempt_index,
        started_at,
        started,
        total_deadline,
        &tracker,
    )
    .await;
    let mut attempts = vec![draft];
    attempts.extend(tracker.take_nested());
    match outcome {
        ImageOutcome::Done {
            data,
            media_output,
            usage,
        } => {
            let response = errors::json_ok(
                json!({"created": now_ms() / 1000, "data": data}),
                &request_id,
            );
            let request_draft = RequestDraft {
                id: request_id,
                started_at,
                finished_at: now_ms(),
                kind: RequestKind::Image,
                wire_format: WireFormat::OpenaiImages,
                model: Some(parsed.model),
                status: RequestStatus::Ok,
                http_status: Some(200),
                error_code: None,
                error_message: None,
                tool_rounds: 0,
                prompt_breakdown: None,
                media_output,
                attempts,
            };
            // `usage` is already carried on the attempt draft and aggregated by build_record.
            let _ = usage;
            state.telemetry.record(&request_draft);
            Ok(response)
        }
        ImageOutcome::Failed { failure } => {
            let error = failure.to_router_error();
            let request_draft = RequestDraft {
                id: request_id,
                started_at,
                finished_at: now_ms(),
                kind: RequestKind::Image,
                wire_format: WireFormat::OpenaiImages,
                model: Some(parsed.model),
                status: RequestStatus::Error,
                http_status: Some(error.status as i64),
                error_code: Some(error.code.clone()),
                error_message: Some(error.message.clone()),
                tool_rounds: 0,
                prompt_breakdown: None,
                media_output: None,
                attempts,
            };
            state.telemetry.record(&request_draft);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::price::Price;

    fn entry_with_schema(name: &str, schema: Value) -> ToolEntry {
        ToolEntry {
            plugin_id: "local:x".to_string(),
            plugin_key: "local:x".to_string(),
            kind: EntryKind::Media,
            local_name: name.to_string(),
            mcp_name: format!("local_x__{name}"),
            input_schema: schema,
            price: Price {
                currency: "USD".to_string(),
                rules: vec![],
            },
            timeout_ms: None,
        }
    }

    fn request(n: Option<u64>, size: Option<(u64, u64)>) -> ImageRequest {
        ImageRequest {
            model: "image_generate".to_string(),
            prompt: "a cat".to_string(),
            n,
            size,
        }
    }

    #[test]
    fn parses_openai_images_request_and_validates_fields() {
        let parsed = parse_request(
            &json!({
                "model": "image_generate", "prompt": "a cat", "n": 2,
                "size": "1024x768", "response_format": "url", "extra": true
            }),
            "fal:image_generate",
        )
        .unwrap();
        assert_eq!(parsed.model, "image_generate");
        assert_eq!(parsed.prompt, "a cat");
        assert_eq!(parsed.n, Some(2));
        assert_eq!(parsed.size, Some((1024, 768)));
        assert_eq!(
            parse_request(&json!({"prompt": "x"}), "fal:image_generate")
                .unwrap_err()
                .details,
            Some(json!({"field": "model"}))
        );
        assert_eq!(
            parse_request(&json!({"model": "m"}), "fal:image_generate")
                .unwrap_err()
                .details,
            Some(json!({"field": "prompt"}))
        );
        assert_eq!(
            parse_request(&json!({"model": "m", "prompt": " "}), "fal:image_generate")
                .unwrap_err()
                .details,
            Some(json!({"field": "prompt"}))
        );
        assert_eq!(
            parse_request(
                &json!({"model": "m", "prompt": "x", "n": 0}),
                "fal:image_generate"
            )
            .unwrap_err()
            .details,
            Some(json!({"field": "n"}))
        );
        assert_eq!(
            parse_request(
                &json!({"model": "m", "prompt": "x", "size": "big"}),
                "fal:image_generate"
            )
            .unwrap_err()
            .details,
            Some(json!({"field": "size"}))
        );
        assert_eq!(
            parse_request(
                &json!({"model": "m", "prompt": "x", "response_format": "b64_json"}),
                "fal:image_generate"
            )
            .unwrap_err()
            .details,
            Some(json!({"field": "response_format"}))
        );
    }

    #[test]
    fn maps_fields_onto_fal_aimlapi_and_generic_schemas() {
        let fal = entry_with_schema(
            "image_generate",
            json!({"type": "object", "properties": {"prompt": {}, "num_images": {}, "image_size": {}}}),
        );
        assert_eq!(
            entry_arguments(&fal, &request(Some(2), Some((512, 512)))).unwrap(),
            json!({"prompt": "a cat", "num_images": 2, "image_size": {"width": 512, "height": 512}})
        );
        assert_eq!(
            entry_arguments(&fal, &request(Some(5), None))
                .unwrap_err()
                .details,
            Some(json!({"field": "n"}))
        );
        let aimlapi = entry_with_schema(
            "image_generate",
            json!({"type": "object", "properties": {"prompt": {}, "n": {}, "num_images": {}, "image_size": {}}}),
        );
        assert_eq!(
            entry_arguments(&aimlapi, &request(Some(10), Some((1024, 1024)))).unwrap(),
            json!({"prompt": "a cat", "n": 10, "image_size": {"width": 1024, "height": 1024}})
        );
        assert_eq!(
            entry_arguments(&aimlapi, &request(Some(11), None))
                .unwrap_err()
                .details,
            Some(json!({"field": "n"}))
        );
        let generic = entry_with_schema("image", json!({"type": "object"}));
        assert_eq!(
            entry_arguments(&generic, &request(Some(1), None)).unwrap(),
            json!({"prompt": "a cat", "n": 1})
        );
        // A schema-declared `maximum` wins over the default cap (fal image_edit max 8).
        let edit = entry_with_schema(
            "image_generate",
            json!({"type": "object", "properties": {"num_images": {"maximum": 8}, "image_size": {}}}),
        );
        assert_eq!(
            entry_arguments(&edit, &request(Some(8), None)).unwrap(),
            json!({"prompt": "a cat", "num_images": 8})
        );
        assert_eq!(
            entry_arguments(&edit, &request(Some(9), None))
                .unwrap_err()
                .details,
            Some(json!({"field": "n"}))
        );
    }
}
