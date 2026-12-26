//! F5: provider-host host-api security and limit branches — `http_fetch` redirect
//! allowlist and redirect cap (SSRF guard), the 64 MiB response cap, `ws_connect` header
//! validation, and `ws-handle` send/recv/close/binary/closed/error frames — against
//! loopback HTTP/WebSocket stubs.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use atomic_router_provider_host::bindings::atomic_router::provider::host_api::{
    Host, HostWsHandle, HostWsHandleWithStore, HttpRequest, WsMessage,
};
use atomic_router_provider_host::host_api::HostState;
use atomic_router_provider_host::{CallContext, HostConfig, ProviderHost};
use atomic_router_shared::settings::{SettingsSnapshot, SettingsSource};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use wasmtime::component::{HasSelf, Resource};

struct EmptySettings;

impl SettingsSource for EmptySettings {
    fn snapshot(&self, _plugin_key: &str) -> SettingsSnapshot {
        SettingsSnapshot::new()
    }
}

fn host_state(hosts: Vec<String>) -> HostState {
    let config = HostConfig {
        cpu_budget_ms: 1_000,
        memory_mib: 64,
        max_instances: 4,
        describe_ms: 5_000,
        install_ms: 5_000,
        sync_ms: 5_000,
        tool_run_ms: 5_000,
        media_ms: 5_000,
        decision_ms: 5_000,
        audio_ms: 5_000,
        embedding_ms: 5_000,
        total_ms: 10_000,
    };
    let host = ProviderHost::new(config, Arc::new(EmptySettings)).expect("provider host");
    HostState {
        ctx: wasmtime_wasi::WasiCtxBuilder::new().build(),
        table: wasmtime::component::ResourceTable::new(),
        settings: SettingsSnapshot::new(),
        plugin_key: "test-plugin".to_string(),
        hosts,
        limits: wasmtime::StoreLimitsBuilder::new().build(),
        host,
        call: CallContext::default(),
        cpu_remaining: Arc::new(AtomicU64::new(2_000_000)),
    }
}

fn request(url: String) -> HttpRequest {
    HttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![],
        body: None,
    }
}

type Respond = Arc<
    dyn for<'a> Fn(&'a str, &'a mut TcpStream) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
        + Send
        + Sync,
>;

/// Loopback HTTP server; `respond(path, stream)` writes the response.
async fn http_server(
    respond: impl for<'a> Fn(
        &'a str,
        &'a mut TcpStream,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
    + Send
    + Sync
    + 'static,
) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let port = listener.local_addr().unwrap().port();
    let respond: Respond = Arc::new(respond);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let respond = Arc::clone(&respond);
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                let mut raw = Vec::new();
                loop {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            raw.extend_from_slice(&buffer[..n]);
                            if raw.windows(4).any(|window| window == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw);
                let path = text
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                respond(&path, &mut stream).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    port
}

async fn write_response(stream: &mut TcpStream, response: &[u8]) {
    let _ = stream.write_all(response).await;
}

#[tokio::test]
async fn http_fetch_redirect_allowlist_and_redirect_cap() {
    // Server B is NOT in the allowlist.
    let port_b = http_server(|_path, stream| {
        Box::pin(async move {
            write_response(stream, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
        })
    })
    .await;

    // Server A (allowlisted) redirects to B.
    let listener_a = TcpListener::bind("127.0.0.1:0").await.expect("bind a");
    let port_a = listener_a.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener_a.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 2048];
                let _ = stream.read(&mut buffer).await;
                let response = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_b}/final\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    let mut state = host_state(vec![format!("127.0.0.1:{port_a}")]);
    let error = state
        .http_fetch(request(format!("http://127.0.0.1:{port_a}/to-b")))
        .await
        .expect_err("redirect to a host outside the allowlist");
    // D228: redirects are followed manually and each hop is re-checked against the
    // allowlist, so the non-allowlisted target fails directly.
    assert!(
        error.contains("redirect target is not in the plugin's allowlist"),
        "{error}"
    );
    assert!(error.contains("127.0.0.1"), "{error}");

    // Self-referential server: `/loop` always redirects to `/loop`.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind loop");
    let loop_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 2048];
                let _ = stream.read(&mut buffer).await;
                let response = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{loop_port}/loop\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    let mut state = host_state(vec![format!("127.0.0.1:{loop_port}")]);
    let error = state
        .http_fetch(request(format!("http://127.0.0.1:{loop_port}/loop")))
        .await
        .expect_err("too many redirects");
    assert!(error.contains("too many redirects"), "{error}");

    // A host outside the allowlist is rejected before any connection.
    let error = state
        .http_fetch(request("http://127.0.0.1:9/".to_string()))
        .await
        .expect_err("host not allowlisted");
    assert!(error.contains("not in the plugin's allowlist"), "{error}");
}

