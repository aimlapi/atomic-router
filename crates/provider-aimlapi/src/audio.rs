//! Audio surfaces (D121).
//!
//! * `audio_tts`: `atomic-router.audio_tts.request/v1` → `POST /v1/audio/speech`
//!   (OpenAI speech wire, raw audio bytes) → `audio_tts.response/v1`.
//! * `audio_stt`: `atomic-router.audio_stt.request/v1` → `POST /v1/stt/create` with a
//!   data URL, then `GET /v1/stt/{id}` polled until `completed`/`error` →
//!   `audio_stt.response/v1`.
//!
//! aimlapi reports no duration for either surface; `measures.seconds` is derived from
//! the audio: WAV header byte rate, MP3 frame scan, else a nominal-bitrate estimate
//! (`audio_seconds`); STT prefers Deepgram's `metadata.duration` when present.

use serde_json::{Map, Value, json};

use crate::{
    CallResult, Invocation, ProviderError, apply_extensions, base64_decode, base64_encode,
    header_value, http_get_json, http_post_json, http_post_json_accept, http_request,
    job_error_message, json_bytes, normalize_usage, parse_envelope, parse_json_body,
    percent_encode, provider_error, sleep_ms, upstream_http_error,
};
use atomic_router_provider_sdk::atomic_router::provider::host_api;

const AUDIO_TTS_REQUEST_SCHEMA: &str = "atomic-router.audio_tts.request/v1";
const AUDIO_TTS_RESPONSE_SCHEMA: &str = "atomic-router.audio_tts.response/v1";
const AUDIO_STT_REQUEST_SCHEMA: &str = "atomic-router.audio_stt.request/v1";
const AUDIO_STT_RESPONSE_SCHEMA: &str = "atomic-router.audio_stt.response/v1";

/// Total submit+poll budget, comfortably inside the host `audio_ms` default (300 s).
const AUDIO_POLL_BUDGET_MS: u64 = 240_000;
const STT_POLL_START_MS: u64 = 500;
const STT_POLL_MAX_MS: u64 = 2_000;

pub(super) async fn audio_tts(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let request = parse_envelope(&call.payload, AUDIO_TTS_REQUEST_SCHEMA, "audio_tts")?;
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .or_else(|| {
            request
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .ok_or_else(|| provider_error(400, "invalid_request", "audio_tts invocation has no model"))?
        .to_string();
    let format = request
        .get("format")
        .and_then(Value::as_str)
        .filter(|format| !format.is_empty())
        .unwrap_or("mp3");
    // JSON `/v1/tts` first (returns audio URL/base64 + meta.usage.usd_spent, D294); on
    // an unsupported endpoint/format fall back to the binary `/v1/audio/speech` path.
    let json_body = build_tts_json_request(&request, &model)?;
    let response = http_post_json(&format!("{base_url}/tts"), api_key, false, &json_body)?;
    if (200..300).contains(&response.status) {
        let value = parse_json_body(&response.body)?;
        if let Some(error) = crate::json_error(&value) {
            return Err(error);
        }
        let (bytes, mime, content_type) = tts_audio_bytes(&value, api_key, format).await?;
        if bytes.is_empty() {
            return Err(provider_error(
                502,
                "upstream_error",
                "tts returned no audio",
            ));
        }
        return Ok(CallResult::Complete(tts_response_with_usd(
            &bytes,
            content_type.as_deref(),
            format,
            Some(mime.as_str()),
            tts_usd_spent(&value),
        )?));
    }
    if !matches!(response.status, 400 | 404 | 405 | 415 | 501) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let body = build_tts_request(&request, &model)?;
    let response = http_post_json_accept(
        &format!("{base_url}/audio/speech"),
        api_key,
        "audio/*",
        &body,
    )?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    if response.body.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "audio speech returned an empty body",
        ));
    }
    let content_type = header_value(&response, "content-type");
    Ok(CallResult::Complete(tts_response_with_usd(
        &response.body,
        content_type,
        format,
        None,
        None,
    )?))
}

