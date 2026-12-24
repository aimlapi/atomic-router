//! OpenAI-family chat: wire format ↔ normalized JSON payloads through Switchyard (D2,
//! D13, D75), normalized `chat.event/v1` → SSE chunks (`ChatStreamEncoder`), and the
//! `atomic-router.chat.request/v1` / `chat.response/v1` / `chat.event/v1` shapes
//! (provider-contract.md, D108).

use std::sync::OnceLock;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::WireFormat;
use serde_json::{Map, Value, json};
use switchyard_translation::{
    AggLlmResponse, ContentBlock, FormatId, ImageSource, InputCacheUsage, LlmRequest,
    LlmResponseChunk, LlmResponseStreamEvent, PreservationPolicy, Role, StopReason,
    StreamTranslationState, ToolCall, ToolChoice, TranslationEngine, TranslationPolicy,
    Usage as SyUsage, WireFormat as SyWireFormat,
};

use crate::extensions::{self, Extensions, known_top_level};
use crate::tools;

const CHAT_REQUEST_SCHEMA: &str = "atomic-router.chat.request/v1";
const CHAT_RESPONSE_SCHEMA: &str = "atomic-router.chat.response/v1";
const CHAT_EVENT_SCHEMA: &str = "atomic-router.chat.event/v1";

fn engine() -> &'static TranslationEngine {
    static ENGINE: OnceLock<TranslationEngine> = OnceLock::new();
    ENGINE.get_or_init(TranslationEngine::default)
}

fn policy() -> &'static TranslationPolicy {
    static POLICY: OnceLock<TranslationPolicy> = OnceLock::new();
    POLICY.get_or_init(|| TranslationPolicy {
        preservation: PreservationPolicy::Disabled,
        ..TranslationPolicy::default()
    })
}

/// The Switchyard format id of a chat wire format (all three chat formats, D76).
pub fn switchyard_format(wire_format: WireFormat) -> Option<FormatId> {
    match wire_format {
        WireFormat::OpenaiChat => Some(FormatId::known(SyWireFormat::OpenAiChat)),
        WireFormat::OpenaiResponses => Some(FormatId::known(SyWireFormat::OpenAiResponses)),
        WireFormat::AnthropicMessages => Some(FormatId::known(SyWireFormat::AnthropicMessages)),
        _ => None,
    }
}

/// A protocol failure of a provider module (undecodable or schema-less envelope) → maps to
/// `chain_exhausted` 502 when it is the last failure before commit (D81).
pub fn protocol_error(message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::ChainExhausted, message.into())
}

/// The decoded client chat request.
#[derive(Debug, Clone)]
pub struct DecodedChat {
    /// The normalized `atomic-router.chat.request/v1` envelope.
    pub normalized: Value,
    /// The requested model name as the client sent it.
    pub model: String,
    /// Whether the client asked for a stream.
    pub stream: bool,
    /// Unknown top-level client fields kept for response re-emission (D103).
    pub extensions: Extensions,
}

