//! OpenRouter chat wire for the Jobs API (chat completions, one request per LLM tool).
//!
//! Request: `POST {llm_base_url}/chat/completions` with `{model, messages, max_tokens,
//! temperature, response_format?}`. Response parsing handles string and array content,
//! `usage.cost` (USD) and OpenRouter error envelopes `{error:{code,message}}` on any HTTP
//! status. LLM JSON output parsing accepts plain JSON, ``` fences and prose around them.

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use serde_json::{Map, Value, json};

use crate::{ProviderError, provider_error, truncate};

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Usage {
    pub(crate) input_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
    pub(crate) cost_usd: Option<f64>,
}

impl Usage {
    pub(crate) fn cost(&self) -> Option<f64> {
        self.cost_usd
            .filter(|cost| cost.is_finite() && *cost >= 0.0)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ChatResult {
    pub(crate) content: String,
    pub(crate) usage: Usage,
    pub(crate) finish_reason: Option<String>,
    pub(crate) model: Option<String>,
}

pub(crate) fn chat_url(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim_end_matches('/'))
}

pub(crate) fn chat_body(
    model: &str,
    max_tokens: u32,
    system: &str,
    user: &str,
    json_mode: bool,
) -> Value {
    let mut body = Map::new();
    body.insert("model".to_string(), json!(model));
    body.insert(
        "messages".to_string(),
        json!([
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ]),
    );
    body.insert("max_tokens".to_string(), json!(max_tokens));
    body.insert("temperature".to_string(), json!(0.2));
    if json_mode {
        body.insert(
            "response_format".to_string(),
            json!({"type": "json_object"}),
        );
    }
    Value::Object(body)
}

pub(crate) fn chat_http_request(
    base_url: &str,
    api_key: &str,
    body: &Value,
) -> Result<host_api::HttpRequest, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    Ok(host_api::HttpRequest {
        method: "POST".to_string(),
        url: chat_url(base_url),
        headers: vec![
            ("authorization".to_string(), format!("Bearer {api_key}")),
            ("accept".to_string(), "application/json".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ],
        body: Some(bytes),
    })
}

fn extract_error(value: &Value) -> (String, String) {
    let mut code = String::new();
    let mut message = String::new();
    if let Some(Value::Object(object)) = value.get("error") {
        match object.get("code") {
            Some(Value::String(found)) if !found.trim().is_empty() => {
                code = found.trim().to_string()
            }
            Some(Value::Number(found)) => code = found.to_string(),
            _ => {}
        }
        if code.is_empty()
            && let Some(found) = object
                .get("type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|kind| !kind.is_empty())
        {
            code = found.to_string();
        }
        if let Some(found) = object
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty())
        {
            message = found.to_string();
        } else if let Some(found) = object
            .get("detail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|detail| !detail.is_empty())
        {
            message = found.to_string();
        }
    } else if let Some(Value::String(text)) = value.get("error")
        && !text.trim().is_empty()
    {
        message = text.trim().to_string();
    }
    if message.is_empty()
        && let Some(found) = value
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty())
    {
        message = found.to_string();
    }
    if message.is_empty()
        && let Some(found) = value
            .get("detail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|detail| !detail.is_empty())
    {
        message = found.to_string();
    }
    (code, message)
}

/// Maps an OpenRouter error envelope `{error:{code,message}}` (or a bare error string /
/// message) to `provider-error {status, code, message}`. A numeric `error.code` in
/// 100–599 is the real status; otherwise the HTTP status is used, and a 2xx body carrying
/// an error becomes 502.
pub(crate) fn openrouter_error(http_status: u16, value: &Value) -> ProviderError {
    let (code, message) = extract_error(value);
    let mut status = http_status;
    if let Some(Value::Object(object)) = value.get("error") {
        match object.get("code") {
            Some(Value::Number(number)) => {
                if let Some(found) = number.as_u64()
                    && (100..=599).contains(&found)
                {
                    status = found as u16;
                }
            }
            Some(Value::String(text)) => {
                if let Ok(found) = text.trim().parse::<u16>()
                    && (100..=599).contains(&found)
                {
                    status = found;
                }
            }
            _ => {}
        }
    }
    if !(100..=599).contains(&status) || status < 400 && value.get("error").is_some() {
        // A 2xx body carrying an error has no HTTP status of its own — surface it as 502
        // unless the error code named a real one above.
        if status < 400 {
            status = 502;
        }
    }
    let code = if code.is_empty() {
        "upstream_error".to_string()
    } else {
        code
    };
    let message = if message.is_empty() {
        format!("OpenRouter returned HTTP {http_status}")
    } else {
        truncate(&message, 500)
    };
    ProviderError {
        status,
        code,
        message,
    }
}

pub(crate) fn openrouter_http_error(status: u16, body: &[u8]) -> ProviderError {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        let (_, message) = extract_error(&value);
        if value.get("error").is_some() || !message.is_empty() {
            let mut error = openrouter_error(status, &value);
            if error.code == "upstream_error"
                && error.message == format!("OpenRouter returned HTTP {status}")
            {
                error.message = truncate(&message, 500);
            }
            return error;
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    let message = if text.is_empty() {
        format!("OpenRouter returned HTTP {status}")
    } else {
        truncate(&text, 500)
    };
    provider_error(status, "upstream_error", message)
}

fn content_of(value: &Value) -> String {
    let Some(content) = value.pointer("/choices/0/message/content") else {
        return String::new();
    };
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.as_str() {
                    out.push_str(text);
                } else if let Some(text) = part.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn parse_usage(value: &Value) -> Usage {
    let Some(usage) = value.get("usage") else {
        return Usage::default();
    };
    let number = |key: &str| usage.get(key).and_then(Value::as_u64);
    Usage {
        input_tokens: number("prompt_tokens").or_else(|| number("input_tokens")),
        output_tokens: number("completion_tokens").or_else(|| number("output_tokens")),
        cost_usd: usage
            .get("cost")
            .and_then(Value::as_f64)
            .filter(|cost| cost.is_finite() && *cost >= 0.0),
    }
}

pub(crate) fn parse_chat_response(status: u16, body: &[u8]) -> Result<ChatResult, ProviderError> {
    if !(200..=299).contains(&status) {
        return Err(openrouter_http_error(status, body));
    }
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("OpenRouter returned invalid JSON: {error}"),
        )
    })?;
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(openrouter_error(status, &value));
    }
    Ok(ChatResult {
        content: content_of(&value),
        usage: parse_usage(&value),
        finish_reason: value
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .map(str::to_string),
        model: value
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Every fenced code block body (text between triple backticks), in order.
fn fenced_blocks(text: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after = &rest[open + 3..];
        let Some(close) = after.find("```") else {
            break;
        };
        blocks.push(&after[..close]);
        rest = &after[close + 3..];
    }
    blocks
}

/// Drops a leading language tag line from a fenced block body (`json\n{...}` → `{...}`).
fn strip_language_line(block: &str) -> &str {
    let trimmed = block.trim();
    if let Some((first, rest)) = trimmed.split_once('\n')
        && !first.trim().is_empty()
        && first
            .trim()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
    {
        return rest.trim();
    }
    trimmed
}

fn json_slice(text: &str) -> Option<&str> {
    let start = text.find(['{', '['])?;
    let end = text.rfind(['}', ']'])?;
    if end <= start {
        return None;
    }
    Some(&text[start..=end])
}

/// Parses an LLM JSON answer: plain JSON, a ```json fence, any fenced block, or the first
/// `{…}` / `[…]` slice inside prose. Fails `{502, "llm_bad_output"}`.
pub(crate) fn parse_json_output(content: &str) -> Result<Value, ProviderError> {
    let trimmed = content.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Ok(value);
    }
    for block in fenced_blocks(trimmed) {
        if let Ok(value) = serde_json::from_str::<Value>(strip_language_line(block)) {
            return Ok(value);
        }
    }
    if let Some(slice) = json_slice(trimmed)
        && let Ok(value) = serde_json::from_str::<Value>(slice)
    {
        return Ok(value);
    }
    Err(provider_error(
        502,
        "llm_bad_output",
        format!("LLM output is not valid JSON: {}", truncate(trimmed, 200)),
    ))
}

/// Turns a ```markdown-fenced answer into plain text; leaves unfenced text untouched.
pub(crate) fn strip_markdown_fence(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.starts_with("```")
        && let Some(block) = fenced_blocks(trimmed).into_iter().next()
    {
        return strip_language_line(block).trim().to_string();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(body: &Value) -> Result<ChatResult, ProviderError> {
        parse_chat_response(200, &serde_json::to_vec(body).expect("json"))
    }

    #[test]
    fn chat_url_and_body_are_well_formed() {
        assert_eq!(
            chat_url("https://openrouter.ai/api/v1"),
            "https://openrouter.ai/api/v1/chat/completions"
        );
        assert_eq!(
            chat_url("https://openrouter.ai/api/v1/"),
            "https://openrouter.ai/api/v1/chat/completions"
        );
        let body = chat_body(
            "deepseek/deepseek-v4.1-flash-1214",
            1200,
            "sys",
            "usr",
            true,
        );
        assert_eq!(body["model"], "deepseek/deepseek-v4.1-flash-1214");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "sys");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "usr");
        assert_eq!(body["max_tokens"], 1200);
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["response_format"], json!({"type": "json_object"}));
        let plain = chat_body("m", 16, "s", "u", false);
        assert!(plain.get("response_format").is_none());
    }

    #[test]
    fn chat_http_request_carries_bearer_and_json_headers() {
        let body = chat_body("m", 16, "s", "u", true);
        let request =
            chat_http_request("https://example.test/v1/", "secret-key", &body).expect("req");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://example.test/v1/chat/completions");
        assert!(
            request
                .headers
                .contains(&("authorization".to_string(), "Bearer secret-key".to_string()))
        );
        assert!(
            request
                .headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        let sent: Value =
            serde_json::from_slice(request.body.as_deref().expect("body")).expect("json");
        assert_eq!(sent["model"], "m");
    }

    #[test]
    fn parses_content_usage_cost_and_finish() {
        let result = parse(&json!({
            "id": "gen-1",
            "model": "deepseek/deepseek-v4.1-flash-1214",
            "choices": [{"message": {"role": "assistant", "content": "{\"ok\":true}"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 37, "completion_tokens": 3, "total_tokens": 40, "cost": 0.00000104}
        }))
        .expect("chat");
        assert_eq!(result.content, "{\"ok\":true}");
        assert_eq!(result.finish_reason.as_deref(), Some("stop"));
        assert_eq!(
            result.model.as_deref(),
            Some("deepseek/deepseek-v4.1-flash-1214")
        );
        assert_eq!(result.usage.input_tokens, Some(37));
        assert_eq!(result.usage.output_tokens, Some(3));
        assert_eq!(result.usage.cost(), Some(0.00000104));

        let parts = parse(&json!({
            "choices": [{"message": {"content": [{"type": "text", "text": "a"}, {"text": "b"}, "c"]}}]
        }))
        .expect("parts");
        assert_eq!(parts.content, "abc");
        assert_eq!(parts.usage.cost(), None);

        let null_content =
            parse(&json!({"choices": [{"message": {"content": null}, "finish_reason": "length"}]}))
                .expect("null content is still a response");
        assert!(null_content.content.is_empty());
        assert_eq!(null_content.finish_reason.as_deref(), Some("length"));
    }

    #[test]
    fn maps_openrouter_error_envelopes_to_provider_errors() {
        let error = parse_chat_response(
            429,
            br#"{"error":{"message":"Provider returned error","code":429,"metadata":{"provider_name":"Decart"}}}"#,
        )
        .expect_err("429");
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "429");
        assert_eq!(error.message, "Provider returned error");

        let error = parse_chat_response(
            401,
            br#"{"error":{"message":"No auth credentials found","code":401}}"#,
        )
        .expect_err("401");
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "401");
        assert_eq!(error.message, "No auth credentials found");

        let error = parse_chat_response(
            400,
            br#"{"error":{"message":"bad model","type":"invalid_request"}}"#,
        )
        .expect_err("typed");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.message, "bad model");

        // A 200 body carrying an error envelope maps to 502 and the error's code.
        let error = parse_chat_response(
            200,
            br#"{"error":{"code":"upstream_timeout","message":"boom"}}"#,
        )
        .expect_err("200 error");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_timeout");
        assert_eq!(error.message, "boom");

        // Non-JSON body: truncated text message with the HTTP status.
        let error = parse_chat_response(503, b"  service   unavailable ").expect_err("text");
        assert_eq!(error.status, 503);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "service   unavailable");

        let error = parse_chat_response(200, b"not json").expect_err("bad json");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("invalid JSON"));
    }

    #[test]
    fn parses_plain_fenced_and_prose_wrapped_json() {
        assert_eq!(
            parse_json_output("{\"a\":1}").expect("plain"),
            json!({"a": 1})
        );
        assert_eq!(
            parse_json_output("```json\n{\"a\":2}\n```").expect("fenced"),
            json!({"a": 2})
        );
        assert_eq!(
            parse_json_output("```\n[1,2,3]\n```").expect("no lang"),
            json!([1, 2, 3])
        );
        assert_eq!(
            parse_json_output("Here is the answer:\n```json\n{\"a\":3}\n```\nThanks!")
                .expect("prose"),
            json!({"a": 3})
        );
        assert_eq!(
            parse_json_output("Sure: {\"a\":4} hope that helps").expect("slice"),
            json!({"a": 4})
        );
        let error = parse_json_output("no json here").expect_err("invalid");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "llm_bad_output");
        assert!(error.message.contains("no json here"));
    }

    #[test]
    fn strips_markdown_fences() {
        assert_eq!(strip_markdown_fence("# Hi\n\nBody"), "# Hi\n\nBody");
        assert_eq!(
            strip_markdown_fence("```markdown\n# Hi\n\nBody\n```"),
            "# Hi\n\nBody"
        );
        assert_eq!(strip_markdown_fence("```\n# Hi\n```"), "# Hi");
        assert_eq!(strip_markdown_fence("  ```text\nplain\n```  "), "plain");
    }
}
