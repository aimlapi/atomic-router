//! AI/ML API provider module (`aimlapi`) for atomic-router (D117).
//!
//! OpenAI-compatible chat completions and embeddings against
//! `https://api.aimlapi.com/v1`. Models are declared in `describe()` — no `/v1/models`
//! call. `invoke()` maps the normalized chat/embedding envelopes to upstream requests
//! and parses upstream streaming SSE (or non-streaming JSON) back into normalized
//! events/responses. No retries; no panics on malformed upstream bodies.

use std::collections::BTreeMap;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.1.0";
const DEFAULT_BASE_URL: &str = "https://api.aimlapi.com/v1";
const CHAT_REQUEST_SCHEMA: &str = "atomic-router.chat.request/v1";
const CHAT_RESPONSE_SCHEMA: &str = "atomic-router.chat.response/v1";
const CHAT_EVENT_SCHEMA: &str = "atomic-router.chat.event/v1";
const EMBEDDING_REQUEST_SCHEMA: &str = "atomic-router.embedding.request/v1";
const EMBEDDING_RESPONSE_SCHEMA: &str = "atomic-router.embedding.response/v1";

fn price(rules: &[(&str, f64)]) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: rules
            .iter()
            .map(|(measure, rate)| PriceRule {
                measure: (*measure).to_string(),
                rate: *rate,
                per: 1_000_000.0,
            })
            .collect(),
    }
}

fn chat_model(name: &str, capabilities: &[&str], input: f64, cached: f64, output: f64) -> Model {
    Model {
        declared_name: name.to_string(),
        surface: Surface::Chat,
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
        price: price(&[
            ("input_tokens", input),
            ("output_tokens", output),
            ("cached_input_tokens", cached),
        ]),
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

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![
            chat_model(
                "deepseek/deepseek-v4.1-flash",
                &["streaming", "tools", "reasoning"],
                0.15,
                0.015,
                0.60,
            ),
            chat_model(
                "deepseek/deepseek-chat",
                &["streaming", "tools"],
                0.27,
                0.07,
                1.10,
            ),
            chat_model(
                "deepseek/deepseek-v4.1-flash-1214",
                &["streaming", "tools", "reasoning"],
                0.15,
                0.015,
                0.60,
            ),
            chat_model(
                "aimlapi/deepseek-v4.1-flash-1214-uncensored",
                &["streaming", "tools", "reasoning"],
                0.15,
                0.015,
                0.60,
            ),
            chat_model(
                "openai/gpt-4o-mini",
                &["streaming", "tools", "vision"],
                0.15,
                0.075,
                0.60,
            ),
            Model {
                declared_name: "openai/text-embedding-3-small".to_string(),
                surface: Surface::Embedding,
                capabilities: vec![],
                price: price(&[("input_tokens", 0.02)]),
            },
        ],
        entries: vec![],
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
        ],
        hosts: vec!["api.aimlapi.com".to_string()],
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

fn http_post_json(
    url: &str,
    api_key: &str,
    stream: bool,
    body: &Value,
) -> Result<host_api::HttpResponse, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    let request = host_api::HttpRequest {
        method: "POST".to_string(),
        url: url.to_string(),
        headers: vec![
            ("content-type".to_string(), "application/json".to_string()),
            ("authorization".to_string(), format!("Bearer {api_key}")),
            (
                "accept".to_string(),
                if stream {
                    "text/event-stream".to_string()
                } else {
                    "application/json".to_string()
                },
            ),
        ],
        body: Some(bytes),
    };
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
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
    json!({
        "input_tokens": prompt - cached,
        "output_tokens": completion,
        "cached_input_tokens": cached,
        "measures": {},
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

fn chat(call: &Invocation, api_key: &str, base_url: &str) -> Result<CallResult, ProviderError> {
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
    let response = http_post_json(
        &format!("{base_url}/chat/completions"),
        api_key,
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
        if let Some(base_url) = host_api::get_setting("base_url") {
            let trimmed = base_url.trim();
            if trimmed.is_empty() || !valid_http_url(trimmed) {
                return Err(provider_error(
                    400,
                    "invalid_setting",
                    "base_url must be an http(s) URL",
                ));
            }
        }
        Ok(InstallReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        match call.surface {
            Surface::Chat => chat(&call, &api_key, &base_url),
            Surface::Embedding => embedding(&call, &api_key, &base_url),
            surface => Err(provider_error(
                400,
                "unsupported_surface",
                format!(
                    "surface `{}` is not supported by the aimlapi module",
                    surface_token(surface)
                ),
            )),
        }
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_event(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).expect("event is JSON")
    }

    #[test]
    fn descriptor_has_settings_models_and_hosts() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert_eq!(descriptor.hosts, vec!["api.aimlapi.com".to_string()]);
        assert_eq!(descriptor.settings.len(), 2);
        assert_eq!(descriptor.settings[0].name, "api_key");
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert_eq!(descriptor.settings[1].name, "base_url");
        assert_eq!(descriptor.settings[1].kind, SettingKind::Url);
        assert_eq!(
            descriptor.settings[1].default.as_deref(),
            Some(DEFAULT_BASE_URL)
        );
        assert!(descriptor.models.iter().any(|model| {
            model.declared_name == "deepseek/deepseek-v4.1-flash" && model.surface == Surface::Chat
        }));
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
        assert_eq!(descriptor.models.len(), 6);
        assert!(descriptor.models.iter().any(|model| {
            model.declared_name == "openai/text-embedding-3-small"
                && model.surface == Surface::Embedding
        }));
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
}