fn role_token(role: Role) -> &'static str {
    match role {
        Role::System | Role::Developer => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn tool_result_json(result: &switchyard_translation::ToolResult) -> Value {
    let content: Vec<Value> = result.content.iter().filter_map(block_json).collect();
    json!({
        "type": "tool_result",
        "tool_call_id": result.tool_call_id,
        "content": content,
        "is_error": result.is_error.unwrap_or(false),
    })
}

fn block_json(block: &ContentBlock) -> Option<Value> {
    match block {
        ContentBlock::Text { text } => Some(json!({"type": "text", "text": text})),
        ContentBlock::Refusal { text } => Some(json!({"type": "text", "text": text})),
        ContentBlock::Reasoning { text, .. } => Some(json!({"type": "text", "text": text})),
        ContentBlock::Image { source } => Some(match source {
            ImageSource::Url { url, .. } => json!({"type": "image", "url": url}),
            ImageSource::Base64 { media_type, data } => json!({
                "type": "image",
                "mime": media_type.clone().unwrap_or_default(),
                "data_base64": data,
            }),
            ImageSource::Raw(raw) => json!({"type": "image", "raw": raw}),
        }),
        ContentBlock::ToolCall(call) => Some(json!({
            "type": "tool_call",
            "id": call.id,
            "name": call.name,
            "arguments": tools::arguments_string(&call.arguments),
        })),
        ContentBlock::ToolResult(result) => Some(tool_result_json(result)),
        _ => None,
    }
}

fn messages_json(request: &LlmRequest) -> Vec<Value> {
    let mut messages = Vec::new();
    for instruction in &request.instructions {
        let content: Vec<Value> = instruction.content.iter().filter_map(block_json).collect();
        messages.push(json!({"role": role_token(instruction.role), "content": content}));
    }
    for message in &request.messages {
        let all_tool_results = !message.content.is_empty()
            && message
                .content
                .iter()
                .all(|block| matches!(block, ContentBlock::ToolResult(_)));
        if all_tool_results {
            for block in &message.content {
                if let ContentBlock::ToolResult(result) = block {
                    messages.push(json!({"role": "tool", "content": [tool_result_json(result)]}));
                }
            }
        } else {
            let content: Vec<Value> = message.content.iter().filter_map(block_json).collect();
            messages.push(json!({"role": role_token(message.role), "content": content}));
        }
    }
    messages
}

fn tools_json(request: &LlmRequest) -> Vec<Value> {
    request
        .tools
        .iter()
        .filter_map(|tool| {
            let definition = tool.function()?;
            let mut object = Map::new();
            object.insert("name".to_string(), Value::String(definition.name.clone()));
            if let Some(description) = &definition.description {
                object.insert(
                    "description".to_string(),
                    Value::String(description.clone()),
                );
            }
            object.insert("parameters".to_string(), definition.parameters.clone());
            Some(Value::Object(object))
        })
        .collect()
}

fn tool_choice_json(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => Value::String("auto".to_string()),
        ToolChoice::None => Value::String("none".to_string()),
        ToolChoice::Required => Value::String("required".to_string()),
        ToolChoice::Tool { name } => json!({"name": name}),
        ToolChoice::Raw(raw) => raw.clone(),
    }
}

/// Local validation of the wire format's obvious required fields (D143): conservative
/// presence/type checks only, so a chat-shaped body sent to the wrong route fails with a
/// local 400 naming the expected field instead of an opaque upstream error. A chat-shaped
/// body (`messages`, no `input`) sent to `/v1/responses` gets a pointer to
/// `/v1/chat/completions` (D143).
fn validate_required_fields(
    wire_format: WireFormat,
    object: &Map<String, Value>,
) -> Result<(), RouterError> {
    let require_messages = |route: &str| -> Result<(), RouterError> {
        match object.get("messages") {
            None | Some(Value::Null) => Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("`messages` is required for {route}"),
            )
            .with_field("messages")),
            Some(Value::Array(messages)) if messages.is_empty() => Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("`messages` must not be empty for {route}"),
            )
            .with_field("messages")),
            Some(Value::Array(_)) => Ok(()),
            Some(_) => Err(RouterError::new(
                ErrorKind::InvalidRequest,
                format!("`messages` must be an array for {route}"),
            )
            .with_field("messages")),
        }
    };
    match wire_format {
        WireFormat::OpenaiChat => require_messages("/v1/chat/completions"),
        WireFormat::OpenaiResponses => match object.get("input") {
            Some(Value::String(text)) if !text.trim().is_empty() => Ok(()),
            Some(Value::Array(items)) if !items.is_empty() => Ok(()),
            Some(Value::String(_)) | Some(Value::Array(_)) => Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "`input` for /v1/responses must not be empty",
            )
            .with_field("input")),
            Some(Value::Null) | None => {
                let message = if object.contains_key("messages") {
                    "`input` is required for /v1/responses (did you mean /v1/chat/completions?)"
                } else {
                    "`input` is required for /v1/responses"
                };
                Err(RouterError::new(ErrorKind::InvalidRequest, message).with_field("input"))
            }
            Some(_) => Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "`input` for /v1/responses must be a string or an array",
            )
            .with_field("input")),
        },
        WireFormat::AnthropicMessages => {
            require_messages("/v1/messages")?;
            if object.get("max_tokens").is_none_or(Value::is_null) {
                return Err(RouterError::new(
                    ErrorKind::InvalidRequest,
                    "`max_tokens` is required for /v1/messages",
                )
                .with_field("max_tokens"));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Decodes a client chat body into the normalized `atomic-router.chat.request/v1` JSON
/// (provider-contract.md). Unknown top-level fields go to `extensions`; a non-object body,
/// a missing/empty `model`, a missing required field for the wire format or an undecodable
/// body is 400 `invalid_request` (D67, D143).
pub fn decode_chat_request(
    wire_format: WireFormat,
    body: &Value,
) -> Result<DecodedChat, RouterError> {
    let object = body.as_object().ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            "chat request body must be a JSON object",
        )
    })?;
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
        .ok_or_else(|| {
            RouterError::new(ErrorKind::InvalidRequest, "missing or empty `model`")
                .with_field("model")
        })?
        .to_string();
    validate_required_fields(wire_format, object)?;
    let format = switchyard_format(wire_format).ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            format!("wire format {wire_format} is not a chat format"),
        )
    })?;
    let decoded = engine()
        .decode_request(format, body, policy())
        .map_err(|error| {
            RouterError::new(
                ErrorKind::InvalidRequest,
                format!("cannot decode chat request: {error}"),
            )
        })?;
    let request = decoded.request;
    let extensions = extensions::extract(known_top_level(wire_format), object);

    let mut normalized = Map::new();
    normalized.insert(
        "schema".to_string(),
        Value::String(CHAT_REQUEST_SCHEMA.to_string()),
    );
    normalized.insert("model".to_string(), Value::String(model.clone()));
    normalized.insert(
        "messages".to_string(),
        Value::Array(messages_json(&request)),
    );
    let tools = tools_json(&request);
    if !tools.is_empty() {
        normalized.insert("tools".to_string(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        normalized.insert("tool_choice".to_string(), tool_choice_json(choice));
    }
    if let Some(max_tokens) = request.output.max_output_tokens {
        normalized.insert("max_tokens".to_string(), json!(max_tokens));
    }
    if let Some(temperature) = request.sampling.temperature {
        normalized.insert("temperature".to_string(), json!(temperature));
    }
    if let Some(top_p) = request.sampling.top_p {
        normalized.insert("top_p".to_string(), json!(top_p));
    }
    if let Some(stop) = &request.output.stop_sequences
        && !stop.is_empty()
    {
        normalized.insert("stop".to_string(), json!(stop));
    }
    for field in ["presence_penalty", "frequency_penalty", "seed"] {
        if let Some(value) = object.get(field)
            && value.is_number()
        {
            normalized.insert(field.to_string(), value.clone());
        }
    }
    if let Some(response_format) = &request.output.response_format
        && !response_format.is_null()
    {
        normalized.insert("response_format".to_string(), response_format.clone());
    }
    if object.contains_key("stream") {
        normalized.insert("stream".to_string(), Value::Bool(request.stream));
    }
    if !extensions.is_empty() {
        normalized.insert("extensions".to_string(), Value::Object(extensions.clone()));
    }
    Ok(DecodedChat {
        normalized: Value::Object(normalized),
        model,
        stream: request.stream,
        extensions,
    })
}

/// The text of one normalized message (`content` as text blocks or a plain string).
fn message_text(message: &Value) -> Option<String> {
    match message.get("content")? {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let mut text = String::new();
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(part) = block.get("text").and_then(Value::as_str)
                {
                    text.push_str(part);
                }
            }
            Some(text)
        }
        _ => None,
    }
}

