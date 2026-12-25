//! MCP Streamable-HTTP JSON-RPC 2.0 client over `host-api.http-fetch` (D149).
//!
//! Every RPC is one stateless `POST` with `Authorization: Bearer <api_key>`,
//! `Content-Type: application/json` and `Accept: application/json, text/event-stream`;
//! no `mcp-session-id` is sent or required. Responses are read as `application/json`
//! (one JSON-RPC object) or `text/event-stream` (`data:` lines concatenated; the object
//! whose `id` matches wins; comments and keep-alives are ignored). A JSON-RPC `error`
//! maps to `provider-error{502, "upstream_error", message}`; an HTTP failure preserves
//! the upstream status with a bounded body message.

use std::collections::BTreeSet;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use serde_json::{Map, Value, json};

use crate::catalog::ToolRecord;
use crate::{ProviderError, provider_error, truncate};

pub(crate) const PROTOCOL_VERSION: &str = "2025-06-18";
pub(crate) const CLIENT_NAME: &str = "atomic-router-provider-atomic-mail";
pub(crate) const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const MAX_TOOLS_LIST_PAGES: usize = 10;
const MAX_ERROR_CHARS: usize = 2048;

/// The subset of an HTTP response the MCP client reads.
#[derive(Debug, Clone)]
pub(crate) struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The single transport seam: production uses `host-api.http-fetch`; unit tests script
/// responses.
pub(crate) trait Transport {
    fn post(
        &mut self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Response, ProviderError>;
}

pub(crate) struct HostTransport;

impl Transport for HostTransport {
    fn post(
        &mut self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Response, ProviderError> {
        let request = host_api::HttpRequest {
            method: "POST".to_string(),
            url: url.to_string(),
            headers: headers.to_vec(),
            body: Some(body.to_vec()),
        };
        let response = host_api::http_fetch(&request).map_err(transport_error)?;
        Ok(Response {
            status: response.status,
            headers: response.headers,
            body: response.body,
        })
    }
}

fn transport_error(message: String) -> ProviderError {
    let lower = message.to_ascii_lowercase();
    let code = if lower.contains("timeout") || lower.contains("timed out") {
        "timeout"
    } else {
        "upstream_error"
    };
    let status = if code == "timeout" { 504 } else { 502 };
    provider_error(status, code, truncate(&message, MAX_ERROR_CHARS))
}

/// Request headers for every MCP POST (D149).
pub(crate) fn request_headers(api_key: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".to_string(), format!("Bearer {api_key}")),
        ("content-type".to_string(), "application/json".to_string()),
        (
            "accept".to_string(),
            "application/json, text/event-stream".to_string(),
        ),
    ]
}

/// A JSON-RPC 2.0 request object.
pub(crate) fn rpc_request(id: u64, method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

/// `initialize` params: stateless, protocol `2025-06-18`, no capabilities.
pub(crate) fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {
            "name": CLIENT_NAME,
            "version": CLIENT_VERSION,
        },
    })
}

/// The outcome of `tools/call`: MCP content blocks verbatim and the `isError` flag.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolCallOutcome {
    pub content: Vec<Value>,
    pub is_error: bool,
}

/// One MCP connection sequence (stateless: each RPC is its own HTTP POST).
pub(crate) struct Client<'a, T: Transport> {
    transport: &'a mut T,
    url: &'a str,
    api_key: &'a str,
    next_id: u64,
}

