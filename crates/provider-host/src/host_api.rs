//! The host-api imports: settings snapshot, allowlisted HTTP/WebSocket, log and clock
//! (provider-contract.md, D69, D102, D105).

use std::future::Future;
use std::sync::{Arc, atomic::AtomicU64};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atomic_router_shared::settings::SettingsSnapshot;
use wasmtime::component::{Accessor, HasSelf, Resource, ResourceTable};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::ProviderHost;
use crate::bindings::atomic_router::provider::host_api::{
    Host, HostWithStore, HostWsHandle, HostWsHandleWithStore, HttpRequest, HttpResponse, LogLevel,
    PluginCall, WsMessage,
};
use crate::bindings::atomic_router::provider::http_stream::{
    Host as HttpStreamHost, HostHttpStreamHandle, HostHttpStreamHandleWithStore, HttpStreamHead,
};
use crate::bindings::atomic_router::provider::types::{CallResult, ProviderError};
use crate::bindings::{HttpStreamHandle, WsHandle};
use crate::invoke::{CallContext, NestedResult};

/// Per-call store data: the settings snapshot taken at the call start, the WASI context,
/// the resource table (shared by WASI and `ws-handle`), the plugin's host allowlist and
/// the call context for nested `call-plugin` calls (D148).
pub struct HostState {
    pub ctx: WasiCtx,
    pub table: ResourceTable,
    pub settings: SettingsSnapshot,
    pub plugin_key: String,
    pub hosts: Vec<String>,
    pub limits: wasmtime::StoreLimits,
    pub host: ProviderHost,
    pub call: CallContext,
    /// Cumulative remaining CPU epoch ticks for this invocation (M-7).
    pub cpu_remaining: Arc<AtomicU64>,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

/// Maximum response body accepted from an allowlisted upstream (64 MiB).
pub const MAX_HTTP_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

/// Maximum bytes of an upstream WebSocket upgrade refusal body kept in the `ws-connect`
/// error string (D123).
pub const MAX_WS_ERROR_BODY_BYTES: usize = 2048;

/// Formats a `ws-connect` failure for the WIT `string` error channel: an HTTP upgrade
/// refusal carries the status text and a bounded, sanitized copy of the response body as
/// `HTTP error: <status> <reason>: <body>` (D123).
fn ws_connect_error(error: tokio_tungstenite::tungstenite::Error) -> String {
    match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            let mut message = format!("HTTP error: {}", response.status());
            if let Some(body) = response.body() {
                let body = sanitize_ws_error_body(body);
                if !body.is_empty() {
                    message.push_str(": ");
                    message.push_str(&body);
                }
            }
            message
        }
        other => other.to_string(),
    }
}

/// UTF-8-lossy, size-bounded and sanitized (control characters → spaces) refusal body.
fn sanitize_ws_error_body(body: &[u8]) -> String {
    let truncated = body.len() > MAX_WS_ERROR_BODY_BYTES;
    let slice = &body[..body.len().min(MAX_WS_ERROR_BODY_BYTES)];
    let text = String::from_utf8_lossy(slice);
    let mut out: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string();
    if truncated {
        out.push('…');
    }
    out
}

/// Checks `url` against the descriptor's `hosts` allowlist (provider-contract.md, S-05):
/// schemes `http`/`https`/`ws`/`wss`. An entry may carry an optional scheme
/// (`https://example.com`, `wss://host:443`): the request must use that scheme. A bare
/// entry matches any of the four schemes. A bare/no-port entry matches any port; a
/// `host:port` entry matches only that port. Parsed with the same URL parser reqwest uses
/// so no alternative authority spelling can bypass the allowlist.
pub fn url_allowed(url: &str, hosts: &[String]) -> Result<(), String> {
    let parsed =
        reqwest::Url::parse(url).map_err(|error| format!("invalid url {url:?}: {error}"))?;
    let scheme = parsed.scheme();
    if !matches!(scheme, "http" | "https" | "ws" | "wss") {
        return Err(format!("url scheme {scheme:?} is not allowed"));
    }
    let Some(host) = parsed.host_str() else {
        return Err(format!("invalid url {url:?}: missing host"));
    };
    let host = host.to_ascii_lowercase();
    let port = parsed.port_or_known_default();
    for entry in hosts {
        let entry = entry.to_ascii_lowercase();
        let rest = match entry.split_once("://") {
            Some((entry_scheme, rest)) => {
                if entry_scheme != scheme {
                    continue;
                }
                rest
            }
            None => entry.as_str(),
        };
        match rest.rsplit_once(':') {
            Some((entry_host, entry_port)) => {
                if entry_host == host && entry_port.parse::<u16>().ok() == port {
                    return Ok(());
                }
            }
            None => {
                if rest == host {
                    return Ok(());
                }
            }
        }
    }
    Err(format!("host {host:?} is not in the plugin's allowlist"))
}