/// Upstream-reported cost `meta.usage.usd_spent` (D294; TTS JSON and STT polls).
fn tts_usd_spent(value: &Value) -> Option<f64> {
    value
        .pointer("/meta/usage/usd_spent")
        .or_else(|| value.pointer("/usage/usd_spent"))
        .and_then(Value::as_f64)
        .filter(|usd| usd.is_finite() && *usd >= 0.0)
}

fn build_tts_json_request(
    request: &Map<String, Value>,
    model: &str,
) -> Result<Value, ProviderError> {
    let input = request
        .get("input")
        .and_then(Value::as_str)
        .filter(|input| !input.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "audio_tts payload has no input"))?;
    let format = request
        .get("format")
        .and_then(Value::as_str)
        .filter(|format| !format.is_empty())
        .unwrap_or("mp3");
    let mut body = Map::new();
    body.insert("model".to_string(), json!(model));
    body.insert("text".to_string(), json!(input));
    if let Some(voice) = request
        .get("voice")
        .and_then(Value::as_str)
        .filter(|voice| !voice.is_empty())
    {
        body.insert("voice".to_string(), json!(voice));
    }
    body.insert("response_format".to_string(), json!(format));
    if let Some(speed) = request.get("speed").and_then(Value::as_f64) {
        body.insert("speed".to_string(), json!(speed));
    }
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

fn split_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim();
    if !parts.any(|part| part.eq_ignore_ascii_case("base64")) {
        return None;
    }
    let bytes = base64_decode(data)?;
    let mime = if mime.is_empty() {
        "audio/mpeg".to_string()
    } else {
        mime.to_string()
    };
    Some((mime, bytes))
}

fn is_http_url(text: &str) -> bool {
    text.starts_with("http://") || text.starts_with("https://")
}

/// Resolves the JSON `/v1/tts` audio field: a URL (fetched when on an allowed host), a
/// data URI, or a base64 string; returns `(bytes, mime, content_type)`.
async fn tts_audio_bytes(
    value: &Value,
    api_key: &str,
    format: &str,
) -> Result<(Vec<u8>, String, Option<String>), ProviderError> {
    let audio = value.get("audio").or_else(|| value.get("audio_base64"));
    let (source, encoded) = match audio {
        Some(Value::String(text)) => (Some(text.as_str()), None),
        Some(Value::Object(object)) => (
            object.get("url").and_then(Value::as_str),
            object
                .get("b64_json")
                .or_else(|| object.get("base64"))
                .and_then(Value::as_str),
        ),
        _ => (None, None),
    };
    if let Some(uri) = source {
        if let Some((mime, bytes)) = split_data_uri(uri) {
            return Ok((bytes, mime.clone(), Some(mime)));
        }
        if is_http_url(uri) {
            let key = if uri.starts_with("https://api.aimlapi.com/") {
                api_key
            } else {
                ""
            };
            let response = http_request("GET", uri, key, "audio/*", None, None)?;
            if !(200..300).contains(&response.status) {
                return Err(upstream_http_error(response.status, &response.body));
            }
            let content_type = header_value(&response, "content-type").map(str::to_string);
            let mime = tts_mime(content_type.as_deref(), format);
            return Ok((response.body, mime, content_type));
        }
        if let Some(bytes) = base64_decode(uri) {
            let mime = tts_mime(None, format);
            return Ok((bytes, mime.clone(), Some(mime)));
        }
    }
    if let Some(encoded) = encoded
        && !encoded.is_empty()
    {
        if let Some((mime, bytes)) = split_data_uri(encoded) {
            return Ok((bytes, mime.clone(), Some(mime)));
        }
        if let Some(bytes) = base64_decode(encoded) {
            let mime = tts_mime(None, format);
            return Ok((bytes, mime.clone(), Some(mime)));
        }
    }
    Err(provider_error(
        502,
        "upstream_error",
        "tts response has no audio",
    ))
}

fn build_tts_request(request: &Map<String, Value>, model: &str) -> Result<Value, ProviderError> {
    let input = request
        .get("input")
        .and_then(Value::as_str)
        .filter(|input| !input.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "audio_tts payload has no input"))?;
    let voice = request
        .get("voice")
        .and_then(Value::as_str)
        .filter(|voice| !voice.is_empty())
        .unwrap_or("alloy");
    let format = request
        .get("format")
        .and_then(Value::as_str)
        .filter(|format| !format.is_empty())
        .unwrap_or("mp3");
    let speed = request.get("speed").and_then(Value::as_f64).unwrap_or(1.0);
    let mut body = Map::new();
    body.insert("model".to_string(), json!(model));
    body.insert("input".to_string(), json!(input));
    body.insert("voice".to_string(), json!(voice));
    body.insert("response_format".to_string(), json!(format));
    body.insert("speed".to_string(), json!(speed));
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

