//! OpenAI audio wire formats (complete-only in v1, D85): TTS `audio_tts` and multipart STT
//! `audio_stt` requests/responses ↔ the normalized envelopes (provider-contract.md).

use atomic_router_shared::error::{ErrorKind, RouterError};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value, json};

use crate::chat::protocol_error;
use crate::extensions::{self, Extensions};

pub const AUDIO_TTS_REQUEST_SCHEMA: &str = "atomic-router.audio_tts.request/v1";
pub const AUDIO_TTS_RESPONSE_SCHEMA: &str = "atomic-router.audio_tts.response/v1";
pub const AUDIO_STT_REQUEST_SCHEMA: &str = "atomic-router.audio_stt.request/v1";
pub const AUDIO_STT_RESPONSE_SCHEMA: &str = "atomic-router.audio_stt.response/v1";

/// Top-level fields of an OpenAI speech (TTS) request; every other field is an extension.
pub const AUDIO_TTS_TOP_LEVEL: &[&str] = &[
    "model",
    "input",
    "voice",
    "response_format",
    "speed",
    "instructions",
    "stream_format",
];

/// The decoded client TTS request.
#[derive(Debug, Clone)]
pub struct DecodedAudioTts {
    /// The normalized `atomic-router.audio_tts.request/v1` envelope (no `model`).
    pub normalized: Value,
    /// The requested model name as the client sent it.
    pub model: String,
    /// Unknown top-level client fields (kept; TTS responds with raw bytes).
    pub extensions: Extensions,
}

/// Decodes a `/v1/audio/speech` body: `response_format` maps to the normalized `format`,
/// defaults are `voice = "alloy"`, `format = "mp3"`, `speed = 1.0` (provider-contract.md).
/// Missing/empty `model` → 400 `invalid_request`.
pub fn decode_audio_tts_request(body: &Value) -> Result<DecodedAudioTts, RouterError> {
    let object = body.as_object().ok_or_else(|| {
        RouterError::new(
            ErrorKind::InvalidRequest,
            "audio speech request body must be a JSON object",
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
    let extensions = extensions::extract(AUDIO_TTS_TOP_LEVEL, object);
    let input = object
        .get("input")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let voice = object
        .get("voice")
        .and_then(Value::as_str)
        .unwrap_or("alloy")
        .to_string();
    let format = object
        .get("response_format")
        .and_then(Value::as_str)
        .unwrap_or("mp3")
        .to_string();
    let speed = object.get("speed").and_then(Value::as_f64).unwrap_or(1.0);
    let mut normalized = Map::new();
    normalized.insert(
        "schema".to_string(),
        Value::String(AUDIO_TTS_REQUEST_SCHEMA.to_string()),
    );
    normalized.insert("input".to_string(), Value::String(input));
    normalized.insert("voice".to_string(), Value::String(voice));
    normalized.insert("format".to_string(), Value::String(format));
    normalized.insert("speed".to_string(), json!(speed));
    if !extensions.is_empty() {
        normalized.insert("extensions".to_string(), Value::Object(extensions.clone()));
    }
    Ok(DecodedAudioTts {
        normalized: Value::Object(normalized),
        model,
        extensions,
    })
}

/// The module's TTS response decoded to raw audio bytes plus mime and usage.
#[derive(Debug, Clone)]
pub struct DecodedAudioTtsResponse {
    pub audio: Vec<u8>,
    pub mime: String,
    pub usage: Value,
}

/// Parses a module `atomic-router.audio_tts.response/v1` envelope and decodes
/// `audio_base64`; a bad envelope/base64 is a module protocol failure.
pub fn decode_audio_tts_response(bytes: &[u8]) -> Result<DecodedAudioTtsResponse, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid audio_tts response JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(AUDIO_TTS_RESPONSE_SCHEMA) {
        return Err(protocol_error(format!(
            "audio_tts response envelope is not {AUDIO_TTS_RESPONSE_SCHEMA}"
        )));
    }
    let encoded = value
        .get("audio_base64")
        .and_then(Value::as_str)
        .ok_or_else(|| protocol_error("audio_tts response is missing `audio_base64`"))?;
    let audio = BASE64.decode(encoded).map_err(|error| {
        protocol_error(format!(
            "audio_tts response audio_base64 is invalid: {error}"
        ))
    })?;
    let mime = value
        .get("mime")
        .and_then(Value::as_str)
        .ok_or_else(|| protocol_error("audio_tts response is missing `mime`"))?
        .to_string();
    if mime.is_empty() || !mime.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return Err(protocol_error(
            "audio_tts response `mime` is not a valid header value",
        ));
    }
    Ok(DecodedAudioTtsResponse {
        audio,
        mime,
        usage: value.get("usage").cloned().unwrap_or(Value::Null),
    })
}

/// Builds the normalized `atomic-router.audio_stt.request/v1` envelope from the parsed
/// multipart fields: the audio file becomes `audio_base64` + `mime`; `language` and
/// `prompt` are null when absent (provider-contract.md).
pub fn encode_audio_stt_request(
    audio: &[u8],
    mime: &str,
    language: Option<&str>,
    prompt: Option<&str>,
) -> Value {
    json!({
        "schema": AUDIO_STT_REQUEST_SCHEMA,
        "audio_base64": BASE64.encode(audio),
        "mime": mime,
        "language": language,
        "prompt": prompt,
    })
}

/// Parses and validates one module `atomic-router.audio_stt.response/v1` envelope.
pub fn decode_audio_stt_response(bytes: &[u8]) -> Result<Value, RouterError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| protocol_error(format!("invalid audio_stt response JSON: {error}")))?;
    if value.get("schema").and_then(Value::as_str) != Some(AUDIO_STT_RESPONSE_SCHEMA) {
        return Err(protocol_error(format!(
            "audio_stt response envelope is not {AUDIO_STT_RESPONSE_SCHEMA}"
        )));
    }
    if value.get("text").and_then(Value::as_str).is_none() {
        return Err(protocol_error("audio_stt response is missing `text`"));
    }
    Ok(value)
}

