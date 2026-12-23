//! Unknown top-level client fields: captured into the normalized request's `extensions`
//! and re-emitted on the response to the same request (D60, D88, D103, D108).

use atomic_router_shared::surface::WireFormat;
use serde_json::{Map, Value};

/// Extension fields: unknown top-level client fields, verbatim.
pub type Extensions = Map<String, Value>;

/// Top-level fields of an OpenAI Chat Completions request (the wire format's own keys;
/// every other top-level field becomes an extension). Model-specific reasoning controls
/// (`reasoning_effort`, Responses `reasoning`, Anthropic `thinking`) are deliberately NOT
/// listed: the normalized chat schema has no reasoning field, so they travel as
/// pass-through `extensions` (D118).
pub const OPENAI_CHAT_TOP_LEVEL: &[&str] = &[
    "model",
    "messages",
    "tools",
    "tool_choice",
    "max_tokens",
    "max_completion_tokens",
    "temperature",
    "top_p",
    "n",
    "stop",
    "stream",
    "stream_options",
    "presence_penalty",
    "frequency_penalty",
    "seed",
    "response_format",
    "user",
    "parallel_tool_calls",
    "function_call",
    "functions",
    "logit_bias",
    "logprobs",
    "top_logprobs",
    "store",
    "metadata",
    "service_tier",
    "modalities",
    "audio",
    "prediction",
    "verbosity",
    "web_search_options",
    "prompt_cache_key",
    "safety_identifier",
];

/// Top-level fields of an OpenAI Responses request.
pub const OPENAI_RESPONSES_TOP_LEVEL: &[&str] = &[
    "model",
    "input",
    "instructions",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "max_output_tokens",
    "max_tokens",
    "temperature",
    "top_p",
    "stream",
    "stream_options",
    "store",
    "metadata",
    "previous_response_id",
    "text",
    "truncation",
    "user",
    "service_tier",
    "include",
    "background",
    "prompt",
    "safety_identifier",
    "prompt_cache_key",
    "top_logprobs",
    "conversation",
    "context_management",
    "max_tool_calls",
];

/// Top-level fields of an Anthropic Messages request.
pub const ANTHROPIC_MESSAGES_TOP_LEVEL: &[&str] = &[
    "model",
    "messages",
    "system",
    "tools",
    "tool_choice",
    "max_tokens",
    "stop_sequences",
    "temperature",
    "top_p",
    "top_k",
    "output_config",
    "output_format",
    "stream",
    "metadata",
    "service_tier",
    "container",
    "mcp_servers",
    "context_management",
    "betas",
    "cache_control",
];

/// The wire format's own top-level request keys; every other key becomes an extension.
pub fn known_top_level(wire_format: WireFormat) -> &'static [&'static str] {
    match wire_format {
        WireFormat::OpenaiResponses => OPENAI_RESPONSES_TOP_LEVEL,
        WireFormat::AnthropicMessages => ANTHROPIC_MESSAGES_TOP_LEVEL,
        _ => OPENAI_CHAT_TOP_LEVEL,
    }
}

/// Extracts the unknown top-level fields of `body` (keys not in `known`).
pub fn extract(known: &[&str], body: &Map<String, Value>) -> Extensions {
    body.iter()
        .filter(|(key, _)| !known.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Re-emits `extensions` on a response or stream event object without overwriting the
/// normalized fields. Nested unknowns are dropped (D103).
pub fn apply(target: &mut Value, extensions: &Extensions) {
    if extensions.is_empty() {
        return;
    }
    if let Some(object) = target.as_object_mut() {
        for (key, value) in extensions {
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
}
