//! OpenAI embeddings wire format: request/response ↔ the normalized
//! `atomic-router.embedding.request/v1` / `atomic-router.embedding.response/v1` envelopes.

use atomic_router_shared::error::{ErrorKind, RouterError};
use serde_json::{Map, Value, json};

use crate::chat::protocol_error;
use crate::extensions::{self, Extensions};

pub const EMBEDDING_REQUEST_SCHEMA: &str = "atomic-router.embedding.request/v1";
pub const EMBEDDING_RESPONSE_SCHEMA: &str = "atomic-router.embedding.response/v1";

/// Top-level fields of an OpenAI embeddings request; every other field is an extension.
pub const EMBEDDING_TOP_LEVEL: &[&str] =
    &["model", "input", "dimensions", "encoding_format", "user"];

/// The decoded client embeddings request.
#[derive(Debug, Clone)]
pub struct DecodedEmbedding {
    /// The normalized `atomic-router.embedding.request/v1` envelope (no `model`).
    pub normalized: Value,
    /// The requested model name as the client sent it.
    pub model: String,
    /// Unknown top-level client fields kept for response re-emission (D103).
    pub extensions: Extensions,
}

/// Decodes a `/v1/embeddings` body: a string `input` is normalized to a one-element array;
/// an array passes through verbatim. Missing/empty `model` or a missing/invalid `input`
/// is 400 `invalid_request`.
pub fn decode_embedding_request(body: &Value) -> Result<DecodedEmbedding, RouterError> {
    let object = body.as_object().ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            "embedding request body must be a JSON object",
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
    let input = match object.get("input") {
        Some(Value::String(text)) => vec![Value::String(text.clone())],
        Some(Value::Array(items)) => items.clone(),
        Some(_) => {
            return Err(RouterError::new(
                ErrorKind::InvalidRequest,
                "`input` must be a string or an array",
            )
            .with_field("input"));
        }
        None => {
            return Err(
                RouterError::new(ErrorKind::InvalidRequest, "missing `input`").with_field("input"),
            );
        }
    };
    let extensions = extensions::extract(EMBEDDING_TOP_LEVEL, object);
    let mut normalized = Map::new();
    normalized.insert(
        "schema".to_string(),
        Value::String(EMBEDDING_REQUEST_SCHEMA.to_string()),
    );
    normalized.insert("input".to_string(), Value::Array(input));
    normalized.insert(
        "dimensions".to_string(),
        object.get("dimensions").cloned().unwrap_or(Value::Null),
    );
    if !extensions.is_empty() {
        normalized.insert("extensions".to_string(), Value::Object(extensions.clone()));
    }
    Ok(DecodedEmbedding {
        normalized: Value::Object(normalized),
        model,
        extensions,
    })
}

/// Parses and validates one module `atomic-router.embedding.response/v1` envelope.
pub fn decode_embedding_response(bytes: &[u8]) -> Result<Value, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid embedding response JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(EMBEDDING_RESPONSE_SCHEMA) {
        return Err(protocol_error(format!(
            "embedding response envelope is not {EMBEDDING_RESPONSE_SCHEMA}"
        )));
    }
    if !value.get("embeddings").is_some_and(Value::is_array) {
        return Err(protocol_error(
            "embedding response is missing an `embeddings` array",
        ));
    }
    Ok(value)
}

/// Encodes the normalized response as the OpenAI embeddings response:
/// `{"object":"list","data":[{"object":"embedding","embedding":[…],"index":i}],"model":…,
/// "usage":{"prompt_tokens","total_tokens"}}` with the request's extensions re-emitted
/// (D103). Prompt tokens follow the D85 convention (uncached + cached input).
pub fn encode_embedding_response(
    canonical_model: &str,
    normalized: &Value,
    extensions: &Extensions,
) -> Value {
    let embeddings = normalized
        .get("embeddings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let usage = normalized.get("usage").cloned().unwrap_or(Value::Null);
    let field = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or(0);
    let prompt_tokens = field("input_tokens") + field("cached_input_tokens");
    let total_tokens = prompt_tokens + field("output_tokens");
    let data: Vec<Value> = embeddings
        .iter()
        .enumerate()
        .map(|(index, embedding)| {
            json!({"object": "embedding", "embedding": embedding, "index": index})
        })
        .collect();
    let mut body = json!({
        "object": "list",
        "data": data,
        "model": canonical_model,
        "usage": {"prompt_tokens": prompt_tokens, "total_tokens": total_tokens},
    });
    extensions::apply(&mut body, extensions);
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_input_is_normalized_to_an_array() {
        let decoded = decode_embedding_request(&json!({
            "model": "test-embed", "input": "hello", "dimensions": 2, "user": "u", "extra": 1
        }))
        .unwrap();
        assert_eq!(decoded.model, "test-embed");
        assert_eq!(decoded.normalized["schema"], EMBEDDING_REQUEST_SCHEMA);
        assert_eq!(decoded.normalized["input"], json!(["hello"]));
        assert_eq!(decoded.normalized["dimensions"], 2);
        assert_eq!(decoded.normalized["extensions"], json!({"extra": 1}));
        assert!(decoded.normalized.get("model").is_none());
    }

    #[test]
    fn missing_input_or_model_is_invalid_request() {
        let error = decode_embedding_request(&json!({"model": "m"})).unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "input"})));
        let error = decode_embedding_request(&json!({"input": "x"})).unwrap_err();
        assert_eq!(error.details, Some(json!({"field": "model"})));
    }

    #[test]
    fn response_encodes_openai_shape_with_extensions() {
        let normalized = json!({
            "schema": EMBEDDING_RESPONSE_SCHEMA,
            "embeddings": [[0.1, 0.2]],
            "usage": {"input_tokens": 1, "output_tokens": 0, "cached_input_tokens": 0, "measures": {}},
        });
        let mut extensions = Extensions::new();
        extensions.insert("extra".to_string(), json!("kept"));
        let body = encode_embedding_response("test-embed", &normalized, &extensions);
        assert_eq!(body["object"], "list");
        assert_eq!(body["data"][0]["object"], "embedding");
        assert_eq!(body["data"][0]["embedding"], json!([0.1, 0.2]));
        assert_eq!(body["data"][0]["index"], 0);
        assert_eq!(body["model"], "test-embed");
        assert_eq!(body["usage"]["prompt_tokens"], 1);
        assert_eq!(body["usage"]["total_tokens"], 1);
        assert_eq!(body["extra"], "kept");
    }
}