#[cfg(test)]
fn tts_response(
    bytes: &[u8],
    content_type: Option<&str>,
    format: &str,
) -> Result<Vec<u8>, ProviderError> {
    tts_response_with_usd(bytes, content_type, format, None, None)
}

fn tts_response_with_usd(
    bytes: &[u8],
    content_type: Option<&str>,
    format: &str,
    mime_override: Option<&str>,
    usd: Option<f64>,
) -> Result<Vec<u8>, ProviderError> {
    let mime = mime_override
        .map(str::to_string)
        .unwrap_or_else(|| tts_mime(content_type, format));
    let seconds = round6(audio_seconds(bytes, &mime));
    let mut usage = normalize_usage(&Value::Null);
    usage["measures"]["seconds"] = json!(seconds);
    if let Some(usd) = usd.filter(|usd| usd.is_finite() && *usd >= 0.0) {
        usage["measures"]["usd"] = json!(usd);
    }
    let out = json!({
        "schema": AUDIO_TTS_RESPONSE_SCHEMA,
        "audio_base64": base64_encode(bytes),
        "mime": mime,
        "usage": usage,
    });
    json_bytes(&out)
}

fn tts_mime(content_type: Option<&str>, format: &str) -> String {
    if let Some(content_type) = content_type {
        let media = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if media.starts_with("audio/") {
            return media;
        }
    }
    match format.to_ascii_lowercase().as_str() {
        "opus" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pcm" => "audio/pcm",
        _ => "audio/mpeg",
    }
    .to_string()
}

fn round6(seconds: f64) -> f64 {
    (seconds * 1_000_000.0).round() / 1_000_000.0
}

/// Derives an audio length in seconds: exact WAV header, then an MP3 frame scan, then a
/// nominal-bitrate estimate from the byte length.
fn audio_seconds(bytes: &[u8], mime: &str) -> f64 {
    if bytes.is_empty() {
        return 0.0;
    }
    if let Some(seconds) = wav_seconds(bytes) {
        return seconds;
    }
    if (is_mp3_mime(mime) || looks_like_mp3(bytes))
        && let Some(seconds) = mp3_seconds(bytes)
    {
        return seconds;
    }
    bytes.len() as f64 / fallback_bytes_per_second(mime)
}

fn is_mp3_mime(mime: &str) -> bool {
    matches!(
        mime,
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" | "audio/x-mpeg-3"
    )
}

fn looks_like_mp3(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
}

fn fallback_bytes_per_second(mime: &str) -> f64 {
    match mime {
        "audio/mpeg" | "audio/mp3" | "audio/aac" | "audio/aacp" => 16_000.0, // 128 kbps
        "audio/ogg" | "audio/opus" => 6_000.0,                               // 48 kbps
        "audio/flac" | "audio/x-flac" => 125_000.0,                          // 1 Mbps
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/pcm" | "audio/l16" => 48_000.0,
        _ => 16_000.0,
    }
}

/// WAV duration from the `fmt ` byte rate and the `data` chunk size.
fn wav_seconds(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut byte_rate = 0u32;
    let mut data_len: Option<u64> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as u64;
        let body = pos + 8;
        let available = (bytes.len() - body) as u64;
        if id == b"fmt " && size >= 16 && body + 12 <= bytes.len() {
            byte_rate = u32::from_le_bytes(bytes[body + 8..body + 12].try_into().ok()?);
        } else if id == b"data" {
            let declared = if size == 0 || size == 0xFFFF_FFFF || size > available {
                available
            } else {
                size
            };
            data_len = Some(declared);
        }
        let advance = size + (size & 1);
        if advance == 0 {
            break;
        }
        pos = body.saturating_add(advance as usize);
    }
    let data_len = data_len? as f64;
    if byte_rate == 0 {
        return None;
    }
    Some(data_len / byte_rate as f64)
}

