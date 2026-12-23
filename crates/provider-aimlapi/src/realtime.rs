//! Realtime surface (D58, D100, D121, D123): OpenAI Realtime relay over WebSocket to
//! `wss://api.aimlapi.com/v1/realtime?model=<urlencoded id>` with Bearer auth. Client
//! and server events pass verbatim both ways (one JSON object per stream item); the
//! module reports no usage block (the host measures session seconds). A WS upgrade
//! refusal carries the host's status text and bounded body; an upstream JSON error
//! envelope becomes the provider-error's upstream status/code/message.

use std::rc::Rc;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

use crate::{
    CallResult, Invocation, ProviderError, extract_error, parse_envelope, percent_encode,
    provider_error,
};

const REALTIME_SESSION_SCHEMA: &str = "atomic-router.realtime.session/v1";

pub(super) fn realtime(
    call: Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let payload = parse_envelope(&call.payload, REALTIME_SESSION_SCHEMA, "realtime")?;
    let model = realtime_model(call.model.as_deref(), &payload)?;
    let url = realtime_url(base_url, &model);
    let handle = Rc::new(
        host_api::ws_connect(
            &url,
            &[("authorization".to_string(), format!("Bearer {api_key}"))],
        )
        .map_err(ws_connect_error)?,
    );
    let (mut outbound_writer, outbound_reader) =
        atomic_router_provider_sdk::wit_stream::new::<Vec<u8>>();
    let inbound_handle = handle.clone();
    // Upstream -> host: relay WebSocket messages into the returned outbound stream.
    atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
        while let Ok(Some(message)) = handle.recv().await {
            let bytes = match (message.text, message.binary) {
                (Some(text), _) => text.into_bytes(),
                (None, Some(binary)) => binary,
                (None, None) => continue,
            };
            // `write_all` returns the values that were not written; a non-empty
            // remainder means the host reader hung up.
            if !outbound_writer.write_all(vec![bytes]).await.is_empty() {
                break;
            }
        }
        handle.close();
    });
    // Host -> upstream: relay client events coming in through `invocation.inbound`.
    if let Some(mut inbound) = call.inbound {
        atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
            loop {
                // `read` fills the spare capacity of the buffer; allocate one slot.
                let (_, mut items) = inbound.read(Vec::with_capacity(1)).await;
                let Some(bytes) = items.pop() else { break };
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if inbound_handle
                    .send(&host_api::WsMessage {
                        text: Some(text),
                        binary: None,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
    }
    Ok(CallResult::Session(SessionHandle {
        outbound: outbound_reader,
    }))
}

/// Maps a `ws-connect` host error string (D123): the host formats an HTTP upgrade refusal
/// as `HTTP error: <status> <reason>: <sanitized body>` (body optional). When the body is
/// an upstream JSON error envelope, preserve its status, code and message; otherwise keep
/// the status and the full status-text + bounded-body string as `upstream_error`.
/// Non-HTTP connect failures stay 502 `upstream_error` with the host string.
fn ws_connect_error(error: String) -> ProviderError {
    let Some(rest) = error.strip_prefix("HTTP error: ") else {
        return provider_error(502, "upstream_error", error);
    };
    let (status_text, body) = match rest.split_once(": ") {
        Some((head, body)) => (head, body),
        None => (rest, ""),
    };
    let Some(status) = status_text
        .split_whitespace()
        .next()
        .and_then(|code| code.parse::<u16>().ok())
    else {
        return provider_error(502, "upstream_error", error);
    };
    if let Ok(value) = serde_json::from_str::<Value>(body)
        && value.get("error").is_some_and(|error| !error.is_null())
    {
        let (code, message) = extract_error(&value);
        return ProviderError {
            status,
            code,
            message,
        };
    }
    ProviderError {
        status,
        code: "upstream_error".to_string(),
        message: error,
    }
}

fn realtime_model(
    call_model: Option<&str>,
    payload: &Map<String, Value>,
) -> Result<String, ProviderError> {
    call_model
        .filter(|model| !model.is_empty())
        .or_else(|| {
            payload
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .map(str::to_string)
        .ok_or_else(|| provider_error(400, "invalid_request", "realtime invocation has no model"))
}

fn realtime_url(base_url: &str, model: &str) -> String {
    let ws_base = if let Some(rest) = base_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if base_url.starts_with("ws://") || base_url.starts_with("wss://") {
        base_url.to_string()
    } else {
        format!("ws://{base_url}")
    };
    format!("{ws_base}/realtime?model={}", percent_encode(model))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn derives_ws_url_from_base_url_with_encoded_model() {
        assert_eq!(
            realtime_url("https://api.aimlapi.com/v1", "openai/gpt-realtime-2.1-mini"),
            "wss://api.aimlapi.com/v1/realtime?model=openai%2Fgpt-realtime-2.1-mini"
        );
        assert_eq!(
            realtime_url("http://127.0.0.1:8080/v1", "qwen/qwen-audio-3.1-live"),
            "ws://127.0.0.1:8080/v1/realtime?model=qwen%2Fqwen-audio-3.1-live"
        );
        assert_eq!(
            realtime_url("wss://example.com/v1", "a b+c"),
            "wss://example.com/v1/realtime?model=a%20b%2Bc"
        );
    }

    #[test]
    fn realtime_model_prefers_invocation_model_and_requires_one() {
        let payload = json!({
            "schema": REALTIME_SESSION_SCHEMA,
            "model": "openai/gpt-realtime-2.1-mini"
        })
        .as_object()
        .cloned()
        .expect("object");
        assert_eq!(
            realtime_model(Some("qwen/qwen-audio-3.1-live"), &payload).expect("model"),
            "qwen/qwen-audio-3.1-live"
        );
        assert_eq!(
            realtime_model(None, &payload).expect("model"),
            "openai/gpt-realtime-2.1-mini"
        );
        let error = realtime_model(Some(""), &Map::new()).expect_err("missing model");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");
    }

    #[test]
    fn ws_refusal_maps_upstream_json_error_to_status_code_and_message() {
        let error = ws_connect_error(
            r#"HTTP error: 403 Forbidden: {"error":{"message":"Realtime sessions are available to accounts with at least $10 of completed payments, the first one at least 24 hours old or verified.","type":"invalid_request_error","param":null,"code":"realtime_not_eligible"}}"#
                .to_string(),
        );
        assert_eq!(error.status, 403);
        assert_eq!(error.code, "realtime_not_eligible");
        assert!(
            error
                .message
                .starts_with("Realtime sessions are available to accounts")
        );

        let plain =
            ws_connect_error("HTTP error: 502 Bad Gateway: <html>upstream down</html>".to_string());
        assert_eq!(plain.status, 502);
        assert_eq!(plain.code, "upstream_error");
        assert!(plain.message.contains("502 Bad Gateway"));
        assert!(plain.message.contains("upstream down"));

        let no_body = ws_connect_error("HTTP error: 404 Not Found".to_string());
        assert_eq!(no_body.status, 404);
        assert_eq!(no_body.code, "upstream_error");
        assert_eq!(no_body.message, "HTTP error: 404 Not Found");

        let transport = ws_connect_error("IO error: Connection refused".to_string());
        assert_eq!(transport.status, 502);
        assert_eq!(transport.code, "upstream_error");
        assert_eq!(transport.message, "IO error: Connection refused");
    }

    #[test]
    fn realtime_payload_schema_is_checked() {
        let error = parse_envelope(
            br#"{"schema":"atomic-router.realtime.session/v2","model":"x"}"#,
            REALTIME_SESSION_SCHEMA,
            "realtime",
        )
        .expect_err("wrong schema");
        assert_eq!(error.code, "invalid_request");
        assert!(
            parse_envelope(
                br#"{"schema":"atomic-router.realtime.session/v1","model":"x"}"#,
                REALTIME_SESSION_SCHEMA,
                "realtime",
            )
            .is_ok()
        );
    }
}