impl<'a, T: Transport> Client<'a, T> {
    pub(crate) fn new(transport: &'a mut T, url: &'a str, api_key: &'a str) -> Self {
        Client {
            transport,
            url,
            api_key,
            next_id: 1,
        }
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, ProviderError> {
        let id = self.next_id();
        let body = serde_json::to_vec(&rpc_request(id, method, params)).map_err(|error| {
            provider_error(500, "internal", format!("serialize request: {error}"))
        })?;
        let response = self
            .transport
            .post(self.url, &request_headers(self.api_key), &body)?;
        if !(200..300).contains(&response.status) {
            return Err(upstream_http_error(response.status, &response.body));
        }
        let content_type = header_value(&response.headers, "content-type").unwrap_or_default();
        let envelope = if content_type
            .to_ascii_lowercase()
            .contains("text/event-stream")
        {
            parse_sse_body(&response.body, id)?
        } else {
            parse_json_body(&response.body, id)?
        };
        if let Some(error) = envelope.get("error").filter(|error| !error.is_null()) {
            return Err(jsonrpc_error(error));
        }
        Ok(envelope.get("result").cloned().unwrap_or(Value::Null))
    }

    pub(crate) fn initialize(&mut self) -> Result<(), ProviderError> {
        self.rpc("initialize", initialize_params())?;
        Ok(())
    }

    /// `initialize` then paginated `tools/list` (cursor, at most 10 pages). Duplicate
    /// tool names keep the first occurrence; tools without a name are skipped.
    pub(crate) fn list_tools(&mut self) -> Result<Vec<ToolRecord>, ProviderError> {
        self.initialize()?;
        let mut tools = Vec::new();
        let mut seen = BTreeSet::new();
        let mut cursor: Option<String> = None;
        for page in 0..MAX_TOOLS_LIST_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let result = self.rpc("tools/list", params)?;
            let raw_tools = result
                .get("tools")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    provider_error(
                        502,
                        "upstream_error",
                        "tools/list result has no tools array",
                    )
                })?;
            for raw in raw_tools {
                if let Some(tool) = ToolRecord::from_mcp(raw)
                    && seen.insert(tool.name.clone())
                {
                    tools.push(tool);
                }
            }
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                return Ok(tools);
            }
            if page + 1 == MAX_TOOLS_LIST_PAGES {
                warn(format!(
                    "atomic-mail: tools/list stopped after {MAX_TOOLS_LIST_PAGES} pages; {} tools collected",
                    tools.len()
                ));
            }
        }
        Ok(tools)
    }

    /// `initialize` then `tools/call` with the original MCP tool name and the arguments
    /// object verbatim.
    pub(crate) fn call_tool(
        &mut self,
        tool: &str,
        arguments: &Map<String, Value>,
    ) -> Result<ToolCallOutcome, ProviderError> {
        self.initialize()?;
        let result = self.rpc(
            "tools/call",
            json!({
                "name": tool,
                "arguments": Value::Object(arguments.clone()),
            }),
        )?;
        let content = match result.get("content") {
            Some(Value::Array(blocks)) => blocks.clone(),
            None | Some(Value::Null) => Vec::new(),
            Some(_) => {
                return Err(provider_error(
                    502,
                    "upstream_error",
                    "tools/call result content is not an array",
                ));
            }
        };
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(ToolCallOutcome { content, is_error })
    }
}

#[cfg(target_arch = "wasm32")]
fn warn(message: String) {
    host_api::log(host_api::LogLevel::Warn, &message);
}

#[cfg(not(target_arch = "wasm32"))]
fn warn(_message: String) {}

/// Case-insensitive response header lookup.
pub(crate) fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn id_matches(object: &Map<String, Value>, id: u64) -> bool {
    match object.get("id") {
        Some(Value::Number(number)) => number.as_u64() == Some(id),
        Some(Value::String(text)) => text == &id.to_string(),
        _ => false,
    }
}

fn matched_envelope(value: &Value, id: u64) -> Option<Map<String, Value>> {
    match value {
        Value::Object(object) => id_matches(object, id).then(|| object.clone()),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_object)
            .find(|object| id_matches(object, id))
            .cloned(),
        _ => None,
    }
}

/// Parses an `application/json` JSON-RPC response body; the `id` must match.
pub(crate) fn parse_json_body(body: &[u8], id: u64) -> Result<Map<String, Value>, ProviderError> {
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            truncate(
                &format!("Atomic Mail returned invalid JSON: {error}"),
                MAX_ERROR_CHARS,
            ),
        )
    })?;
    matched_envelope(&value, id).ok_or_else(|| {
        provider_error(
            502,
            "upstream_error",
            format!("MCP response id mismatch (expected {id})"),
        )
    })
}