/// MPEG Layer III frame scan: sums samples-per-frame / sample-rate over valid frames.
fn mp3_seconds(bytes: &[u8]) -> Option<f64> {
    let mut pos = 0usize;
    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let size = ((bytes[6] as usize & 0x7F) << 21)
            | ((bytes[7] as usize & 0x7F) << 14)
            | ((bytes[8] as usize & 0x7F) << 7)
            | (bytes[9] as usize & 0x7F);
        pos = 10usize.saturating_add(size);
        if bytes[5] & 0x10 != 0 {
            pos = pos.saturating_add(10);
        }
    }
    let mut total = 0.0f64;
    let mut frames = 0usize;
    while pos + 4 <= bytes.len() {
        let header =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        let Some((frame_len, samples, sample_rate)) = mp3_frame(header) else {
            break;
        };
        if pos + frame_len > bytes.len() {
            break;
        }
        total += samples as f64 / sample_rate as f64;
        frames += 1;
        pos += frame_len;
    }
    (frames > 0).then_some(total)
}

fn mp3_frame(header: u32) -> Option<(usize, u32, u32)> {
    if header & 0xFFE0_0000 != 0xFFE0_0000 {
        return None;
    }
    let version = (header >> 19) & 0x3; // 3 MPEG1, 2 MPEG2, 0 MPEG2.5, 1 reserved
    if version == 1 {
        return None;
    }
    let layer = (header >> 17) & 0x3; // 1 = Layer III
    if layer != 1 {
        return None;
    }
    let bitrate_index = ((header >> 12) & 0xF) as usize;
    let sample_index = ((header >> 10) & 0x3) as usize;
    if bitrate_index == 0 || bitrate_index == 15 || sample_index == 3 {
        return None;
    }
    let padding = ((header >> 9) & 1) as usize;
    let base_rates = [44_100u32, 48_000, 32_000];
    let sample_rate = match version {
        3 => base_rates[sample_index],
        2 => base_rates[sample_index] / 2,
        _ => base_rates[sample_index] / 4,
    };
    const MPEG1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const MPEG2_L3: [u32; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    let bitrate = if version == 3 {
        MPEG1_L3[bitrate_index]
    } else {
        MPEG2_L3[bitrate_index]
    } * 1000;
    if bitrate == 0 {
        return None;
    }
    let (samples, frame_len) = if version == 3 {
        (1152u32, (144 * bitrate / sample_rate) as usize + padding)
    } else {
        (576u32, (72 * bitrate / sample_rate) as usize + padding)
    };
    if frame_len < 4 {
        return None;
    }
    Some((frame_len, samples, sample_rate))
}

// ---------------------------------------------------------------------------------------
// audio_stt
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
enum SttState {
    Completed { text: String, duration: Option<f64> },
    Error(ProviderError),
    Pending,
}

pub(super) async fn audio_stt(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let request = parse_envelope(&call.payload, AUDIO_STT_REQUEST_SCHEMA, "audio_stt")?;
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .or_else(|| {
            request
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .ok_or_else(|| provider_error(400, "invalid_request", "audio_stt invocation has no model"))?
        .to_string();
    let body = build_stt_request(&request, &model)?;
    let audio_base64 = request
        .get("audio_base64")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mime = request
        .get("mime")
        .and_then(Value::as_str)
        .filter(|mime| !mime.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();
    let started = host_api::now_ms();
    let submit = http_post_json_accept(
        &format!("{base_url}/stt/create"),
        api_key,
        "application/json",
        &body,
    )?;
    if !(200..300).contains(&submit.status) {
        return Err(upstream_http_error(submit.status, &submit.body));
    }
    let submitted = parse_json_body(&submit.body)?;
    if let Some(error) = crate::json_error(&submitted) {
        return Err(error);
    }
    let id = submitted
        .get("generation_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            provider_error(
                502,
                "upstream_error",
                "stt create response has no generation_id",
            )
        })?
        .to_string();
    let mut delay = STT_POLL_START_MS;
    loop {
        if host_api::now_ms().saturating_sub(started) >= AUDIO_POLL_BUDGET_MS {
            return Err(provider_error(
                504,
                "upstream_timeout",
                format!("stt generation `{id}` did not finish within {AUDIO_POLL_BUDGET_MS} ms"),
            ));
        }
        sleep_ms(delay).await;
        let response = http_get_json(&format!("{base_url}/stt/{}", percent_encode(&id)), api_key)?;
        if !(200..300).contains(&response.status) {
            return Err(upstream_http_error(response.status, &response.body));
        }
        let value = parse_json_body(&response.body)?;
        match stt_state(&value)? {
            SttState::Completed { text, duration } => {
                let seconds = duration.unwrap_or_else(|| stt_input_seconds(&audio_base64, &mime));
                let out = stt_response_value(text, seconds, tts_usd_spent(&value));
                return Ok(CallResult::Complete(json_bytes(&out)?));
            }
            SttState::Error(error) => return Err(error),
            SttState::Pending => {
                delay = (delay * 3 / 2).min(STT_POLL_MAX_MS);
            }
        }
    }
}

fn stt_response_value(text: String, seconds: f64, usd: Option<f64>) -> Value {
    let mut usage = normalize_usage(&Value::Null);
    usage["measures"]["seconds"] = json!(round6(seconds));
    if let Some(usd) = usd.filter(|usd| usd.is_finite() && *usd >= 0.0) {
        usage["measures"]["usd"] = json!(usd);
    }
    json!({
        "schema": AUDIO_STT_RESPONSE_SCHEMA,
        "text": text,
        "usage": usage,
    })
}

fn build_stt_request(request: &Map<String, Value>, model: &str) -> Result<Value, ProviderError> {
    let audio_base64 = request
        .get("audio_base64")
        .and_then(Value::as_str)
        .filter(|audio| !audio.is_empty())
        .ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                "audio_stt payload has no audio_base64",
            )
        })?;
    let mime = request
        .get("mime")
        .and_then(Value::as_str)
        .filter(|mime| !mime.is_empty())
        .unwrap_or("application/octet-stream");
    let mut body = Map::new();
    body.insert("model".to_string(), json!(model));
    body.insert(
        "url".to_string(),
        json!(format!("data:{mime};base64,{audio_base64}")),
    );
    for key in ["language", "prompt"] {
        if let Some(text) = request
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            body.insert(key.to_string(), json!(text));
        }
    }
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