#[tokio::test]
async fn http_fetch_returns_status_headers_body_and_maps_connection_error() {
    let port = http_server(|path, stream| {
        Box::pin(async move {
            let body = match path {
                "/echo" => "hello body",
                _ => "not found",
            };
            let raw = format!(
                "HTTP/1.1 201 Created\r\nX-Test: yes\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            write_response(stream, raw.as_bytes()).await;
        })
    })
    .await;
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let response = state
        .http_fetch(HttpRequest {
            method: "POST".to_string(),
            url: format!("http://127.0.0.1:{port}/echo"),
            headers: vec![("x-custom".to_string(), "v".to_string())],
            body: Some(b"payload".to_vec()),
        })
        .await
        .expect("http ok");
    assert_eq!(response.status, 201);
    assert_eq!(response.body, b"hello body");
    assert!(
        response
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("x-test") && value == "yes"),
        "{:?}",
        response.headers
    );

    // Connection refused surfaces as Err.
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut state = host_state(vec![format!("127.0.0.1:{closed_port}")]);
    let error = state
        .http_fetch(request(format!("http://127.0.0.1:{closed_port}/")))
        .await
        .expect_err("connection refused");
    assert!(!error.is_empty());
}

#[tokio::test]
async fn http_fetch_enforces_the_64_mib_response_cap() {
    const CHUNK: usize = 1024 * 1024;
    let port = http_server(|_path, stream| {
        Box::pin(async move {
            let total = 64 * 1024 * 1024 + 1;
            let headers = format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\n\r\n");
            if stream.write_all(headers.as_bytes()).await.is_err() {
                return;
            }
            let chunk = vec![b'a'; CHUNK];
            let mut remaining = total;
            while remaining > 0 {
                let size = remaining.min(CHUNK);
                if stream.write_all(&chunk[..size]).await.is_err() {
                    return;
                }
                remaining -= size;
            }
        })
    })
    .await;
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let error = state
        .http_fetch(request(format!("http://127.0.0.1:{port}/big")))
        .await
        .expect_err("oversized body");
    assert!(
        error.contains("response body exceeds 67108864 bytes"),
        "{error}"
    );
}

fn ws_url(port: u16, path: &str) -> String {
    format!("ws://127.0.0.1:{port}{path}")
}

/// Loopback WebSocket server: accepts the upgrade, runs the script selected by path.
async fn ws_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let stream = stream;
                let mut peek = [0u8; 2048];
                let n = match stream.peek(&mut peek).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let head = String::from_utf8_lossy(&peek[..n]);
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                match path.as_str() {
                    "/frames" => {
                        let _ = socket.send(Message::Text("hello".into())).await;
                        let _ = socket.send(Message::Binary(vec![1, 2, 3].into())).await;
                        let _ = socket.send(Message::Ping(vec![9].into())).await;
                        let _ = socket.send(Message::Close(None)).await;
                        while let Some(Ok(_)) = socket.next().await {}
                    }
                    "/abrupt" => {
                        drop(socket);
                    }
                    "/binary-echo" => {
                        while let Some(Ok(message)) = socket.next().await {
                            if let Message::Binary(bytes) = message {
                                let _ = socket.send(Message::Binary(bytes)).await;
                            }
                        }
                    }
                    _ => while let Some(Ok(_)) = socket.next().await {},
                }
            });
        }
    });
    port
}

fn ws_message_text(text: &str) -> WsMessage {
    WsMessage {
        text: Some(text.to_string()),
        binary: None,
    }
}

fn test_engine() -> wasmtime::Engine {
    let mut config = wasmtime::Config::new();
    config.wasm_component_model_async(true);
    wasmtime::Engine::new(&config).expect("test engine")
}

