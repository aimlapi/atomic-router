//! Decisions wire format (Typesafe Decisions API, D92): request/response ↔ the normalized
//! `atomic-router.decision.request/v1` / `atomic-router.decision.response/v1` envelopes.
//! The wire request carries `model`; the module payload does not (data-shapes §5).

use atomic_router_shared::error::{ErrorKind, RouterError};
use serde_json::{Map, Value};

use crate::chat::protocol_error;
use crate::extensions::{self, Extensions};

pub const DECISION_REQUEST_SCHEMA: &str = "atomic-router.decision.request/v1";
pub const DECISION_RESPONSE_SCHEMA: &str = "atomic-router.decision.response/v1";

/// Top-level fields of the client `/v1/decisions` request; every other field is an
/// extension (D88, D92, D150).
pub const DECISION_TOP_LEVEL: &[&str] = &["model", "state", "questions", "assets"];

/// The decoded client decision request.
#[derive(Debug, Clone)]
pub struct DecodedDecision {
    /// The normalized `atomic-router.decision.request/v1` envelope (no `model`).
    pub normalized: Value,
    /// The requested model name as the client sent it.
    pub model: String,
    /// Unknown top-level client fields kept for response re-emission (D103).
    pub extensions: Extensions,
}

/// Decodes a `/v1/decisions` body: `{model, state, questions, assets?}`. Missing/empty
/// `model` → 400 `invalid_request`; `state`, `questions` and non-empty `assets` pass
/// through verbatim (D150).
pub fn decode_decision_request(body: &Value) -> Result<DecodedDecision, RouterError> {
    let object = body.as_object().ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            "decision request body must be a JSON object",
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
    let extensions = extensions::extract(DECISION_TOP_LEVEL, object);
    let mut normalized = Map::new();
    normalized.insert(
        "schema".to_string(),
        Value::String(DECISION_REQUEST_SCHEMA.to_string()),
    );
    normalized.insert(
        "state".to_string(),
        object.get("state").cloned().unwrap_or(Value::Null),
    );
    normalized.insert(
        "questions".to_string(),
        object
            .get("questions")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new())),
    );
    if let Some(assets) = object.get("assets")
        && !assets.is_null()
        && !assets.as_object().is_some_and(|assets| assets.is_empty())
    {
        normalized.insert("assets".to_string(), assets.clone());
    }
    if !extensions.is_empty() {
        normalized.insert("extensions".to_string(), Value::Object(extensions.clone()));
    }
    Ok(DecodedDecision {
        normalized: Value::Object(normalized),
        model,
        extensions,
    })
}

/// Parses and validates one module `atomic-router.decision.response/v1` envelope.
pub fn decode_decision_response(bytes: &[u8]) -> Result<Value, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid decision response JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(DECISION_RESPONSE_SCHEMA) {
        return Err(protocol_error(format!(
            "decision response envelope is not {DECISION_RESPONSE_SCHEMA}"
        )));
    }
    Ok(value)
}

/// Encodes the normalized response as the client wire shape: the envelope with `schema`
/// stripped (D92) and the request's top-level extensions re-emitted (D103).
pub fn encode_decision_response(normalized: &Value, extensions: &Extensions) -> Value {
    let mut body = normalized.clone();
    if let Some(object) = body.as_object_mut() {
        object.remove("schema");
    }
    extensions::apply(&mut body, extensions);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_drops_model_and_keeps_extensions() {
        let body = json!({
            "model": "test-decide",
            "state": {"x": 1},
            "questions": [{"id": "q1", "prompt": "p?", "options": [{"value": "a"}]}],
            "extra": {"k": 2},
        });
        let decoded = decode_decision_request(&body).unwrap();
        assert_eq!(decoded.model, "test-decide");
        assert_eq!(decoded.normalized["schema"], DECISION_REQUEST_SCHEMA);
        assert!(decoded.normalized.get("model").is_none());
        assert_eq!(decoded.normalized["state"], json!({"x": 1}));
        assert_eq!(decoded.normalized["extensions"], json!({"extra": {"k": 2}}));
    }

    #[test]
    fn missing_model_is_invalid_request() {
        let error = decode_decision_request(&json!({"state": {}})).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.details, Some(json!({"field": "model"})));
    }

    #[test]
    fn assets_are_top_level_and_omitted_when_empty() {
        let body = json!({
            "model": "jev-latest",
            "state": "hello",
            "questions": [
                {"id": "q1", "type": "noul", "prompt": "yes?", "criteria": {"true": "y", "false": "n"}},
                {"id": "q2", "type": "score", "prompt": "how?", "criteria": ["a", "b"]},
                {"id": "q3", "type": "box", "prompt": "where?"}
            ],
            "assets": {"img": {"mime": "image/png", "data_base64": "AA=="}},
            "extra": true,
        });
        let decoded = decode_decision_request(&body).unwrap();
        assert_eq!(
            decoded.normalized["assets"],
            json!({"img": {"mime": "image/png", "data_base64": "AA=="}})
        );
        assert!(decoded.normalized.get("model").is_none());
        assert!(decoded.normalized["extensions"].get("assets").is_none());
        assert_eq!(decoded.normalized["extensions"], json!({"extra": true}));
        assert_eq!(decoded.normalized["questions"][0]["type"], "noul");
        assert_eq!(decoded.normalized["questions"][1]["type"], "score");
        assert_eq!(decoded.normalized["questions"][2]["type"], "box");

        let empty = json!({"model": "jev-latest", "state": "x", "questions": [], "assets": {}});
        let decoded = decode_decision_request(&empty).unwrap();
        assert!(decoded.normalized.get("assets").is_none());

        let absent = json!({"model": "jev-latest", "state": "x", "questions": []});
        let decoded = decode_decision_request(&absent).unwrap();
        assert!(decoded.normalized.get("assets").is_none());
        assert!(decoded.normalized.get("extensions").is_none());
    }

    #[test]
    fn response_strips_schema_and_reapplies_extensions() {
        let normalized = json!({
            "schema": DECISION_RESPONSE_SCHEMA,
            "answers": [],
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"requests": 1}},
        });
        let mut extensions = Extensions::new();
        extensions.insert("extra".to_string(), json!(true));
        let body = encode_decision_response(&normalized, &extensions);
        assert!(body.get("schema").is_none());
        assert_eq!(body["extra"], true);
        assert_eq!(body["usage"]["measures"]["requests"], 1);
    }
}