/// Timeout around one `ws-connect` upgrade and one `ws-handle.send` call (L-8).
const WS_OPERATION_TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum bytes of a guest `log` message forwarded to tracing (S-11): longer messages are
/// truncated and control characters become spaces so a plugin cannot forge multi-line
/// log records.
const MAX_LOG_MESSAGE_BYTES: usize = 8192;

fn sanitize_log_message(message: &str) -> String {
    let truncated = message.len() > MAX_LOG_MESSAGE_BYTES;
    let end = message
        .char_indices()
        .map(|(i, c)| (i + c.len_utf8(), c))
        .take_while(|(i, _)| *i <= MAX_LOG_MESSAGE_BYTES)
        .map(|(i, _)| i)
        .last()
        .unwrap_or(0);
    let mut out: String = message[..end]
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if truncated {
        out.push('…');
    }
    out
}

fn header_pairs(headers: &reqwest::header::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

/// `(scheme, host, port)` of a URL; `None` for an unparseable URL.
fn url_origin(url: &str) -> Option<(String, String, Option<u16>)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    Some((
        parsed.scheme().to_string(),
        parsed.host_str().unwrap_or_default().to_string(),
        parsed.port_or_known_default(),
    ))
}

impl Host for HostState {
    fn get_setting(&mut self, name: String) -> impl Future<Output = Option<String>> + Send {
        let value = self.settings.get(&name).map(str::to_string);
        async move { value }
    }

    fn http_fetch(
        &mut self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, String>> + Send {
        let hosts = self.hosts.clone();
        async move {
            url_allowed(&request.url, &hosts)?;
            let client = self.host.http_client();
            let mut method = reqwest::Method::from_bytes(request.method.as_bytes())
                .map_err(|error| format!("invalid method: {error}"))?;
            let mut body = request.body;
            let mut current = request.url;
            let mut headers = request.headers;
            let mut origin = url_origin(&current);
            let mut redirects = 0usize;
            loop {
                let mut builder = client.request(method.clone(), &current);
                for (name, value) in &headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                if let Some(body) = &body {
                    builder = builder.body(body.clone());
                }
                let mut response = builder.send().await.map_err(|error| error.to_string())?;
                let status = response.status();
                if status.is_redirection() && status.as_u16() != 304 {
                    if redirects >= 10 {
                        return Err("too many redirects".to_string());
                    }
                    let Some(location) = response.headers().get(reqwest::header::LOCATION) else {
                        return Err(format!("redirect {} without Location", status.as_u16()));
                    };
                    let location = location.to_str().map_err(|error| error.to_string())?;
                    let next = reqwest::Url::parse(&current)
                        .and_then(|base| base.join(location))
                        .map_err(|error| format!("invalid redirect from {current}: {error}"))?;
                    url_allowed(next.as_str(), &hosts).map_err(|error| {
                        format!("redirect target is not in the plugin's allowlist: {error}")
                    })?;
                    // L12: strip credential headers when the redirect changes origin
                    // (scheme/host/port); same-origin redirects keep them.
                    let next_origin = url_origin(next.as_str());
                    if next_origin != origin {
                        headers.retain(|(name, _)| {
                            !name.eq_ignore_ascii_case("authorization")
                                && !name.eq_ignore_ascii_case("x-api-key")
                        });
                        origin = next_origin;
                    }
                    if matches!(status.as_u16(), 301..=303) && method != reqwest::Method::HEAD {
                        method = reqwest::Method::GET;
                        body = None;
                    }
                    current = next.to_string();
                    redirects += 1;
                    continue;
                }
                let status = status.as_u16();
                let headers = header_pairs(response.headers());
                let mut body = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
                    if body.len() + chunk.len() > MAX_HTTP_RESPONSE_BYTES {
                        return Err(format!(
                            "response body exceeds {MAX_HTTP_RESPONSE_BYTES} bytes"
                        ));
                    }
                    body.extend_from_slice(&chunk);
                }
                return Ok(HttpResponse {
                    status,
                    headers,
                    body,
                });
            }
        }
    }

