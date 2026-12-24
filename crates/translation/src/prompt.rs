//! Prompt-size estimates and request text for draft matching (D140). Estimates are
//! `ceil(serialized JSON chars / 4)` — a heuristic, not an upstream tokenizer count.

use serde_json::Value;

/// Rough token estimate of one JSON value: `ceil(serialized chars / 4)`.
pub fn estimate_prompt_tokens(value: &Value) -> u64 {
    let serialized = serde_json::to_string(value).unwrap_or_default();
    serialized.chars().count().div_ceil(4) as u64
}

/// Lowercased semantic text of the client messages — the haystack for
/// `[tools] merge = "matching"`. Only message text, `text` blocks, tool-result content,
/// tool-call names and tool-call arguments/input are collected; structural strings
/// (`role`, `type`, `id`, `tool_call_id`, media types, URLs) are skipped so a content block
/// `{"type":"image"}` does not by itself match an `image`-tagged entry.
pub fn request_text(request: &Value) -> String {
    fn all_strings(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => {
                out.push_str(text);
                out.push(' ');
            }
            Value::Array(items) => {
                for item in items {
                    all_strings(item, out);
                }
            }
            Value::Object(map) => {
                for value in map.values() {
                    all_strings(value, out);
                }
            }
            _ => {}
        }
    }
    fn collect(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => {
                out.push_str(text);
                out.push(' ');
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, out);
                }
            }
            Value::Object(map) => {
                for (key, value) in map {
                    match key.as_str() {
                        "content" | "text" | "result" | "name" => collect(value, out),
                        "arguments" | "input" => all_strings(value, out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    if let Some(messages) = request.get("messages") {
        collect(messages, &mut out);
    }
    out.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn estimate_is_serialized_chars_over_four() {
        assert_eq!(estimate_prompt_tokens(&json!("hi")), 1); // "\"hi\"" = 4 chars
        assert_eq!(estimate_prompt_tokens(&json!("hello")), 2); // 7 chars → 2
        assert_eq!(estimate_prompt_tokens(&json!({"a": 1})), 2); // 8 chars → 2
    }

    #[test]
    fn request_text_collects_message_strings_only() {
        let request = json!({
            "model": "image-model",
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": "Make an IMAGE"}]}
            ]
        });
        let text = request_text(&request);
        assert!(text.contains("make an image"), "{text}");
        assert!(
            !text.contains("image-model"),
            "non-message fields excluded: {text}"
        );
    }
}