/// Parses a `text/event-stream` response body: `data:` lines are concatenated per event,
/// comments/keep-alives are ignored, and the JSON-RPC object whose `id` matches wins.
pub(crate) fn parse_sse_body(body: &[u8], id: u64) -> Result<Map<String, Value>, ProviderError> {
    let text = String::from_utf8_lossy(body);
    let mut data_lines: Vec<&str> = Vec::new();
    let mut last_parse_error: Option<String> = None;
    let mut dispatch = |lines: &mut Vec<&str>| -> Option<Map<String, Value>> {
        if lines.is_empty() {
            return None;
        }
        let joined = lines.join("\n");
        lines.clear();
        let data = joined.trim();
        if data.is_empty() {
            return None;
        }
        match serde_json::from_str::<Value>(data) {
            Ok(value) => matched_envelope(&value, id),
            Err(error) => {
                last_parse_error = Some(error.to_string());
                None
            }
        }
    };
    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(envelope) = dispatch(&mut data_lines) {
                return Ok(envelope);
            }
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if let Some(envelope) = dispatch(&mut data_lines) {
        return Ok(envelope);
    }
    let detail = match last_parse_error {
        Some(error) => {
            format!("MCP SSE response has no matching id {id} (invalid JSON event: {error})")
        }
        None => format!("MCP SSE response has no matching id {id}"),
    };
    Err(provider_error(
        502,
        "upstream_error",
        truncate(&detail, MAX_ERROR_CHARS),
    ))
}

fn code_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A JSON-RPC `error` object → `provider-error{502, "upstream_error", message}` (bounded).
pub(crate) fn jsonrpc_error(error: &Value) -> ProviderError {
    let message = match error {
        Value::Object(object) => {
            let code = object.get("code").and_then(code_string);
            let text = object
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
            match (code, text) {
                (Some(code), Some(text)) => format!("MCP error {code}: {text}"),
                (Some(code), None) => format!("MCP error {code}"),
                (None, Some(text)) => text,
                (None, None) => error.to_string(),
            }
        }
        Value::String(text) => text.clone(),
        _ => error.to_string(),
    };
    provider_error(502, "upstream_error", truncate(&message, MAX_ERROR_CHARS))
}

fn default_error_code(status: u16) -> &'static str {
    match status {
        400 => "bad_request",
        401 => "unauthorized",
        402 => "payment_required",
        403 => "forbidden",
        404 => "not_found",
        408 => "timeout",
        422 => "validation_error",
        429 => "rate_limited",
        _ => "upstream_error",
    }
}