    fn ws_connect(
        &mut self,
        url: String,
        headers: Vec<(String, String)>,
    ) -> impl Future<Output = Result<Resource<WsHandle>, String>> + Send {
        let hosts = self.hosts.clone();
        let table = &mut self.table;
        async move {
            url_allowed(&url, &hosts)?;
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = url
                .as_str()
                .into_client_request()
                .map_err(|error| error.to_string())?;
            for (name, value) in headers {
                let name =
                    tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(name.as_bytes())
                        .map_err(|error| error.to_string())?;
                let value = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(&value)
                    .map_err(|error| error.to_string())?;
                request.headers_mut().append(name, value);
            }
            let (stream, _) = tokio::time::timeout(
                WS_OPERATION_TIMEOUT,
                tokio_tungstenite::connect_async(request),
            )
            .await
            .map_err(|_| "ws connect timed out".to_string())?
            .map_err(ws_connect_error)?;
            table
                .push(WsHandle {
                    stream: Some(stream),
                })
                .map_err(|error| error.to_string())
        }
    }

    fn log(&mut self, level: LogLevel, message: String) -> impl Future<Output = ()> + Send {
        let plugin_key = self.plugin_key.clone();
        let message = sanitize_log_message(&message);
        async move {
            match level {
                LogLevel::Trace => tracing::trace!(plugin = %plugin_key, "{message}"),
                LogLevel::Debug => tracing::debug!(plugin = %plugin_key, "{message}"),
                LogLevel::Info => tracing::info!(plugin = %plugin_key, "{message}"),
                LogLevel::Warn => tracing::warn!(plugin = %plugin_key, "{message}"),
                LogLevel::Error => tracing::error!(plugin = %plugin_key, "{message}"),
            }
        }
    }

    fn now_ms(&mut self) -> impl Future<Output = u64> + Send {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        async move { now }
    }
}

impl HostWsHandle for HostState {
    fn send(
        &mut self,
        handle: Resource<WsHandle>,
        message: WsMessage,
    ) -> impl Future<Output = Result<(), String>> + Send {
        let state: &mut Self = self;
        async move {
            use futures_util::SinkExt;
            let ws = state
                .table
                .get_mut(&handle)
                .map_err(|error| error.to_string())?;
            let stream = ws
                .stream
                .as_mut()
                .ok_or_else(|| "ws-handle is closed".to_string())?;
            let outgoing = match (message.text, message.binary) {
                (Some(text), _) => tokio_tungstenite::tungstenite::Message::text(text),
                (None, Some(binary)) => tokio_tungstenite::tungstenite::Message::binary(binary),
                (None, None) => return Ok(()),
            };
            tokio::time::timeout(WS_OPERATION_TIMEOUT, stream.send(outgoing))
                .await
                .map_err(|_| "ws send timed out".to_string())?
                .map_err(|error| error.to_string())
        }
    }

    fn close(&mut self, handle: Resource<WsHandle>) -> impl Future<Output = ()> + Send {
        let state: &mut Self = self;
        async move {
            if let Ok(ws) = state.table.get_mut(&handle)
                && let Some(mut stream) = ws.stream.take()
            {
                let _ = tokio::time::timeout(WS_OPERATION_TIMEOUT, stream.close(None)).await;
            }
        }
    }

    fn drop(
        &mut self,
        rep: Resource<WsHandle>,
    ) -> impl Future<Output = wasmtime::Result<()>> + Send {
        let result = self
            .table
            .delete(rep)
            .map(|_| ())
            .map_err(wasmtime::Error::from);
        async move { result }
    }
}