/// Encodes the normalized STT response as the OpenAI transcription JSON `{"text": "…"}`.
pub fn encode_audio_stt_response(normalized: &Value) -> Value {
    json!({
        "text": normalized.get("text").and_then(Value::as_str).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tts_request_maps_response_format_and_defaults() {
        let decoded = decode_audio_tts_request(&json!({
            "model": "test-tts", "input": "hi", "voice": "alloy", "speed": 1.5, "extra": "x"
        }))
        .unwrap();
        assert_eq!(decoded.model, "test-tts");
        assert_eq!(decoded.normalized["schema"], AUDIO_TTS_REQUEST_SCHEMA);
        assert_eq!(decoded.normalized["input"], "hi");
        assert_eq!(decoded.normalized["voice"], "alloy");
        assert_eq!(decoded.normalized["format"], "mp3");
        assert_eq!(decoded.normalized["speed"], 1.5);
        assert_eq!(decoded.normalized["extensions"], json!({"extra": "x"}));

        let decoded = decode_audio_tts_request(&json!({
            "model": "m", "input": "hi", "response_format": "wav"
        }))
        .unwrap();
        assert_eq!(decoded.normalized["format"], "wav");
        assert_eq!(decoded.normalized["voice"], "alloy");
        assert_eq!(decoded.normalized["speed"], 1.0);
    }

    #[test]
    fn tts_response_decodes_base64_and_mime() {
        let body = json!({
            "schema": AUDIO_TTS_RESPONSE_SCHEMA,
            "audio_base64": BASE64.encode(b"hello"),
            "mime": "audio/wav",
            "usage": {"measures": {"seconds": 1}},
        });
        let decoded = decode_audio_tts_response(body.to_string().as_bytes()).unwrap();
        assert_eq!(decoded.audio, b"hello");
        assert_eq!(decoded.mime, "audio/wav");
        assert_eq!(decoded.usage["measures"]["seconds"], 1);
    }

    #[test]
    fn stt_request_and_response_shapes() {
        let request = encode_audio_stt_request(b"riff", "audio/wav", None, Some("p"));
        assert_eq!(request["schema"], AUDIO_STT_REQUEST_SCHEMA);
        assert_eq!(request["audio_base64"], BASE64.encode(b"riff"));
        assert_eq!(request["mime"], "audio/wav");
        assert!(request["language"].is_null());
        assert_eq!(request["prompt"], "p");

        let normalized = json!({
            "schema": AUDIO_STT_RESPONSE_SCHEMA,
            "text": "hello",
            "usage": {"measures": {"seconds": 1}},
        });
        let decoded = decode_audio_stt_response(normalized.to_string().as_bytes()).unwrap();
        assert_eq!(decoded["text"], "hello");
        assert_eq!(
            encode_audio_stt_response(&decoded),
            json!({"text": "hello"})
        );
    }
}