/// Prepends `instruction` as the first system message of a normalized chat request (D129).
/// Idempotent: when the first message is already a system message whose text starts with
/// `instruction`, no second copy is added and `false` is returned.
pub fn inject_system_prompt(normalized: &mut Value, instruction: &str) -> bool {
    let marker = instruction.trim();
    if marker.is_empty() {
        return false;
    }
    let Some(messages) = normalized.get_mut("messages").and_then(Value::as_array_mut) else {
        return false;
    };
    let already = messages.first().is_some_and(|message| {
        message.get("role").and_then(Value::as_str) == Some("system")
            && message_text(message).is_some_and(|text| text.trim_start().starts_with(marker))
    });
    if already {
        return false;
    }
    messages.insert(
        0,
        json!({
            "role": "system",
            "content": [{"type": "text", "text": instruction}]
        }),
    );
    true
}

/// Parses and validates one module `chat.response/v1` envelope (non-streaming).
pub fn decode_chat_response(bytes: &[u8]) -> Result<Value, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid chat response JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(CHAT_RESPONSE_SCHEMA) {
        return Err(protocol_error(format!(
            "chat response envelope is not {CHAT_RESPONSE_SCHEMA}"
        )));
    }
    Ok(value)
}

/// Parses and validates one module `chat.event/v1` envelope.
pub fn parse_chat_event(bytes: &[u8]) -> Result<Value, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid chat event JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(CHAT_EVENT_SCHEMA) {
        return Err(protocol_error(format!(
            "chat event envelope is not {CHAT_EVENT_SCHEMA}"
        )));
    }
    match value.get("type").and_then(Value::as_str) {
        Some(
            "start" | "text_delta" | "reasoning_delta" | "tool_call_start" | "tool_call_delta"
            | "usage" | "finish",
        ) => Ok(value),
        Some(other) => Err(protocol_error(format!("unknown chat event type `{other}`"))),
        None => Err(protocol_error("chat event is missing `type`")),
    }
}