/// An HTTP failure preserves the upstream status, extracts a JSON `error`/`message`/
/// `detail`/`code` when the body is an error envelope, and otherwise keeps a bounded
/// copy of the body.
pub(crate) fn upstream_http_error(status: u16, body: &[u8]) -> ProviderError {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    let mut code: Option<String> = None;
    let mut message: Option<String> = None;
    if let Some(value) = parsed.as_ref() {
        if let Some(error) = value.get("error") {
            match error {
                Value::Object(object) => {
                    code = object.get("code").and_then(code_string);
                    message = object
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_string);
                }
                Value::String(text) if !text.trim().is_empty() => {
                    code = Some(text.trim().to_string());
                    message = Some(text.trim().to_string());
                }
                _ => {}
            }
        }
        if message.is_none() {
            for key in ["message", "detail"] {
                if let Some(text) = value
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                {
                    message = Some(text.to_string());
                    break;
                }
            }
        }
        if code.is_none() {
            code = value.get("code").and_then(code_string);
        }
    }
    let code = code.unwrap_or_else(|| default_error_code(status).to_string());
    let message = match message {
        Some(message) => message,
        None => {
            let text = String::from_utf8_lossy(body).trim().to_string();
            if text.is_empty() {
                format!("Atomic Mail returned HTTP {status}")
            } else {
                text
            }
        }
    };
    provider_error(status, &code, truncate(&message, MAX_ERROR_CHARS))
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::VecDeque;

    use super::*;

    /// One recorded mock request: URL, headers and parsed JSON body.
    pub(crate) type MockRequest = (String, Vec<(String, String)>, Value);

    /// Scripted transport: returns queued responses in order and records each request.
    pub(crate) struct MockTransport {
        responses: VecDeque<Result<Response, ProviderError>>,
        pub requests: Vec<MockRequest>,
    }

    impl MockTransport {
        pub(crate) fn new(responses: Vec<Result<Response, ProviderError>>) -> Self {
            MockTransport {
                responses: responses.into(),
                requests: Vec::new(),
            }
        }
    }

    impl Transport for MockTransport {
        fn post(
            &mut self,
            url: &str,
            headers: &[(String, String)],
            body: &[u8],
        ) -> Result<Response, ProviderError> {
            let request: Value = serde_json::from_slice(body).expect("request JSON");
            self.requests
                .push((url.to_string(), headers.to_vec(), request));
            self.responses
                .pop_front()
                .unwrap_or_else(|| Err(provider_error(500, "internal", "no scripted response")))
        }
    }

    pub(crate) fn json_response(value: Value) -> Response {
        Response {
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(&value).expect("json"),
        }
    }

    pub(crate) fn sse_response(events: &[Value]) -> Response {
        let mut body = String::new();
        body.push_str(": keep-alive\n\n");
        for event in events {
            body.push_str("event: message\n");
            body.push_str(&format!("data: {}\n\n", event));
        }
        Response {
            status: 200,
            headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
            body: body.into_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{MockTransport, json_response, sse_response};
    use super::*;

    const URL: &str = "https://mcp.atomicmail.ai/mcp";

    fn init_ok(id: u64) -> Response {
        json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "atomic-mail-mcp", "version": "0.1.0"}
            }
        }))
    }

    #[test]
    fn request_builders_and_headers_follow_the_protocol() {
        let request = rpc_request(7, "tools/call", json!({"name": "help", "arguments": {}}));
        assert_eq!(request["jsonrpc"], "2.0");
        assert_eq!(request["id"], 7);
        assert_eq!(request["method"], "tools/call");
        assert_eq!(request["params"]["name"], "help");
        assert_eq!(request["params"]["arguments"], json!({}));

        let params = initialize_params();
        assert_eq!(params["protocolVersion"], "2025-06-18");
        assert_eq!(params["capabilities"], json!({}));
        assert_eq!(params["clientInfo"]["name"], CLIENT_NAME);
        assert_eq!(params["clientInfo"]["version"], CLIENT_VERSION);

        let headers = request_headers("secret-key");
        assert!(headers.contains(&("authorization".to_string(), "Bearer secret-key".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
        assert!(headers.contains(&(
            "accept".to_string(),
            "application/json, text/event-stream".to_string()
        )));
        assert!(!headers.iter().any(|(name, _)| name == "mcp-session-id"));
    }

    #[test]
    fn json_body_is_parsed_and_id_matched() {
        let envelope =
            parse_json_body(br#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#, 3).expect("match");
        assert_eq!(envelope["result"]["ok"], true);
        // String ids are an allowed JSON-RPC spelling.
        assert!(parse_json_body(br#"{"jsonrpc":"2.0","id":"4","result":{}}"#, 4).is_ok());
        // A different id is an upstream protocol failure.
        let mismatch =
            parse_json_body(br#"{"jsonrpc":"2.0","id":2,"result":{}}"#, 3).expect_err("mismatch");
        assert_eq!(mismatch.status, 502);
        assert_eq!(mismatch.code, "upstream_error");
        assert!(mismatch.message.contains("id mismatch"));
        // Garbage is an upstream protocol failure, not a panic.
        let garbage = parse_json_body(b"<html>", 1).expect_err("garbage");
        assert_eq!(garbage.status, 502);
        assert_eq!(garbage.code, "upstream_error");
    }

    #[test]
    fn sse_body_concatenates_data_lines_and_picks_the_matching_id() {
        let body = concat!(
            ": keep-alive\n",
            "\n",
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n",
            "\n",
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"id\":1,\n",
            "data: \"result\":{\"protocolVersion\":\"2025-06-18\"}}\n",
            "\n",
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n",
        );
        let envelope = parse_sse_body(body.as_bytes(), 1).expect("matching id 1");
        assert_eq!(envelope["result"]["protocolVersion"], "2025-06-18");
        let envelope = parse_sse_body(body.as_bytes(), 2).expect("matching id 2");
        assert_eq!(envelope["result"]["tools"], json!([]));
        let missing = parse_sse_body(body.as_bytes(), 9).expect_err("no matching id");
        assert_eq!(missing.status, 502);
        assert_eq!(missing.code, "upstream_error");
        assert!(missing.message.contains("no matching id"));
        let invalid = parse_sse_body(
            b"data: {broken\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":5,\"result\":{}}\n\n",
            5,
        )
        .expect("later valid event wins");
        assert_eq!(invalid["id"], 5);
    }

    #[test]
    fn jsonrpc_error_maps_to_upstream_error() {
        let error = jsonrpc_error(&json!({"code": -32602, "message": "Invalid params"}));
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "MCP error -32602: Invalid params");

        let long = "x".repeat(5000);
        let bounded = jsonrpc_error(&json!({"code": -32000, "message": long}));
        assert!(bounded.message.chars().count() <= MAX_ERROR_CHARS + 1);
        assert!(bounded.message.ends_with('…'));

        let string = jsonrpc_error(&json!("unauthorized"));
        assert_eq!(string.message, "unauthorized");
    }

    #[test]
    fn http_failure_preserves_status_and_bounds_the_body() {
        let unauthorized = upstream_http_error(401, br#"{"error":"invalid_token"}"#);
        assert_eq!(unauthorized.status, 401);
        assert_eq!(unauthorized.code, "invalid_token");
        assert_eq!(unauthorized.message, "invalid_token");

        let detail = upstream_http_error(
            429,
            br#"{"error":{"code":"rate_limited","message":"slow down"}}"#,
        );
        assert_eq!(detail.status, 429);
        assert_eq!(detail.code, "rate_limited");
        assert_eq!(detail.message, "slow down");

        let plain = upstream_http_error(503, b"service unavailable");
        assert_eq!(plain.status, 503);
        assert_eq!(plain.code, "upstream_error");
        assert_eq!(plain.message, "service unavailable");

        let empty = upstream_http_error(500, b"");
        assert_eq!(empty.message, "Atomic Mail returned HTTP 500");

        let huge = upstream_http_error(502, &vec![b'y'; 5000]);
        assert!(huge.message.chars().count() <= MAX_ERROR_CHARS + 1);
        assert!(huge.message.ends_with('…'));
    }

    #[test]
    fn client_initializes_with_json_response_then_calls_tools() {
        let mut transport = MockTransport::new(vec![
            Ok(init_ok(1)),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "content": [{"type": "text", "text": "hello"}],
                    "isError": false
                }
            }))),
        ]);
        let mut client = Client::new(&mut transport, URL, "key");
        let outcome = client
            .call_tool("read_inbox", &Map::new())
            .expect("tools/call");
        assert!(!outcome.is_error);
        assert_eq!(
            outcome.content,
            vec![json!({"type": "text", "text": "hello"})]
        );
        assert_eq!(transport.requests.len(), 2);
        let (url, headers, initialize) = &transport.requests[0];
        assert_eq!(url, URL);
        assert!(headers.contains(&("authorization".to_string(), "Bearer key".to_string())));
        assert_eq!(initialize["method"], "initialize");
        assert_eq!(initialize["id"], 1);
        assert_eq!(initialize["params"]["protocolVersion"], "2025-06-18");
        let (_, _, call) = &transport.requests[1];
        assert_eq!(call["method"], "tools/call");
        assert_eq!(call["id"], 2);
        assert_eq!(call["params"]["name"], "read_inbox");
        assert_eq!(call["params"]["arguments"], json!({}));
    }

    #[test]
    fn client_maps_mcp_is_error_to_the_outcome_flag() {
        let mut transport = MockTransport::new(vec![
            Ok(sse_response(&[
                json!({"jsonrpc": "2.0", "id": 1, "result": {}}),
            ])),
            Ok(sse_response(&[
                json!({"jsonrpc": "2.0", "method": "notifications/progress"}),
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {
                        "content": [
                            {"type": "text", "text": "Message not found"},
                            {"type": "image", "data": "QUJD", "mimeType": "image/png"}
                        ],
                        "isError": true
                    }
                }),
            ])),
        ]);
        let mut client = Client::new(&mut transport, URL, "key");
        let mut args = Map::new();
        args.insert("message_id".to_string(), json!("m-1"));
        let outcome = client.call_tool("read_message", &args).expect("outcome");
        assert!(outcome.is_error);
        assert_eq!(outcome.content.len(), 2);
        assert_eq!(
            outcome.content[0],
            json!({"type": "text", "text": "Message not found"})
        );
        assert_eq!(
            outcome.content[1],
            json!({"type": "image", "data": "QUJD", "mimeType": "image/png"})
        );
        let call = &transport.requests[1].2;
        assert_eq!(call["params"]["name"], "read_message");
        assert_eq!(call["params"]["arguments"], json!({"message_id": "m-1"}));
    }

    #[test]
    fn client_maps_jsonrpc_error_and_http_error() {
        let mut transport = MockTransport::new(vec![
            Ok(init_ok(1)),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "error": {"code": -32602, "message": "Invalid params"}
            }))),
        ]);
        let mut client = Client::new(&mut transport, URL, "key");
        let error = client
            .call_tool("send_email", &Map::new())
            .expect_err("rpc error");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("Invalid params"));

        let mut transport = MockTransport::new(vec![Ok(Response {
            status: 401,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: br#"{"error":"invalid_token"}"#.to_vec(),
        })]);
        let mut client = Client::new(&mut transport, URL, "bad");
        let error = client.initialize().expect_err("http error");
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "invalid_token");
        assert_eq!(error.message, "invalid_token");
        assert_eq!(transport.requests.len(), 1);
    }

    #[test]
    fn tools_list_is_paginated_and_capped_at_ten_pages() {
        let page = |id: u64, tool: &str, cursor: Option<&str>| {
            let mut result = json!({
                "tools": [{
                    "name": tool,
                    "description": "tool",
                    "inputSchema": {"type": "object"},
                    "outputSchema": {"type": "object"}
                }]
            });
            if let Some(cursor) = cursor {
                result["nextCursor"] = json!(cursor);
            }
            json_response(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        };
        let mut transport = MockTransport::new(vec![
            Ok(init_ok(1)),
            Ok(page(2, "help", Some("c2"))),
            Ok(page(3, "read_inbox", Some("c3"))),
            Ok(page(4, "send_email", None)),
        ]);
        let mut client = Client::new(&mut transport, URL, "key");
        let tools = client.list_tools().expect("tools");
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, vec!["help", "read_inbox", "send_email"]);
        // initialize, page 1 (no cursor), page 2 (cursor c2), page 3 (cursor c3)
        assert_eq!(transport.requests.len(), 4);
        assert_eq!(transport.requests[1].2["params"], json!({}));
        assert_eq!(transport.requests[2].2["params"], json!({"cursor": "c2"}));
        assert_eq!(transport.requests[3].2["params"], json!({"cursor": "c3"}));

        // A server that never drops the cursor stops after 10 pages.
        let mut responses = vec![Ok(init_ok(1))];
        for page_index in 0..11u64 {
            responses.push(Ok(page(
                page_index + 2,
                &format!("tool_{page_index}"),
                Some(&format!("cursor_{page_index}")),
            )));
        }
        let mut transport = MockTransport::new(responses);
        let mut client = Client::new(&mut transport, URL, "key");
        let tools = client.list_tools().expect("capped");
        assert_eq!(tools.len(), 10);
        assert_eq!(tools[9].name, "tool_9");
        // initialize + exactly 10 tools/list pages
        assert_eq!(transport.requests.len(), 11);
        assert_eq!(
            transport.requests[10].2["params"],
            json!({"cursor": "cursor_8"})
        );
    }

    #[test]
    fn tools_list_skips_unnamed_and_duplicate_tools() {
        let mut transport = MockTransport::new(vec![
            Ok(init_ok(1)),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {"tools": [
                    {"name": "help", "inputSchema": {}},
                    {"description": "no name"},
                    {"name": "help", "description": "duplicate"},
                    {"name": "read_inbox", "inputSchema": "bad", "outputSchema": 3}
                ]}
            }))),
        ]);
        let mut client = Client::new(&mut transport, URL, "key");
        let tools = client.list_tools().expect("tools");
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "help");
        assert_eq!(tools[1].name, "read_inbox");
        assert_eq!(
            tools[1].input_schema,
            json!({"type": "object", "additionalProperties": true})
        );
        assert_eq!(tools[1].output_schema, None);
    }
}