fn stt_state(value: &Value) -> Result<SttState, ProviderError> {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    match status {
        "completed" => {
            let result = value
                .get("result")
                .filter(|result| !result.is_null())
                .ok_or_else(|| {
                    provider_error(
                        502,
                        "upstream_error",
                        "stt completed response has no result",
                    )
                })?;
            let text = stt_text(result)?;
            Ok(SttState::Completed {
                text,
                duration: stt_duration(result),
            })
        }
        "error" | "failed" => Ok(SttState::Error(provider_error(
            502,
            "generation_error",
            job_error_message(value, "speech-to-text generation failed"),
        ))),
        _ => Ok(SttState::Pending),
    }
}

/// Transcript rule (aimlapi `transcriptOf`): `result.text`, else Deepgram
/// `results.channels[0].alternatives[0].transcript`, else a plain string result.
fn stt_text(result: &Value) -> Result<String, ProviderError> {
    if let Some(text) = result.as_str() {
        return Ok(text.to_string());
    }
    if let Some(text) = result.get("text").and_then(Value::as_str) {
        return Ok(text.to_string());
    }
    if let Some(alternatives) = result
        .get("results")
        .and_then(|results| results.get("channels"))
        .and_then(Value::as_array)
        .and_then(|channels| channels.first())
        .and_then(|channel| channel.get("alternatives"))
        .and_then(Value::as_array)
    {
        if let Some(text) = alternatives
            .first()
            .and_then(|alternative| alternative.get("transcript"))
            .and_then(Value::as_str)
        {
            return Ok(text.to_string());
        }
        // Deepgram answers a completed silent/short clip with `alternatives: []`.
        if alternatives.is_empty() {
            return Ok(String::new());
        }
    }
    Err(provider_error(
        502,
        "upstream_error",
        "stt result has no transcript",
    ))
}

