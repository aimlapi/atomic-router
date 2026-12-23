//! Error mapping per wire format: listener envelopes and mid-stream error events
//! (data-shapes §4, D67, D81).

use atomic_router_shared::error::RouterError;
use atomic_router_shared::surface::WireFormat;
use serde_json::{Value, json};

/// The listener error envelope for a wire format.
pub fn error_body(wire_format: WireFormat, error: &RouterError) -> Value {
    match wire_format {
        WireFormat::AnthropicMessages => error.anthropic_envelope(),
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
