//! Error mapping per wire format: listener envelopes and mid-stream error events
//! (data-shapes §4, D67, D81).

use atomic_router_shared::error::RouterError;
use atomic_router_shared::surface::WireFormat;
use serde_json::{Value, json};

/// The listener error envelope for a wire format.
pub fn error_body(wire_format: WireFormat, error: &RouterError) -> Value {
    match wire_format {
        WireFormat::AnthropicMessages => {
            let mut body = error.anthropic_envelope();
            // D248: Anthropic 504 maps to `timeout_error` (data-shapes §4).
            if error.status == 504 {
                body["error"]["type"] = json!("timeout_error");
            }
            body
        }
        WireFormat::Decisions => error.decisions_envelope(),
        _ => error.openai_envelope(),
    }
}

/// The in-protocol error event body after commit (D67): OpenAI Chat/Responses carry the
/// OpenAI error envelope, Anthropic its error event, Decisions its envelope.
pub fn mid_stream_error_body(wire_format: WireFormat, code: &str, message: &str) -> Value {
    match wire_format {
        WireFormat::AnthropicMessages => json!({
            "type": "error",
            "error": { "type": "api_error", "message": message }
        }),
        WireFormat::Decisions => json!({
            "error": { "code": code, "message": message }
        }),
        _ => json!({
            "error": { "message": message, "type": code, "param": null, "code": code }
        }),
    }
}

/// The exact in-protocol error SSE frame for a wire format (D248, data-shapes §4):
/// Chat `data: {"error":{…}}\n\n`, Responses `event: error\ndata: {"type":"error",…}\n\n`,
/// Anthropic `event: error\ndata: {"type":"error","error":{…}}\n\n`.
pub fn stream_error_frame(wire_format: WireFormat, code: &str, message: &str) -> Vec<u8> {
    let mut value = if wire_format == WireFormat::OpenaiResponses {
        json!({
            "type": "error",
            "code": code,
            "message": message,
            "param": null,
        })
    } else {
        mid_stream_error_body(wire_format, code, message)
    };
    if wire_format != WireFormat::OpenaiChat && wire_format != WireFormat::Decisions {
        value["type"] = json!("error");
    }
    let mut out = Vec::new();
    match wire_format {
        WireFormat::OpenaiChat => out.extend_from_slice(b"data: "),
        _ => {
            let event = value.get("type").and_then(Value::as_str).unwrap_or("error");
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

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::error::ErrorKind;

    #[test]
    fn anthropic_504_maps_to_timeout_error() {
        let error = RouterError::new(ErrorKind::Timeout, "timed out");
        assert_eq!(error.status, 504);
        let body = error_body(WireFormat::AnthropicMessages, &error);
        assert_eq!(body["error"]["type"], "timeout_error");
    }

    #[test]
    fn stream_error_frames_are_format_specific() {
        let chat = stream_error_frame(WireFormat::OpenaiChat, "timeout", "boom");
        assert!(
            chat.starts_with(b"data: "),
            "{:?}",
            String::from_utf8_lossy(&chat)
        );
        let chat_json: Value =
            serde_json::from_slice(&chat[b"data: ".len()..chat.len() - 2]).unwrap();
        assert_eq!(chat_json["error"]["code"], "timeout");
        assert_eq!(chat_json["error"]["type"], "timeout");
        let responses = stream_error_frame(WireFormat::OpenaiResponses, "timeout", "boom");
        assert!(responses.starts_with(b"event: error\ndata: "));
        let anthropic = stream_error_frame(WireFormat::AnthropicMessages, "timeout", "boom");
        assert!(anthropic.starts_with(b"event: error\ndata: "));
        let json: Value =
            serde_json::from_slice(&anthropic[b"event: error\ndata: ".len()..anthropic.len() - 2])
                .unwrap();
        assert_eq!(json["type"], "error");
        assert_eq!(json["error"]["type"], "api_error");
    }
}