impl HostWithStore<HostState> for HasSelf<HostState> {
    async fn call_plugin(
        accessor: &Accessor<HostState, Self>,
        call: PluginCall,
    ) -> Result<CallResult, ProviderError> {
        let (host, context, caller_key) = accessor.with(|mut view| {
            let state = view.get();
            (
                state.host.clone(),
                state.call.clone(),
                state.plugin_key.clone(),
            )
        });
        let result = host.call_plugin(&caller_key, &context, &call).await?;
        match result {
            NestedResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
            NestedResult::Stream(items) => {
                let reader = accessor
                    .with(|mut view| wasmtime::component::StreamReader::new(&mut view, items));
                match reader {
                    Ok(reader) => Ok(CallResult::Stream(reader)),
                    Err(error) => Err(ProviderError {
                        status: 502,
                        code: "dependency_error".to_string(),
                        message: format!("create dependency stream: {error}"),
                    }),
                }
            }
        }
    }
}

impl HostWsHandleWithStore<HostState> for HasSelf<HostState> {
    fn recv(
        accessor: &Accessor<HostState, Self>,
        handle: Resource<WsHandle>,
    ) -> impl Future<Output = Result<Option<WsMessage>, String>> + Send {
        let accessor = accessor.with_getter::<Self>(accessor.getter());
        async move {
            use futures_util::Stream;
            std::future::poll_fn(|cx| {
                let step: Result<Option<Option<WsMessage>>, String> = accessor.with(|mut view| {
                    let state = view.get();
                    let ws = state
                        .table
                        .get_mut(&handle)
                        .map_err(|error| error.to_string())?;
                    let Some(stream) = ws.stream.as_mut() else {
                        return Ok(Some(None));
                    };
                    loop {
                        match std::pin::Pin::new(&mut *stream).poll_next(cx) {
                            std::task::Poll::Pending => return Ok(None),
                            std::task::Poll::Ready(None) => return Ok(Some(None)),
                            std::task::Poll::Ready(Some(Ok(
                                tokio_tungstenite::tungstenite::Message::Text(text),
                            ))) => {
                                return Ok(Some(Some(WsMessage {
                                    text: Some(text.to_string()),
                                    binary: None,
                                })));
                            }
                            std::task::Poll::Ready(Some(Ok(
                                tokio_tungstenite::tungstenite::Message::Binary(bytes),
                            ))) => {
                                return Ok(Some(Some(WsMessage {
                                    text: None,
                                    binary: Some(bytes.to_vec()),
                                })));
                            }
                            std::task::Poll::Ready(Some(Ok(
                                tokio_tungstenite::tungstenite::Message::Close(_),
                            ))) => return Ok(Some(None)),
                            std::task::Poll::Ready(Some(Ok(_))) => continue,
                            std::task::Poll::Ready(Some(Err(error))) => {
                                return Err(error.to_string());
                            }
                        }
                    }
                });
                match step {
                    Ok(None) => std::task::Poll::Pending,
                    Ok(Some(item)) => std::task::Poll::Ready(Ok(item)),
                    Err(error) => std::task::Poll::Ready(Err(error)),
                }
            })
            .await
        }
    }
}

// ---------------------------------------------------------------------------------------
// http-stream: a response body read chunk by chunk (D348)
// ---------------------------------------------------------------------------------------