fn stt_duration(result: &Value) -> Option<f64> {
    let read = |metadata: &Value| {
        metadata
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|duration| duration.is_finite() && *duration > 0.0)
    };
    result.get("metadata").and_then(read).or_else(|| {
        result
            .get("results")
            .and_then(|r| r.get("metadata"))
            .and_then(read)
    })
}

fn stt_input_seconds(audio_base64: &str, mime: &str) -> f64 {
    match base64_decode(audio_base64) {
        Some(bytes) if !bytes.is_empty() => audio_seconds(&bytes, mime),
        _ => {
            let approx_bytes = audio_base64.len() as f64 * 3.0 / 4.0;
            approx_bytes / fallback_bytes_per_second(mime)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_error;

    fn wav_bytes(byte_rate: u32, data_len: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8000u32.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
        bytes.resize(bytes.len() + data_len, 0);
        bytes
    }

    fn mp3_frames(count: usize) -> Vec<u8> {
        // MPEG1 Layer III, 128 kbps, 44.1 kHz, no padding: 417 bytes per frame.
        let mut frame = vec![0u8; 417];
        frame[0] = 0xFF;
        frame[1] = 0xFB;
        frame[2] = 0x90;
        frame[3] = 0x00;
        let mut bytes = Vec::new();
        for _ in 0..count {
            bytes.extend_from_slice(&frame);
        }
        bytes
    }

    #[test]
    fn maps_tts_request_and_forwards_extensions() {
        let request = json!({
            "schema": AUDIO_TTS_REQUEST_SCHEMA,
            "input": "Hello.",
            "voice": "alloy",
            "format": "mp3",
            "speed": 1.2,
            "extensions": {"style": "cheerful", "voice": "ignored"}
        })
        .as_object()
        .cloned()
        .expect("object");
        let body = build_tts_request(&request, "openai/tts-1").expect("builds");
        assert_eq!(body["model"], "openai/tts-1");
        assert_eq!(body["input"], "Hello.");
        assert_eq!(body["voice"], "alloy");
        assert_eq!(body["response_format"], "mp3");
        assert_eq!(body["speed"], 1.2);
        assert_eq!(body["style"], "cheerful");
        assert!(body.get("extensions").is_none());

        let minimal = json!({"schema": AUDIO_TTS_REQUEST_SCHEMA, "input": "hi"})
            .as_object()
            .cloned()
            .expect("object");
        let body = build_tts_request(&minimal, "alibaba/qwen3-tts-flash").expect("builds");
        assert_eq!(body["voice"], "alloy");
        assert_eq!(body["response_format"], "mp3");
        assert_eq!(body["speed"], 1.0);

        let missing = json!({"schema": AUDIO_TTS_REQUEST_SCHEMA})
            .as_object()
            .cloned()
            .expect("object");
        assert_eq!(
            build_tts_request(&missing, "openai/tts-1")
                .expect_err("rejected")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn tts_response_wav_header_gives_exact_seconds_and_base64() {
        let wav = wav_bytes(16_000, 24_000); // 1.5 s
        let bytes = tts_response(&wav, Some("audio/wav; charset=binary"), "wav").expect("ok");
        let out: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(out["schema"], AUDIO_TTS_RESPONSE_SCHEMA);
        assert_eq!(out["mime"], "audio/wav");
        assert_eq!(out["usage"]["measures"]["seconds"], 1.5);
        assert_eq!(out["usage"]["input_tokens"], 0);
        assert_eq!(out["usage"]["output_tokens"], 0);
        assert_eq!(out["usage"]["cached_input_tokens"], 0);
        let decoded =
            base64_decode(out["audio_base64"].as_str().expect("base64")).expect("decodes");
        assert_eq!(decoded, wav);
    }

    #[test]
    fn audio_seconds_mp3_frames_and_fallbacks() {
        let frames = mp3_frames(10);
        let seconds = mp3_seconds(&frames).expect("frames parse");
        let expected = 10.0 * 1152.0 / 44_100.0;
        assert!((seconds - expected).abs() < 1e-9);
        assert!((audio_seconds(&frames, "audio/mpeg") - expected).abs() < 1e-9);

        // ID3v2 header (size 0) is skipped before the frames.
        let mut tagged = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
        tagged.extend_from_slice(&frames);
        let tagged_seconds = mp3_seconds(&tagged).expect("tagged frames parse");
        assert!((tagged_seconds - expected).abs() < 1e-9);

        // Unparseable mp3 falls back to the 128 kbps estimate.
        let raw = vec![0u8; 16_000];
        assert_eq!(audio_seconds(&raw, "audio/mpeg"), 1.0);
        // WAV with no byte rate falls back to 48 kB/s; non-audio falls back to 128 kbps.
        assert_eq!(audio_seconds(&vec![0u8; 48_000], "audio/wav"), 1.0);
        assert_eq!(
            audio_seconds(&vec![0u8; 16_000], "application/octet-stream"),
            1.0
        );
        assert_eq!(audio_seconds(&[], "audio/mpeg"), 0.0);
    }

    #[test]
    fn tts_mime_prefers_audio_content_type_and_falls_back_to_format() {
        assert_eq!(
            tts_mime(Some("audio/MPEG; charset=utf-8"), "mp3"),
            "audio/mpeg"
        );
        assert_eq!(
            tts_mime(Some("application/octet-stream"), "wav"),
            "audio/wav"
        );
        assert_eq!(tts_mime(None, "opus"), "audio/ogg");
        assert_eq!(tts_mime(None, "flac"), "audio/flac");
        assert_eq!(tts_mime(None, "pcm"), "audio/pcm");
        assert_eq!(tts_mime(None, "mp3"), "audio/mpeg");
    }

    #[test]
    fn maps_stt_request_to_data_url_with_optional_fields() {
        let request = json!({
            "schema": AUDIO_STT_REQUEST_SCHEMA,
            "audio_base64": "AA==",
            "mime": "audio/wav",
            "language": null,
            "prompt": "hint",
            "extensions": {"punctuate": true, "model": "ignored"}
        })
        .as_object()
        .cloned()
        .expect("object");
        let body = build_stt_request(&request, "deepgram/whisper-tiny").expect("builds");
        assert_eq!(body["model"], "deepgram/whisper-tiny");
        assert_eq!(body["url"], "data:audio/wav;base64,AA==");
        assert!(body.get("language").is_none());
        assert_eq!(body["prompt"], "hint");
        assert_eq!(body["punctuate"], true);
        assert!(body.get("extensions").is_none());

        let missing = json!({"schema": AUDIO_STT_REQUEST_SCHEMA})
            .as_object()
            .cloned()
            .expect("object");
        assert_eq!(
            build_stt_request(&missing, "deepgram/whisper-tiny")
                .expect_err("rejected")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn stt_state_reads_text_duration_and_errors() {
        let openai_style = json!({
            "status": "completed",
            "result": {"text": "hello", "metadata": {"duration": 1.25}}
        });
        match stt_state(&openai_style).expect("state") {
            SttState::Completed { text, duration } => {
                assert_eq!(text, "hello");
                assert_eq!(duration, Some(1.25));
            }
            _ => panic!("completed expected"),
        }

        let deepgram = json!({
            "status": "completed",
            "result": {
                "metadata": {"duration": 2.5},
                "results": {"channels": [{"alternatives": [{"transcript": "dg text"}]}]}
            }
        });
        match stt_state(&deepgram).expect("state") {
            SttState::Completed { text, duration } => {
                assert_eq!(text, "dg text");
                assert_eq!(duration, Some(2.5));
            }
            _ => panic!("completed expected"),
        }

        let plain = json!({"status": "completed", "result": "plain transcript"});
        match stt_state(&plain).expect("state") {
            SttState::Completed { text, duration } => {
                assert_eq!(text, "plain transcript");
                assert_eq!(duration, None);
            }
            _ => panic!("completed expected"),
        }

        match stt_state(&json!({"status": "queued"})).expect("state") {
            SttState::Pending => {}
            _ => panic!("pending expected"),
        }
        match stt_state(&json!({
            "status": "error",
            "error": {"name": "Bad", "message": "decode failed"}
        }))
        .expect("state")
        {
            SttState::Error(error) => {
                assert_eq!(error.status, 502);
                assert_eq!(error.code, "generation_error");
                assert_eq!(error.message, "decode failed");
            }
            _ => panic!("error expected"),
        }
        assert_eq!(
            stt_state(&json!({"status": "completed"}))
                .expect_err("error")
                .code,
            "upstream_error"
        );
        assert_eq!(
            stt_state(&json!({"status": "completed", "result": {"nope": 1}}))
                .expect_err("error")
                .code,
            "upstream_error"
        );
        assert!(
            stt_state(&json!({"status": "completed", "result": {"text": ""}}))
                .expect("empty text ok")
                .is_completed()
        );
    }

    trait IsCompleted {
        fn is_completed(&self) -> bool;
    }
    impl IsCompleted for SttState {
        fn is_completed(&self) -> bool {
            matches!(self, SttState::Completed { .. })
        }
    }

    #[test]
    fn stt_seconds_prefer_deepgram_duration_else_input_audio() {
        let wav = wav_bytes(16_000, 24_000); // 1.5 s
        let encoded = base64_encode(&wav);
        let seconds = stt_input_seconds(&encoded, "audio/wav");
        assert!((seconds - 1.5).abs() < 1e-9);
        // Fallback when the base64 is not decodable: base64 length * 3/4 bytes at the
        // nominal rate.
        let approx = stt_input_seconds("!!!!", "audio/mpeg");
        assert!(approx.is_finite());
    }

    #[test]
    fn json_error_helper_preserves_upstream_code_and_message() {
        let error = json_error(&json!({
            "error": {"message": "bad key", "code": "unauthorized", "type": "auth_error"}
        }))
        .expect("error");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "unauthorized");
        assert_eq!(error.message, "bad key");
        assert!(json_error(&json!({"error": null})).is_none());
        assert!(json_error(&json!({})).is_none());
    }

    #[test]
    fn tts_json_request_and_usd_measures() {
        let request = json!({
            "schema": AUDIO_TTS_REQUEST_SCHEMA,
            "input": "Hello.",
            "voice": "alloy",
            "format": "wav",
            "speed": 1.1
        })
        .as_object()
        .cloned()
        .expect("object");
        let body = build_tts_json_request(&request, "openai/tts-1").expect("builds");
        assert_eq!(body["model"], "openai/tts-1");
        assert_eq!(body["text"], "Hello.");
        assert_eq!(body["voice"], "alloy");
        assert_eq!(body["response_format"], "wav");
        assert_eq!(body["speed"], 1.1);
        assert!(body.get("input").is_none());

        let wav = wav_bytes(16_000, 24_000);
        let bytes =
            tts_response_with_usd(&wav, Some("audio/wav"), "wav", None, Some(0.06)).expect("ok");
        let out: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(out["usage"]["measures"]["seconds"], 1.5);
        assert_eq!(out["usage"]["measures"]["usd"], 0.06);
        let bytes = tts_response_with_usd(&wav, Some("audio/wav"), "wav", None, None).expect("ok");
        let out: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert!(out["usage"]["measures"].get("usd").is_none());
        assert_eq!(
            tts_usd_spent(&json!({"meta": {"usage": {"usd_spent": 0.004}}})),
            Some(0.004)
        );
        assert_eq!(tts_usd_spent(&json!({"meta": {"usage": {}}})), None);
    }

    #[test]
    fn stt_response_reports_usd_from_the_final_poll() {
        let out = stt_response_value("hello".to_string(), 1.25, Some(0.002));
        assert_eq!(out["text"], "hello");
        assert_eq!(out["usage"]["measures"]["seconds"], 1.25);
        assert_eq!(out["usage"]["measures"]["usd"], 0.002);
        let out = stt_response_value("hello".to_string(), 1.25, None);
        assert!(out["usage"]["measures"].get("usd").is_none());
    }

    #[test]
    fn stt_empty_alternatives_is_an_empty_transcript() {
        let value = json!({
            "status": "completed",
            "result": {
                "metadata": {"duration": 0.1},
                "results": {"channels": [{"alternatives": []}]}
            }
        });
        match stt_state(&value).expect("state") {
            SttState::Completed { text, duration } => {
                assert_eq!(text, "");
                assert_eq!(duration, Some(0.1));
            }
            _ => panic!("completed expected"),
        }
    }
}