#[tokio::test]
async fn ws_connect_validates_headers_and_url() {
    let port = ws_server().await;
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);

    // Invalid header name.
    let error = state
        .ws_connect(
            ws_url(port, "/echo"),
            vec![("bad name".to_string(), "v".to_string())],
        )
        .await
        .expect_err("invalid header name");
    assert!(!error.is_empty(), "{error}");
    // Invalid header value (newline).
    let error = state
        .ws_connect(
            ws_url(port, "/echo"),
            vec![("x-test".to_string(), "bad\nvalue".to_string())],
        )
        .await
        .expect_err("invalid header value");
    assert!(!error.is_empty(), "{error}");
    // Host not allowlisted.
    let error = state
        .ws_connect("ws://127.0.0.1:9/socket".to_string(), vec![])
        .await
        .expect_err("host not allowlisted");
    assert!(error.contains("not in the plugin's allowlist"), "{error}");

    // Upgrade refused with HTTP 403 and a body maps to the bounded error string.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let refuse_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer).await;
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 5\r\n\r\ndenied")
                .await;
        }
    });
    let mut state = host_state(vec![format!("127.0.0.1:{refuse_port}")]);
    let error = state
        .ws_connect(ws_url(refuse_port, "/socket"), vec![])
        .await
        .expect_err("upgrade refused");
    assert!(error.starts_with("HTTP error: 403 Forbidden"), "{error}");
    assert!(error.contains("denied"), "{error}");
}

#[tokio::test]
async fn ws_handle_send_empty_text_binary_close_and_closed_handle() {
    let port = ws_server().await;
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let handle = state
        .ws_connect(ws_url(port, "/echo"), vec![])
        .await
        .expect("ws connect");
    let rep = handle.rep();

    // Empty message is a no-op Ok.
    state
        .send(
            Resource::new_own(rep),
            WsMessage {
                text: None,
                binary: None,
            },
        )
        .await
        .expect("empty message is a no-op");
    // Text and binary frames send.
    state
        .send(Resource::new_own(rep), ws_message_text("text frame"))
        .await
        .expect("send text");
    state
        .send(
            Resource::new_own(rep),
            WsMessage {
                text: None,
                binary: Some(vec![4, 5, 6]),
            },
        )
        .await
        .expect("send binary");

    // Close the handle: the resource stays in the table with no stream.
    state.close(handle).await;
    let error = state
        .send(Resource::new_own(rep), ws_message_text("after close"))
        .await
        .expect_err("closed handle");
    assert_eq!(error, "ws-handle is closed");

    // Drop removes the resource; a later use errors.
    state
        .drop(Resource::new_own(rep))
        .await
        .expect("drop after close is fine");
    let error = state
        .send(Resource::new_own(rep), ws_message_text("after drop"))
        .await
        .expect_err("dropped handle");
    assert!(!error.is_empty(), "{error}");
}

#[tokio::test]
async fn ws_handle_recv_text_binary_close_closed_and_abrupt() {
    let port = ws_server().await;
    let engine = test_engine();

    // Text, binary, ping (skipped), close → Some(text), Some(binary), None.
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let handle = state
        .ws_connect(ws_url(port, "/frames"), vec![])
        .await
        .expect("ws connect frames");
    let rep = handle.rep();
    let mut store = wasmtime::Store::new(&engine, state);
    let (first, second, third) = store
        .run_concurrent(async |accessor| {
            let first = <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(
                accessor,
                Resource::new_own(rep),
            )
            .await
            .expect("recv text");
            let second = <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(
                accessor,
                Resource::new_own(rep),
            )
            .await
            .expect("recv binary");
            let third = <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(
                accessor,
                Resource::new_own(rep),
            )
            .await
            .expect("recv close");
            (first, second, third)
        })
        .await
        .expect("run_concurrent");
    assert_eq!(first.expect("text message").text.as_deref(), Some("hello"));
    let binary = second.expect("binary message");
    assert_eq!(binary.binary, Some(vec![1, 2, 3]));
    assert!(third.is_none(), "close yields None");

    // Binary round trip: client sends a binary frame, server echoes it, recv returns it.
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let handle = state
        .ws_connect(ws_url(port, "/binary-echo"), vec![])
        .await
        .expect("ws connect binary echo");
    state
        .send(
            Resource::new_own(handle.rep()),
            WsMessage {
                text: None,
                binary: Some(vec![4, 5, 6]),
            },
        )
        .await
        .expect("send binary");
    let mut store = wasmtime::Store::new(&engine, state);
    let echoed = store
        .run_concurrent(async |accessor| {
            <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(accessor, handle).await
        })
        .await
        .expect("run_concurrent binary echo")
        .expect("binary echo message")
        .expect("binary echo frame");
    assert_eq!(echoed.binary, Some(vec![4, 5, 6]));

    // Closed handle (after `close`) yields None immediately.
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let handle = state
        .ws_connect(ws_url(port, "/echo"), vec![])
        .await
        .expect("ws connect");
    let rep = handle.rep();
    state.close(handle).await;
    let handle = Resource::new_own(rep);
    let mut store = wasmtime::Store::new(&engine, state);
    let closed = store
        .run_concurrent(async |accessor| {
            <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(accessor, handle).await
        })
        .await
        .expect("run_concurrent closed");
    let closed = closed.expect("closed recv result");
    assert!(closed.is_none(), "closed handle recv is None");

    // Abrupt server close (no close handshake) surfaces an error frame or stream end.
    let mut state = host_state(vec![format!("127.0.0.1:{port}")]);
    let handle = state
        .ws_connect(ws_url(port, "/abrupt"), vec![])
        .await
        .expect("ws connect abrupt");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut store = wasmtime::Store::new(&engine, state);
    let result = store
        .run_concurrent(async |accessor| {
            <HasSelf<HostState> as HostWsHandleWithStore<HostState>>::recv(accessor, handle).await
        })
        .await
        .expect("run_concurrent abrupt");
    match result {
        Err(error) => assert!(!error.is_empty(), "{error}"),
        Ok(message) => assert!(message.is_none(), "{message:?}"),
    }
}

