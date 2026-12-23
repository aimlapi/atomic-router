//! Unknown top-level client fields: captured into the normalized request's `extensions`
//! and re-emitted on the response to the same request (D60, D88, D103, D108).

use serde_json::{Map, Value};

/// Extension fields: unknown top-level client fields, verbatim.
pub type Extensions = Map<String, Value>;

/// Top-level fields of an OpenAI Chat Completions request (the wire format's own keys;
/// every other top-level field becomes an extension).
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
    "reasoning_effort",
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