fn sy_usage_from_json(value: &Value) -> SyUsage {
    let input = value
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = value
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = value
        .get("cached_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut usage = SyUsage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        total_tokens: Some(input + cached + output),
        ..SyUsage::default()
    };
    if cached > 0 {
        usage.cache = Some(Box::new(InputCacheUsage {
            cache_creation_1h_input_tokens: None,
            cached_input_tokens: Some(cached),
            cache_creation_input_tokens: None,
        }));
    }
    usage
}

fn stop_reason_from_token(token: &str) -> StopReason {
    match token {
        "length" => StopReason::MaxTokens,
        "tool_calls" => StopReason::ToolUse,
        "content_filter" => StopReason::ContentFilter,
        "error" => StopReason::Error,
        "stop" => StopReason::EndTurn,
        _ => StopReason::Unknown,
    }
}

fn content_from_normalized(blocks: &[Value]) -> Vec<ContentBlock> {
    blocks
        .iter()
        .filter_map(|block| match block.get("type").and_then(Value::as_str) {
            Some("text") => Some(ContentBlock::Text {
                text: block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            }),
            Some("tool_call") => Some(ContentBlock::ToolCall(ToolCall {
                id: block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                arguments: tools::parse_arguments(
                    block.get("arguments").and_then(Value::as_str).unwrap_or(""),
                ),
            })),
            _ => None,
        })
        .collect()
}

/// Encodes a normalized `chat.response/v1` into the client's wire format and re-emits the
/// request's top-level extensions on the response object (D103).
pub fn encode_chat_response(
    wire_format: WireFormat,
    canonical_model: &str,
    normalized: &Value,
    extensions: &Extensions,
) -> Result<Value, RouterError> {
    let format = switchyard_format(wire_format).ok_or_else(|| {
        RouterError::new(
            ErrorKind::Internal,
            format!("wire format {wire_format} is not a chat format"),
        )
    })?;
    let blocks = normalized
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let finish = normalized
        .get("finish_reason")
        .and_then(Value::as_str)
        .unwrap_or("stop");
    let usage = normalized.get("usage").cloned().unwrap_or(Value::Null);
    let response = AggLlmResponse {
        id: None,
        model: Some(canonical_model.to_string()),
        outputs: vec![switchyard_translation::ResponseOutput {
            role: Role::Assistant,
            content: content_from_normalized(&blocks),
            url_citations: Vec::new(),
            stop_reason: Some(stop_reason_from_token(finish)),
        }],
        usage: sy_usage_from_json(&usage),
        ..AggLlmResponse::default()
    };
    let output = engine()
        .encode_response(format, &response, policy())
        .map_err(|error| {
            RouterError::new(
                ErrorKind::Internal,
                format!("cannot encode chat response: {error}"),
            )
        })?;
    let mut body = output.body;
    if finish == "error" && wire_format == WireFormat::OpenaiChat {
        // Switchyard's buffered OpenAI encoder maps StopReason::Error to "stop"; the
        // normalized chat response enum includes "error" (provider-contract.md).
        if let Some(choice) = body
            .get_mut("choices")
            .and_then(|choices| choices.get_mut(0))
        {
            choice["finish_reason"] = Value::String("error".to_string());
        }
    }
    extensions::apply(&mut body, extensions);
    Ok(body)
}

/// Translates normalized `chat.event/v1` envelopes into the client's chat SSE frames, one
/// event at a time. The `start` event is synthesized by translation from the canonical
/// model name (a module-emitted `start` is ignored, D108); extensions are re-emitted on
/// every emitted chunk object (D108). Frames follow each wire format: OpenAI Chat
/// `data: <json>\n\n` + final `data: [DONE]\n\n`; OpenAI Responses and Anthropic Messages
/// `event: <type>\ndata: <json>\n\n` (no `[DONE]`).
pub struct ChatStreamEncoder {
    wire_format: WireFormat,
    format: FormatId,
    engine: TranslationEngine,
    state: StreamTranslationState,
    extensions: Extensions,
    canonical_model: String,
    started: bool,
    done: bool,
}

impl ChatStreamEncoder {
    pub fn new(wire_format: WireFormat, canonical_model: &str, extensions: Extensions) -> Self {
        let format = switchyard_format(wire_format)
            .unwrap_or_else(|| FormatId::known(SyWireFormat::OpenAiChat));
        let mut state = StreamTranslationState::default();
        state.target = Some(format.clone());
        state.target_model = Some(canonical_model.to_string());
        Self {
            wire_format,
            format,
            engine: TranslationEngine::default(),
            state,
            extensions,
            canonical_model: canonical_model.to_string(),
            started: false,
            done: false,
        }
    }