impl HttpStreamHost for HostState {
    fn open(
        &mut self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<(HttpStreamHead, Resource<HttpStreamHandle>), String>> + Send
    {
        let hosts = self.hosts.clone();
        let client = self.host.http_client();
        let table = &mut self.table;
        async move {
            url_allowed(&request.url, &hosts)?;
            let mut method = reqwest::Method::from_bytes(request.method.as_bytes())
                .map_err(|error| format!("invalid method: {error}"))?;
            let mut body = request.body;
            let mut current = request.url;
            let mut headers = request.headers;
            let mut origin = url_origin(&current);
            let mut redirects = 0usize;
            loop {
                let mut builder = client.request(method.clone(), &current);
                for (name, value) in &headers {
                    builder = builder.header(name.as_str(), value.as_str());
                }
                if let Some(body) = &body {
                    builder = builder.body(body.clone());
                }
                let mut response = builder.send().await.map_err(|error| error.to_string())?;
                let status = response.status();
                if status.is_redirection() && status.as_u16() != 304 {
                    if redirects >= 10 {
                        return Err("too many redirects".to_string());
                    }
                    let Some(location) = response.headers().get(reqwest::header::LOCATION) else {
                        return Err(format!("redirect {} without Location", status.as_u16()));
                    };
                    let location = location.to_str().map_err(|error| error.to_string())?;
                    let next = reqwest::Url::parse(&current)
                        .and_then(|base| base.join(location))
                        .map_err(|error| format!("invalid redirect from {current}: {error}"))?;
                    url_allowed(next.as_str(), &hosts).map_err(|error| {
                        format!("redirect target is not in the plugin's allowlist: {error}")
                    })?;
                    let next_origin = url_origin(next.as_str());
                    if next_origin != origin {
                        headers.retain(|(name, _)| {
                            !name.eq_ignore_ascii_case("authorization")
                                && !name.eq_ignore_ascii_case("x-api-key")
                        });
                        origin = next_origin;
                    }
                    if matches!(status.as_u16(), 301..=303) && method != reqwest::Method::HEAD {
                        method = reqwest::Method::GET;
                        body = None;
                    }
                    current = next.to_string();
                    redirects += 1;
                    continue;
                }
                let head = HttpStreamHead {
                    status: status.as_u16(),
                    headers: header_pairs(response.headers()),
                };
                let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, String>>(16);
                tokio::spawn(async move {
                    loop {
                        match response.chunk().await {
                            Ok(Some(chunk)) => {
                                if tx.send(Ok(chunk.to_vec())).await.is_err() {
                                    break;
                                }
                            }
                            Ok(None) => break,
                            Err(error) => {
                                let _ = tx.send(Err(error.to_string())).await;
                                break;
                            }
                        }
                    }
                });
                let handle = table
                    .push(HttpStreamHandle {
                        receiver: std::sync::Arc::new(tokio::sync::Mutex::new(rx)),
                    })
                    .map_err(|error| error.to_string())?;
                return Ok((head, handle));
            }
        }
    }
}

impl HostHttpStreamHandle for HostState {
    async fn close(&mut self, _handle: Resource<HttpStreamHandle>) {}

    fn drop(
        &mut self,
        rep: Resource<HttpStreamHandle>,
    ) -> impl Future<Output = wasmtime::Result<()>> + Send {
        let result = self
            .table
            .delete(rep)
            .map(|_| ())
            .map_err(wasmtime::Error::from);
        async move { result }
    }
}

impl HostHttpStreamHandleWithStore<HostState> for HasSelf<HostState> {
    fn next(
        accessor: &Accessor<HostState>,
        handle: Resource<HttpStreamHandle>,
    ) -> impl Future<Output = Result<Option<Vec<u8>>, String>> + Send {
        let receiver = accessor.with(|mut view| {
            let state = view.get();
            state
                .table
                .get(&handle)
                .map(|handle| handle.receiver.clone())
                .map_err(|error| error.to_string())
        });
        async move {
            let receiver = receiver?;
            let mut rx = receiver.lock().await;
            match rx.recv().await {
                Some(Ok(bytes)) => Ok(Some(bytes)),
                Some(Err(error)) => Err(error),
                None => Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_WS_ERROR_BODY_BYTES, sanitize_ws_error_body, url_allowed, ws_connect_error};

    fn http_error(status: u16, body: Option<Vec<u8>>) -> tokio_tungstenite::tungstenite::Error {
        let response = tokio_tungstenite::tungstenite::http::Response::builder()
            .status(status)
            .body(body)
            .expect("response");
        tokio_tungstenite::tungstenite::Error::Http(Box::new(response))
    }

    #[test]
    fn ws_connect_error_carries_status_text_and_sanitized_bounded_body() {
        let body = br#"{"error":{"message":"Realtime sessions are available to accounts","type":"invalid_request_error","param":null,"code":"realtime_not_eligible"}}"#;
        let message = ws_connect_error(http_error(403, Some(body.to_vec())));
        assert!(
            message.starts_with("HTTP error: 403 Forbidden: "),
            "{message}"
        );
        assert!(message.contains("realtime_not_eligible"), "{message}");
        assert!(
            message.contains("Realtime sessions are available"),
            "{message}"
        );

        let empty = ws_connect_error(http_error(403, Some(Vec::new())));
        assert_eq!(empty, "HTTP error: 403 Forbidden");
        let none = ws_connect_error(http_error(404, None));
        assert_eq!(none, "HTTP error: 404 Not Found");

        let big = format!("{}\n\t{}", "a".repeat(5000), "b".repeat(100));
        let message = ws_connect_error(http_error(502, Some(big.into_bytes())));
        assert!(
            message.starts_with("HTTP error: 502 Bad Gateway: "),
            "{message}"
        );
        assert!(
            message.len() <= "HTTP error: 502 Bad Gateway: ".len() + MAX_WS_ERROR_BODY_BYTES + 4
        );
        assert!(!message.chars().any(char::is_control), "{message:?}");
        assert!(message.ends_with('…'), "{message}");

        let sanitized = sanitize_ws_error_body(b"  a\n\tb  ");
        assert_eq!(sanitized, "a  b");
    }

    #[tokio::test]
    async fn ws_connect_surfaces_403_upgrade_refusal_body_from_a_real_socket() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body = r#"{"error":{"message":"not eligible","type":"invalid_request_error","param":null,"code":"realtime_not_eligible"}}"#;
        let response = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            socket
                .write_all(response.as_bytes())
                .await
                .expect("write refusal");
            let _ = socket.shutdown().await;
        });
        let error = tokio_tungstenite::connect_async(format!("ws://{addr}/realtime?model=x"))
            .await
            .expect_err("upgrade refused");
        server.await.expect("server task");
        let message = ws_connect_error(error);
        assert!(
            message.starts_with("HTTP error: 403 Forbidden: "),
            "{message}"
        );
        assert!(message.contains("realtime_not_eligible"), "{message}");
        assert!(message.contains("not eligible"), "{message}");
    }