#[tokio::test]
async fn http_fetch_strips_credentials_on_cross_origin_redirect_only() {
    use std::sync::Mutex;
    let read_headers = |raw: &[u8]| -> Vec<String> {
        String::from_utf8_lossy(raw)
            .lines()
            .map(str::to_string)
            .collect()
    };

    // Server B (different port → different origin) captures the headers it receives.
    let listener_b = TcpListener::bind("127.0.0.1:0").await.expect("bind b");
    let cross_port = listener_b.local_addr().unwrap().port();
    let b_headers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let b_capture = Arc::clone(&b_headers);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener_b.accept().await else {
                break;
            };
            let b_capture = Arc::clone(&b_capture);
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                let mut raw = Vec::new();
                loop {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            raw.extend_from_slice(&buffer[..n]);
                            if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                *b_capture.lock().unwrap() = String::from_utf8_lossy(&raw)
                    .lines()
                    .map(str::to_string)
                    .collect();
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
                let _ = stream.shutdown().await;
            });
        }
    });

    let listener_a = TcpListener::bind("127.0.0.1:0").await.expect("bind a");
    let port_a = listener_a.local_addr().unwrap().port();
    let a_headers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let a_capture = Arc::clone(&a_headers);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener_a.accept().await else {
                break;
            };
            let a_capture = Arc::clone(&a_capture);
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                let mut raw = Vec::new();
                loop {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            raw.extend_from_slice(&buffer[..n]);
                            if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw);
                let path = text
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let response = match path.as_str() {
                    "/same" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_a}/final\r\nContent-Length: 0\r\n\r\n"
                    ),
                    "/cross" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{cross_port}/final\r\nContent-Length: 0\r\n\r\n"
                    ),
                    _ => {
                        *a_capture.lock().unwrap() = text.lines().map(str::to_string).collect();
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_string()
                    }
                };
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    let mut state = host_state(vec![
        format!("127.0.0.1:{port_a}"),
        format!("127.0.0.1:{cross_port}"),
    ]);
    let headers = vec![
        ("Authorization".to_string(), "Bearer secret".to_string()),
        ("x-api-key".to_string(), "key-secret".to_string()),
        ("x-other".to_string(), "keep".to_string()),
    ];
    // Same-origin redirect: credential headers stay.
    let response = state
        .http_fetch(HttpRequest {
            method: "GET".to_string(),
            url: format!("http://127.0.0.1:{port_a}/same"),
            headers: headers.clone(),
            body: None,
        })
        .await
        .expect("same-origin redirect");
    assert_eq!(response.status, 200);
    let same = a_headers.lock().unwrap().join("\n").to_ascii_lowercase();
    assert!(same.contains("authorization: bearer secret"), "{same}");
    assert!(same.contains("x-api-key: key-secret"), "{same}");
    assert!(same.contains("x-other: keep"), "{same}");

    // Cross-origin redirect: Authorization and x-api-key are stripped, others stay.
    let response = state
        .http_fetch(HttpRequest {
            method: "GET".to_string(),
            url: format!("http://127.0.0.1:{port_a}/cross"),
            headers,
            body: None,
        })
        .await
        .expect("cross-origin redirect");
    assert_eq!(response.status, 200);
    let cross = b_headers.lock().unwrap().join("\n").to_ascii_lowercase();
    assert!(
        !cross.contains("authorization:") && !cross.contains("x-api-key:"),
        "credentials must be stripped on cross-origin redirect:\n{cross}"
    );
    assert!(cross.contains("x-other: keep"), "{cross}");
    let _ = read_headers;
}