    /// Feeds one normalized event; returns the SSE bytes to write (may be empty).
    pub fn push(&mut self, event: &Value) -> Vec<u8> {
        if self.done {
            return Vec::new();
        }
        let mut frames = Vec::new();
        if !self.started {
            self.started = true;
            // Anthropic needs `message_start` before content; Responses turns this into
            // `response.created`; OpenAI Chat emits nothing for it.
            frames.extend(self.encode_chunk(LlmResponseChunk::MessageStart {
                id: None,
                model: Some(self.canonical_model.clone()),
            }));
        }
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "start" => {}
            "text_delta" => {
                let encoded = self.encode_chunk(LlmResponseChunk::TextDelta {
                    index: 0,
                    text: event
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                });
                frames.extend(encoded);
            }
            "reasoning_delta" => {
                let encoded = self.encode_chunk(LlmResponseChunk::ReasoningDelta {
                    index: 0,
                    text: event
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                });
                frames.extend(encoded);
            }
            "tool_call_start" => {
                let encoded = self.encode_chunk(LlmResponseChunk::ToolCallDelta {
                    index: event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize,
                    id: event.get("id").and_then(Value::as_str).map(str::to_string),
                    name: event
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    arguments_delta: None,
                });
                frames.extend(encoded);
            }
            "tool_call_delta" => {
                let encoded = self.encode_chunk(LlmResponseChunk::ToolCallDelta {
                    index: event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize,
                    id: None,
                    name: None,
                    arguments_delta: event
                        .get("arguments_delta")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
                frames.extend(encoded);
            }
            "usage" => {
                let encoded = self.encode_chunk(LlmResponseChunk::Usage(sy_usage_from_json(event)));
                frames.extend(encoded);
            }
            "finish" => {
                self.done = true;
                let reason = event
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("stop");
                if let Some(error) = event.get("error").filter(|error| !error.is_null()) {
                    let code = error.get("code").and_then(Value::as_str).unwrap_or("error");
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    frames.extend(self.error_frame(code, message));
                    return frames;
                }
                if reason == "error" {
                    frames.extend(self.error_frame("error", "provider stream failed"));
                    return frames;
                }
                let encoded = self.encode_chunk(LlmResponseChunk::MessageStop {
                    reason: Some(reason.to_string()),
                });
                frames.extend(encoded);
                if let Ok(events) = self
                    .engine
                    .finish_stream(&mut self.state, self.format.clone())
                {
                    for value in events {
                        frames.extend(self.frame_value(value));
                    }
                }
                if self.wire_format == WireFormat::OpenaiChat {
                    frames.extend_from_slice(b"data: [DONE]\n\n");
                }
            }
            _ => {}
        }
        frames
    }

    /// True after a `finish` event was fed.
    pub fn is_finished(&self) -> bool {
        self.done
    }

    /// The wire-format error event frame for an in-protocol error after commit (D67).
    pub fn error_frame(&self, code: &str, message: &str) -> Vec<u8> {
        let mut value = if self.wire_format == WireFormat::OpenaiResponses {
            json!({
                "type": "error",
                "code": code,
                "message": message,
                "param": null,
            })
        } else {
            crate::errors::mid_stream_error_body(self.wire_format, code, message)
        };
        extensions::apply(&mut value, &self.extensions);
        self.frame_value(value)
    }

    fn encode_chunk(&mut self, chunk: LlmResponseChunk) -> Vec<u8> {
        let event = LlmResponseStreamEvent::new(vec![chunk]);
        match self
            .engine
            .encode_stream_event(&mut self.state, self.format.clone(), event)
        {
            Ok(values) => {
                let mut out = Vec::new();
                for value in values {
                    out.extend(self.frame_value(value));
                }
                out
            }
            Err(_) => Vec::new(),
        }
    }

    /// Applies extensions and frames one JSON event value as SSE bytes for the target
    /// wire format.
    fn frame_value(&self, mut value: Value) -> Vec<u8> {
        extensions::apply(&mut value, &self.extensions);
        let mut out = Vec::new();
        match self.wire_format {
            WireFormat::OpenaiChat => {
                out.extend_from_slice(b"data: ");
            }
            _ => {
                let event = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("message");
                out.extend_from_slice(b"event: ");
                out.extend_from_slice(event.as_bytes());
                out.extend_from_slice(b"\ndata: ");
            }
        }
        out.extend_from_slice(
            serde_json::to_string(&value)
                .unwrap_or_else(|_| "{}".to_string())
                .as_bytes(),
        );
        out.extend_from_slice(b"\n\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_openai_chat_request_into_normalized_envelope() {
        let body = json!({
            "model": "test-chat",
            "messages": [
                {"role": "system", "content": "be brief"},
                {"role": "user", "content": "hi"}
            ],
            "max_tokens": 64,
            "temperature": 0.5,
            "stream": true,
            "custom_flag": {"keep": "me"},
            "nested": {"a": {"b": 1}}
        });
        let decoded = decode_chat_request(WireFormat::OpenaiChat, &body).unwrap();
        assert_eq!(decoded.model, "test-chat");
        assert!(decoded.stream);
        let normalized = &decoded.normalized;
        assert_eq!(normalized["schema"], "atomic-router.chat.request/v1");
        assert_eq!(normalized["model"], "test-chat");
        assert_eq!(normalized["messages"][0]["role"], "system");
        assert_eq!(normalized["messages"][1]["role"], "user");
        assert_eq!(normalized["messages"][1]["content"][0]["text"], "hi");
        assert_eq!(normalized["max_tokens"], 64);
        assert_eq!(normalized["temperature"], 0.5);
        assert_eq!(normalized["stream"], true);
        assert_eq!(
            normalized["extensions"],
            json!({"custom_flag": {"keep": "me"}, "nested": {"a": {"b": 1}}})
        );
        assert_eq!(
            decoded.extensions.get("custom_flag"),
            Some(&json!({"keep": "me"}))
        );
        assert!(!decoded.extensions.contains_key("model"));
    }

    #[test]
    fn missing_or_empty_model_is_invalid_request() {
        let error =
            decode_chat_request(WireFormat::OpenaiChat, &json!({"messages": []})).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.status, 400);
        let error = decode_chat_request(WireFormat::OpenaiChat, &json!({"model": ""})).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        let error = decode_chat_request(WireFormat::OpenaiChat, &json!("nope")).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
    }

    #[test]
    fn responses_input_accepts_string_and_array() {
        let as_string = json!({"model": "m", "input": "Say hi"});
        let decoded = decode_chat_request(WireFormat::OpenaiResponses, &as_string).unwrap();
        let messages = decoded.normalized["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"][0]["text"], "Say hi");

        let as_array = json!({
            "model": "m",
            "input": [
                {"role": "user", "content": [{"type": "input_text", "text": "Say hi"}]}
            ]
        });
        let decoded = decode_chat_request(WireFormat::OpenaiResponses, &as_array).unwrap();
        let messages = decoded.normalized["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"][0]["text"], "Say hi");
    }

    #[test]
    fn chat_shaped_body_to_responses_is_local_invalid_request() {
        let body = json!({
            "model": "m",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 16
        });
        let error = decode_chat_request(WireFormat::OpenaiResponses, &body).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");
        assert!(
            error
                .message
                .contains("`input` is required for /v1/responses")
                && error.message.contains("/v1/chat/completions"),
            "{}",
            error.message
        );
        assert_eq!(error.details, Some(json!({"field": "input"})));

        // Missing `input` and no `messages` still names `input`.
        let error =
            decode_chat_request(WireFormat::OpenaiResponses, &json!({"model": "m"})).unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "input"})));
        // Empty string/array input is rejected locally.
        let error = decode_chat_request(
            WireFormat::OpenaiResponses,
            &json!({"model": "m", "input": ""}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "input"})));
        let error = decode_chat_request(
            WireFormat::OpenaiResponses,
            &json!({"model": "m", "input": []}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "input"})));
        let error = decode_chat_request(
            WireFormat::OpenaiResponses,
            &json!({"model": "m", "input": 5}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "input"})));
    }

    #[test]
    fn required_fields_are_validated_for_chat_and_anthropic() {
        let error =
            decode_chat_request(WireFormat::OpenaiChat, &json!({"model": "m"})).unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "messages"})));
        let error = decode_chat_request(
            WireFormat::OpenaiChat,
            &json!({"model": "m", "messages": []}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "messages"})));
        let error = decode_chat_request(
            WireFormat::AnthropicMessages,
            &json!({"model": "m", "max_tokens": 16}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "messages"})));
        let error = decode_chat_request(
            WireFormat::AnthropicMessages,
            &json!({"model": "m", "messages": [{"role": "user", "content": "hi"}]}),
        )
        .unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "max_tokens"})));
        // Valid bodies still decode on every format.
        for (wire_format, body) in [
            (
                WireFormat::OpenaiChat,
                json!({"model": "m", "messages": [{"role": "user", "content": "hi"}]}),
            ),
            (
                WireFormat::OpenaiResponses,
                json!({"model": "m", "input": "hi"}),
            ),
            (
                WireFormat::AnthropicMessages,
                json!({"model": "m", "max_tokens": 16, "messages": [{"role": "user", "content": "hi"}]}),
            ),
        ] {
            assert!(
                decode_chat_request(wire_format, &body).is_ok(),
                "{wire_format:?}"
            );
        }
    }

    #[test]
    fn encodes_stream_frames_with_extensions_and_done() {
        let mut extensions = Extensions::new();
        extensions.insert("custom_flag".to_string(), json!("keep"));
        let mut encoder = ChatStreamEncoder::new(WireFormat::OpenaiChat, "canon", extensions);
        let a = encoder.push(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "text_delta", "text": "hel"
        }));
        let b = encoder.push(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "text_delta", "text": "lo"
        }));
        let usage = encoder.push(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "usage",
            "input_tokens": 2, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}
        }));
        let finish = encoder.push(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "finish", "reason": "stop"
        }));
        assert!(encoder.is_finished());
        let text_a = String::from_utf8(a).unwrap();
        let text_b = String::from_utf8(b).unwrap();
        assert!(text_a.starts_with("data: "));
        assert!(text_a.contains("\"content\":\"hel\""));
        assert!(text_a.contains("\"model\":\"canon\""));
        assert!(text_a.contains("\"custom_flag\":\"keep\""));
        assert!(text_b.contains("\"content\":\"lo\""));
        assert!(usage.is_empty());
        let finish = String::from_utf8(finish).unwrap();
        assert!(finish.contains("\"finish_reason\":\"stop\""));
        assert!(finish.contains("\"prompt_tokens\":2"));
        assert!(finish.ends_with("data: [DONE]\n\n"));
        assert!(finish.contains("\"custom_flag\":\"keep\""));
    }

    #[test]
    fn stream_error_finish_emits_error_envelope_and_no_done() {
        let mut encoder =
            ChatStreamEncoder::new(WireFormat::OpenaiChat, "canon", Extensions::new());
        let frame = encoder.push(&json!({
            "schema": "atomic-router.chat.event/v1",
            "type": "finish",
            "reason": "error",
            "error": {"code": "upstream_error", "message": "stream error"}
        }));
        let text = String::from_utf8(frame).unwrap();
        assert!(text.contains("\"code\":\"upstream_error\""));
        assert!(text.contains("\"message\":\"stream error\""));
        assert!(!text.contains("[DONE]"));
    }

    #[test]
    fn encodes_non_stream_response_in_openai_shape() {
        let response = json!({
            "schema": "atomic-router.chat.response/v1",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "hello"}]},
            "finish_reason": "stop",
            "usage": {"input_tokens": 1, "output_tokens": 1, "cached_input_tokens": 0, "measures": {}}
        });
        let mut extensions = Extensions::new();
        extensions.insert("custom_flag".to_string(), json!("keep"));
        let body =
            encode_chat_response(WireFormat::OpenaiChat, "canon", &response, &extensions).unwrap();
        assert_eq!(body["object"], "chat.completion");
        assert_eq!(body["model"], "canon");
        assert_eq!(body["choices"][0]["message"]["content"], "hello");
        assert_eq!(body["choices"][0]["finish_reason"], "stop");
        assert_eq!(body["usage"]["prompt_tokens"], 1);
        assert_eq!(body["usage"]["completion_tokens"], 1);
        assert_eq!(body["custom_flag"], "keep");
    }

    #[test]
    fn parse_chat_event_validates_schema_and_type() {
        assert!(
            parse_chat_event(
                br#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"x"}"#
            )
            .is_ok()
        );
        let error = parse_chat_event(br#"{"type":"text_delta"}"#).unwrap_err();
        assert_eq!(error.kind, ErrorKind::ChainExhausted);
        let error = parse_chat_event(br#"{"schema":"atomic-router.chat.event/v1","type":"nope"}"#)
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::ChainExhausted);
        assert!(decode_chat_response(br#"{"schema":"atomic-router.chat.response/v1"}"#).is_ok());
        assert!(decode_chat_response(br#"{"schema":"wrong"}"#).is_err());
    }

    #[test]
    fn injects_system_prompt_first_in_every_wire_format() {
        let instruction = "Router instruction.";
        let cases = [
            (
                WireFormat::OpenaiChat,
                json!({
                    "model": "m",
                    "messages": [
                        {"role": "system", "content": "be brief"},
                        {"role": "user", "content": "hi"}
                    ]
                }),
            ),
            (
                WireFormat::OpenaiResponses,
                json!({
                    "model": "m",
                    "instructions": "be brief",
                    "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}]
                }),
            ),
            (
                WireFormat::AnthropicMessages,
                json!({
                    "model": "m",
                    "max_tokens": 64,
                    "system": "be brief",
                    "messages": [{"role": "user", "content": "hi"}]
                }),
            ),
        ];
        for (wire_format, body) in cases {
            let mut normalized = decode_chat_request(wire_format, &body).unwrap().normalized;
            assert!(inject_system_prompt(&mut normalized, instruction));
            let messages = normalized["messages"].as_array().unwrap();
            assert_eq!(messages[0]["role"], "system", "{wire_format:?}");
            assert_eq!(
                messages[0]["content"][0]["text"], instruction,
                "{wire_format:?}"
            );
            assert_eq!(messages[1]["role"], "system", "{wire_format:?}");
            assert_eq!(
                messages[1]["content"][0]["text"], "be brief",
                "{wire_format:?}"
            );
            assert_eq!(messages[2]["role"], "user", "{wire_format:?}");
            assert_eq!(messages[2]["content"][0]["text"], "hi", "{wire_format:?}");
        }
    }

    #[test]
    fn injection_is_idempotent_and_respects_prefix() {
        let instruction = "Router instruction.";
        let mut normalized = json!({
            "messages": [
                {"role": "system", "content": [{"type": "text", "text": "be brief"}]},
                {"role": "user", "content": [{"type": "text", "text": "hi"}]}
            ]
        });
        assert!(inject_system_prompt(&mut normalized, instruction));
        assert!(!inject_system_prompt(&mut normalized, instruction));
        let messages = normalized["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[0]["content"][0]["text"], instruction);

        // A client request that already starts with the instruction (even with more text) is
        // left alone.
        let mut prefixed = json!({
            "messages": [
                {"role": "system", "content": [{"type": "text",
                    "text": format!("{instruction}\nExtra rules.")}]},
                {"role": "user", "content": [{"type": "text", "text": "hi"}]}
            ]
        });
        assert!(!inject_system_prompt(&mut prefixed, instruction));
        assert_eq!(prefixed["messages"].as_array().unwrap().len(), 2);

        // A client with no system message gets one at index 0.
        let mut no_system = json!({
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}]
        });
        assert!(inject_system_prompt(&mut no_system, instruction));
        let messages = no_system["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[1]["role"], "user");

        // The instruction is inserted verbatim (surrounding whitespace included).
        let mut verbatim = json!({
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}]
        });
        assert!(inject_system_prompt(
            &mut verbatim,
            "  Router instruction.  "
        ));
        assert_eq!(
            verbatim["messages"][0]["content"][0]["text"],
            "  Router instruction.  "
        );
        assert!(!inject_system_prompt(
            &mut verbatim,
            "  Router instruction.  "
        ));

        // Blank instructions and requests without messages are no-ops.
        assert!(!inject_system_prompt(&mut no_system, "   "));
        let mut no_messages = json!({});
        assert!(!inject_system_prompt(&mut no_messages, instruction));
    }

    #[test]
    fn model_reasoning_controls_land_in_extensions() {
        let cases = [
            (
                WireFormat::OpenaiChat,
                json!({
                    "model": "m",
                    "messages": [{"role": "user", "content": "hi"}],
                    "reasoning_effort": "none"
                }),
                "reasoning_effort",
                json!("none"),
            ),
            (
                WireFormat::OpenaiResponses,
                json!({
                    "model": "m",
                    "input": "hi",
                    "reasoning": {"effort": "low"}
                }),
                "reasoning",
                json!({"effort": "low"}),
            ),
            (
                WireFormat::AnthropicMessages,
                json!({
                    "model": "m",
                    "max_tokens": 16,
                    "messages": [{"role": "user", "content": "hi"}],
                    "thinking": {"type": "enabled", "budget_tokens": 1024}
                }),
                "thinking",
                json!({"type": "enabled", "budget_tokens": 1024}),
            ),
        ];
        for (wire_format, body, key, value) in cases {
            let decoded = decode_chat_request(wire_format, &body).unwrap();
            assert_eq!(
                decoded.normalized["extensions"][key], value,
                "{wire_format:?} should keep `{key}` as an extension"
            );
            assert!(
                decoded.normalized.get(key).is_none(),
                "{wire_format:?} must not emit a normalized `{key}` field"
            );
            assert!(!decoded.stream);
        }
    }
}