    #[test]
    fn allowlist_matching() {
        let hosts = vec!["127.0.0.1".to_string()];
        assert!(url_allowed("http://127.0.0.1:8080/x", &hosts).is_ok());
        assert!(url_allowed("https://127.0.0.1/x", &hosts).is_ok());
        assert!(url_allowed("ws://127.0.0.1:9000/realtime", &hosts).is_ok());
        assert!(url_allowed("wss://127.0.0.1/realtime", &hosts).is_ok());
        assert!(url_allowed("http://evil.example/x", &hosts).is_err());
        assert!(url_allowed("http://127.0.0.1.evil.example/x", &hosts).is_err());
        assert!(url_allowed("ftp://127.0.0.1/x", &hosts).is_err());
        // Same parser as reqwest: a backslash does not end the authority.
        assert!(url_allowed("http://evil.com\\@127.0.0.1/", &hosts).is_err());

        let ported = vec!["example.com:443".to_string()];
        assert!(url_allowed("https://example.com/x", &ported).is_ok());
        assert!(url_allowed("http://example.com/x", &ported).is_err());
        assert!(url_allowed("https://example.com:443/x", &ported).is_ok());
        assert!(url_allowed("https://example.com:8443/x", &ported).is_err());

        let multi = vec![
            "example.com:443".to_string(),
            "example.com:8443".to_string(),
        ];
        assert!(url_allowed("https://example.com:8443/x", &multi).is_ok());
        assert!(url_allowed("https://example.com:444/x", &multi).is_err());

        // S-05: scheme-qualified entries require that scheme; bare entries keep any
        // scheme/any port.
        let schemed = vec!["https://api.example.com".to_string()];
        assert!(url_allowed("https://api.example.com/v1", &schemed).is_ok());
        assert!(url_allowed("https://api.example.com:8443/v1", &schemed).is_ok());
        assert!(url_allowed("http://api.example.com/v1", &schemed).is_err());
        assert!(url_allowed("wss://api.example.com/v1", &schemed).is_err());
        let wss = vec!["wss://ws.example.com:443".to_string()];
        assert!(url_allowed("wss://ws.example.com/realtime", &wss).is_ok());
        assert!(url_allowed("ws://ws.example.com/realtime", &wss).is_err());
        assert!(url_allowed("wss://ws.example.com:444/realtime", &wss).is_err());
        let bare = vec!["api.example.com".to_string()];
        assert!(url_allowed("http://api.example.com/v1", &bare).is_ok());
        assert!(url_allowed("https://api.example.com/v1", &bare).is_ok());
        assert!(url_allowed("ws://api.example.com/v1", &bare).is_ok());
    }

    #[test]
    fn log_messages_are_bounded_and_single_line() {
        let long = format!("a\nb{}", "x".repeat(20_000));
        let sanitized = super::sanitize_log_message(&long);
        assert!(!sanitized.contains('\n'));
        assert!(sanitized.len() <= super::MAX_LOG_MESSAGE_BYTES + 4);
        assert!(sanitized.ends_with('…'));
    }
}
