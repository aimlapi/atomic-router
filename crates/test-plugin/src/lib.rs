//! Test-double wasm provider module used by integration tests (P1, D98, D107).
//!
//! Descriptor: six models, the `echo` tool and `image` media entries, the
//! `test-skill` skill, four settings and the `127.0.0.1` host. `install()`
//! calls `GET {upstream_url}/install`; `invoke()` checks `api_key`, applies the
//! chat-only `behavior` overrides and otherwise forwards to `{upstream_url}`.
//! The `incompatible` feature makes `describe().contract` return a 0.1.0
//! string while the module stays typed by the 0.2.0 WIT package.
//! The `dynamic` feature declares `catalog_ttl_s = 3600`: `sync()` writes the
//! `catalog_json` setting to `/data/catalog.json` atomically (no-op when `api_key`
//! is unset or `catalog_json` is empty; `sync_behavior` forces `error`/`trap`/`timeout`)
//! and `describe()` returns the static descriptor plus the snapshot entries (D147).

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const INCOMPATIBLE_CONTRACT: &str = "atomic-router:provider@0.1.0";
const DYNAMIC_CATALOG_TTL_S: u32 = 3600;
const DEFAULT_UPSTREAM: &str = "http://127.0.0.1:18080";

fn price(rules: &[(&str, f64, f64)]) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: rules
            .iter()
            .map(|(measure, rate, per)| PriceRule {
                measure: (*measure).to_string(),
                rate: *rate,
                per: *per,
            })
            .collect(),
    }
}

fn setting(
    name: &str,
    kind: SettingKind,
    required: bool,
    default: Option<&str>,
    description: &str,
) -> Setting {
    Setting {
        name: name.to_string(),
        kind,
        required,
        default: default.map(str::to_string),
        description: Some(description.to_string()),
    }
}

fn descriptor() -> Descriptor {
    let contract = if cfg!(feature = "incompatible") {
        INCOMPATIBLE_CONTRACT
    } else {
        CONTRACT
    };
    let mut entries = vec![
        Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: "echo".to_string(),
                description: "Echo the arguments back".to_string(),
                input_schema: r#"{"type":"object"}"#.to_string(),
                output_schema: None,
                tags: vec!["echo".to_string(), "test".to_string()],
                price: price(&[("calls", 0.01, 1.0)]),
                timeout_ms: None,
            },
        },
        Entry {
            kind: EntryKind::Media,
            manifest: Manifest {
                name: "image".to_string(),
                description: "Generate an image".to_string(),
                input_schema: r#"{"type":"object"}"#.to_string(),
                output_schema: None,
                tags: vec!["image".to_string(), "media".to_string()],
                price: price(&[("calls", 0.01, 1.0)]),
                timeout_ms: None,
            },
        },
    ];
    #[cfg(feature = "oauth")]
    {
        entries.push(Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: "oauth_probe".to_string(),
                description:
                    "Call {upstream}/mcp/probe with Authorization: Bearer <get_setting(oauth)>"
                        .to_string(),
                input_schema: r#"{"type":"object"}"#.to_string(),
                output_schema: None,
                tags: vec!["oauth".to_string(), "test".to_string()],
                price: price(&[("calls", 0.0, 1.0)]),
                timeout_ms: None,
            },
        });
    }
    entries.extend(snapshot_entries());
    #[cfg(feature = "dep-caller")]
    {
        entries.push(Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: "call_dep".to_string(),
                description: "Call the declared dependency's dep_echo tool".to_string(),
                input_schema: r#"{"type":"object","properties":{"message":{"type":"string"},"fail":{"type":"boolean"},"slow":{"type":"boolean"},"missing_entry":{"type":"boolean"},"missing_model":{"type":"boolean"}}}"#.to_string(),
                output_schema: None,
                tags: vec!["dependency".to_string(), "test".to_string()],
                price: price(&[("calls", 0.0, 1.0)]),
                timeout_ms: None,
            },
        });
        entries.push(Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: "dep_echo".to_string(),
                description: "Forward to the declared dependency's dep_echo tool".to_string(),
                input_schema: r#"{"type":"object","properties":{"message":{"type":"string"},"fail":{"type":"boolean"}}}"#.to_string(),
                output_schema: None,
                tags: vec!["dependency".to_string(), "test".to_string()],
                price: price(&[("calls", 0.0, 1.0)]),
                timeout_ms: None,
            },
        });
        entries.push(Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: "call_undeclared".to_string(),
                description: "Call an undeclared dependency key through call-plugin".to_string(),
                input_schema: r#"{"type":"object","properties":{}}"#.to_string(),
                output_schema: None,
                tags: vec!["dependency".to_string(), "test".to_string()],
                price: price(&[("calls", 0.0, 1.0)]),
                timeout_ms: None,
            },
        });
    }
    #[allow(unused_mut)]
    let mut settings = vec![
        setting(
            "upstream_url",
            SettingKind::Url,
            false,
            Some(DEFAULT_UPSTREAM),
            "Fake upstream base URL",
        ),
        setting("api_key", SettingKind::Secret, true, None, "API key"),
        setting(
            "behavior",
            SettingKind::String,
            false,
            Some("ok"),
            "Chat behavior override",
        ),
        setting(
            "tool_name",
            SettingKind::String,
            false,
            Some(""),
            "Tool name emitted by the tool_call behavior",
        ),
    ];
    #[cfg(feature = "dynamic")]
    {
        settings.push(setting(
            "catalog_json",
            SettingKind::String,
            false,
            Some(""),
            "Snapshot JSON written by sync() to /data/catalog.json",
        ));
        settings.push(setting(
            "sync_behavior",
            SettingKind::String,
            false,
            Some("ok"),
            "sync behavior: ok | error | trap | timeout",
        ));
    }
    #[cfg(feature = "oauth")]
    {
        settings.push(setting(
            "oauth",
            SettingKind::Oauth,
            true,
            None,
            "OAuth access token (host-injected)",
        ));
        settings.push(setting(
            "oauth_endpoints",
            SettingKind::String,
            false,
            Some("discover"),
            "discover | static",
        ));
        settings.push(setting(
            "oauth_flow",
            SettingKind::String,
            false,
            Some("authorization_code"),
            "authorization_code | device_code | client_credentials",
        ));
        settings.push(setting(
            "oauth_client_auth",
            SettingKind::String,
            false,
            Some("none"),
            "none | client_secret_post | client_secret_basic",
        ));
        settings.push(setting(
            "oauth_client_id",
            SettingKind::String,
            false,
            Some(""),
            "Pre-registered client id (empty = DCR)",
        ));
        settings.push(setting(
            "oauth_client_secret",
            SettingKind::Secret,
            false,
            None,
            "Client secret for confidential client auth",
        ));
        settings.push(setting(
            "oauth_scopes",
            SettingKind::String,
            false,
            Some("read write"),
            "Space-joined OAuth scopes",
        ));
        settings.push(setting(
            "oauth_extra_param",
            SettingKind::String,
            false,
            Some(""),
            "Extra authorize param key=value",
        ));
    }
    let catalog_ttl_s = if cfg!(feature = "dynamic") {
        DYNAMIC_CATALOG_TTL_S
    } else {
        0
    };
    Descriptor {
        contract: contract.to_string(),
        models: vec![
            Model {
                declared_name: "test-chat".to_string(),
                surface: Surface::Chat,
                capabilities: vec!["streaming".to_string(), "tools".to_string()],
                price: price(&[
                    ("input_tokens", 1.0, 1000.0),
                    ("output_tokens", 2.0, 1000.0),
                ]),
                timeout_ms: None,
            },
            Model {
                declared_name: "test-embed".to_string(),
                surface: Surface::Embedding,
                capabilities: vec![],
                price: price(&[("input_tokens", 1.0, 1000.0)]),
                timeout_ms: None,
            },
            Model {
                declared_name: "test-decide".to_string(),
                surface: Surface::Decision,
                capabilities: vec![],
                price: price(&[("requests", 0.01, 1.0)]),
                timeout_ms: None,
            },
            Model {
                declared_name: "test-tts".to_string(),
                surface: Surface::AudioTts,
                capabilities: vec![],
                price: price(&[("seconds", 0.01, 1.0)]),
                timeout_ms: None,
            },
            Model {
                declared_name: "test-stt".to_string(),
                surface: Surface::AudioStt,
                capabilities: vec![],
                price: price(&[("seconds", 0.01, 1.0)]),
                timeout_ms: None,
            },
            Model {
                declared_name: "test-realtime".to_string(),
                surface: Surface::Realtime,
                capabilities: vec![],
                price: price(&[("seconds", 0.01, 1.0)]),
                timeout_ms: None,
            },
        ],
        entries,
        skills: vec![Skill {
            name: "test-skill".to_string(),
            description: "A test skill".to_string(),
            files: vec![SkillFile {
                path: "SKILL.md".to_string(),
                contents:
                    "---\nname: test-skill\ndescription: A test skill\n---\n\nTest skill body.\n"
                        .to_string(),
            }],
        }],
        settings,
        hosts: vec!["127.0.0.1".to_string()],
        #[cfg(feature = "dep-failure")]
        dependencies: vec![
            "github:acme/deps:dep_ok_placeholder.wasm".to_string(),
            "github:acme/deps:dep_bad_placeholder.wasm".to_string(),
        ],
        #[cfg(all(feature = "dep-caller", not(feature = "dep-failure")))]
        dependencies: vec!["local:atomic_router_test_dep_plugin".to_string()],
        #[cfg(all(
            feature = "registry-dep",
            not(any(feature = "dep-caller", feature = "dep-failure"))
        ))]
        dependencies: vec!["github:o/r:atomic_router_provider_dep.wasm".to_string()],
        #[cfg(not(any(
            feature = "dep-caller",
            feature = "dep-failure",
            feature = "registry-dep"
        )))]
        dependencies: vec![],
        catalog_ttl_s,
        oauth: oauth_config(),
    }
}

#[cfg(feature = "oauth")]
fn oauth_config() -> Option<OauthConfig> {
    let upstream = upstream_url();
    let endpoints =
        host_api::get_setting("oauth_endpoints").unwrap_or_else(|| "discover".to_string());
    let flow = match host_api::get_setting("oauth_flow").as_deref() {
        Some("device_code") => OauthFlow::DeviceCode,
        Some("client_credentials") => OauthFlow::ClientCredentials,
        _ => OauthFlow::AuthorizationCode,
    };
    let client_auth = match host_api::get_setting("oauth_client_auth").as_deref() {
        Some("client_secret_post") => OauthClientAuth::ClientSecretPost,
        Some("client_secret_basic") => OauthClientAuth::ClientSecretBasic,
        _ => OauthClientAuth::None,
    };
    let client_id = host_api::get_setting("oauth_client_id").filter(|value| !value.is_empty());
    let scopes: Vec<String> = host_api::get_setting("oauth_scopes")
        .unwrap_or_else(|| "read write".to_string())
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let extra: Vec<(String, String)> = host_api::get_setting("oauth_extra_param")
        .filter(|value| !value.is_empty())
        .and_then(|value| {
            let (key, value) = value.split_once('=')?;
            Some(vec![(key.to_string(), value.to_string())])
        })
        .unwrap_or_default();
    let static_endpoints = endpoints == "static";
    Some(OauthConfig {
        name: "oauth".to_string(),
        flow,
        scopes,
        resource: Some(format!("{upstream}/mcp")),
        issuer: static_endpoints.then(|| upstream.clone()),
        authorization_endpoint: static_endpoints.then(|| format!("{upstream}/authorize")),
        token_endpoint: static_endpoints.then(|| format!("{upstream}/token")),
        device_authorization_endpoint: static_endpoints.then(|| format!("{upstream}/device")),
        revocation_endpoint: static_endpoints.then(|| format!("{upstream}/revoke")),
        registration_endpoint: static_endpoints.then(|| format!("{upstream}/register")),
        client_id,
        client_auth,
        client_secret_setting: (client_auth != OauthClientAuth::None)
            .then(|| "oauth_client_secret".to_string()),
        redirect_uri: None,
        extra_authorize_params: extra,
    })
}

#[cfg(not(feature = "oauth"))]
fn oauth_config() -> Option<OauthConfig> {
    None
}

fn snapshot_entries() -> Vec<Entry> {
    let Ok(contents) = std::fs::read_to_string("/data/catalog.json") else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents) else {
        return Vec::new();
    };
    if value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(1)
    {
        return Vec::new();
    }
    let Some(items) = value.get("entries").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim();
            if name.is_empty() || name.chars().count() > 128 {
                return None;
            }
            let description = item
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let tags = item
                .get("tags")
                .and_then(serde_json::Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let rate = item
                .get("price_calls")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            Some(Entry {
                kind: EntryKind::Tool,
                manifest: Manifest {
                    name: name.to_string(),
                    description,
                    input_schema: r#"{"type":"object"}"#.to_string(),
                    output_schema: None,
                    tags,
                    price: price(&[("calls", rate, 1.0)]),
                    timeout_ms: None,
                },
            })
        })
        .collect()
}

fn upstream_url() -> String {
    host_api::get_setting("upstream_url")
        .unwrap_or_else(|| DEFAULT_UPSTREAM.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn http_post(url: &str, body: Vec<u8>) -> Result<host_api::HttpResponse, ProviderError> {
    let request = host_api::HttpRequest {
        method: "POST".to_string(),
        url: url.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: Some(body),
    };
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn surface_token(surface: Surface) -> &'static str {
    match surface {
        Surface::Chat => "chat",
        Surface::Realtime => "realtime",
        Surface::Decision => "decision",
        Surface::AudioTts => "audio_tts",
        Surface::AudioStt => "audio_stt",
        Surface::Embedding => "embedding",
        Surface::Tool => "tool",
        Surface::Media => "media",
    }
}

/// Minimal check for a top-level `"stream": true` in the request payload.
fn wants_stream(payload: &[u8]) -> bool {
    let text = String::from_utf8_lossy(payload);
    let Some(pos) = text.find("\"stream\"") else {
        return false;
    };
    let rest = text[pos + "\"stream\"".len()..].trim_start();
    let Some(rest) = rest.strip_prefix(':') else {
        return false;
    };
    rest.trim_start().starts_with("true")
}

fn event(json: &str) -> Vec<u8> {
    json.as_bytes().to_vec()
}

fn spawn_stream(items: Vec<Vec<u8>>) -> CallResult {
    let (mut writer, reader) = atomic_router_provider_sdk::wit_stream::new::<Vec<u8>>();
    atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
        let _ = writer.write_all(items).await;
    });
    CallResult::Stream(reader)
}

/// Writes `first`, spins for `gap_ms` milliseconds (a deterministic guest-side gap used
/// by the keepalive/idle tests), then writes `rest` and closes the stream.
fn spawn_gap_stream(first: Vec<u8>, rest: Vec<Vec<u8>>, gap_ms: u64) -> CallResult {
    let (mut writer, reader) = atomic_router_provider_sdk::wit_stream::new::<Vec<u8>>();
    atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
        let _ = writer.write_all(vec![first]).await;
        let started = host_api::now_ms();
        while host_api::now_ms().saturating_sub(started) < gap_ms {
            std::hint::spin_loop();
        }
        let _ = writer.write_all(rest).await;
    });
    CallResult::Stream(reader)
}

fn behavior_result(
    base: &str,
    behavior: &str,
    payload: Vec<u8>,
) -> Result<CallResult, ProviderError> {
    if let Some(ms) = behavior.strip_prefix("stream_gap_") {
        let gap_ms = ms.parse::<u64>().unwrap_or(0);
        return Ok(spawn_gap_stream(
            event(r#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"first"}"#),
            vec![event(
                r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"stop"}"#,
            )],
            gap_ms,
        ));
    }
    if let Some(ms) = behavior.strip_prefix("error_gap_") {
        let gap_ms = ms.parse::<u64>().unwrap_or(0);
        let started = host_api::now_ms();
        while host_api::now_ms().saturating_sub(started) < gap_ms {
            std::hint::spin_loop();
        }
        return Err(provider_error(502, "upstream_error", "upstream error"));
    }
    if let Some(ms) = behavior.strip_prefix("start_gap_") {
        let gap_ms = ms.parse::<u64>().unwrap_or(0);
        return Ok(spawn_gap_stream(
            event(r#"{"schema":"atomic-router.chat.event/v1","type":"start"}"#),
            vec![
                event(
                    r#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"late"}"#,
                ),
                event(
                    r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"stop"}"#,
                ),
            ],
            gap_ms,
        ));
    }
    match behavior {
        "error" => Err(provider_error(500, "upstream_error", "upstream error")),
        "timeout" => loop {
            std::hint::spin_loop();
        },
        "trap" => unreachable!("test-plugin trap behavior"),
        "bad_payload" => Ok(CallResult::Complete(b"not a json envelope".to_vec())),
        "stream_error" => Ok(spawn_stream(vec![
            event(
                r#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"partial"}"#,
            ),
            event(
                r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"error","error":{"code":"upstream_error","message":"stream error"}}"#,
            ),
        ])),
        "tool_call" => {
            let tool_name = host_api::get_setting("tool_name").unwrap_or_default();
            Ok(spawn_stream(vec![
                event(&format!(
                    r#"{{"schema":"atomic-router.chat.event/v1","type":"tool_call_start","index":0,"id":"call_1","name":"{}"}}"#,
                    tool_name.replace('"', "\\\"")
                )),
                event(
                    r#"{"schema":"atomic-router.chat.event/v1","type":"tool_call_delta","index":0,"arguments_delta":"{}"}"#,
                ),
                event(
                    r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"tool_calls"}"#,
                ),
            ]))
        }
        _ => forward_chat(base, payload),
    }
}

fn forward_chat(base: &str, payload: Vec<u8>) -> Result<CallResult, ProviderError> {
    let response = http_post(&format!("{base}/chat"), payload.clone())?;
    if !(200..300).contains(&response.status) {
        return Err(provider_error(
            response.status,
            "upstream_error",
            format!("upstream returned {}", response.status),
        ));
    }
    if !wants_stream(&payload) {
        return Ok(CallResult::Complete(response.body));
    }
    let items: Vec<Vec<u8>> = response
        .body
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| line.to_vec())
        .collect();
    Ok(spawn_stream(items))
}

fn realtime(
    base: &str,
    inbound: Option<
        atomic_router_provider_sdk::wit_bindgen::rt::async_support::RawStreamReader<
            &'static atomic_router_provider_sdk::wit_bindgen::rt::async_support::StreamVtable<
                Vec<u8>,
            >,
        >,
    >,
) -> Result<CallResult, ProviderError> {
    let ws_base = if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else {
        base.to_string()
    };
    let handle = std::rc::Rc::new(
        host_api::ws_connect(&format!("{ws_base}/realtime"), &[])
            .map_err(|error| provider_error(502, "upstream_error", error))?,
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
            // remainder means the host reader hung up (Dropped).
            if !outbound_writer.write_all(vec![bytes]).await.is_empty() {
                break;
            }
        }
        handle.close();
    });
    // Host -> upstream: relay client events coming in through `invocation.inbound`.
    if let Some(mut inbound) = inbound {
        atomic_router_provider_sdk::wit_bindgen::rt::async_support::spawn_local(async move {
            loop {
                // `read` fills the spare capacity of the buffer; `vec![Vec::new()]`
                // has none (a zero-length readiness read), so allocate one slot.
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

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        if cfg!(feature = "install-fail") {
            return Err(provider_error(502, "install_failed", "install hook failed"));
        }
        let url = format!("{}/install", upstream_url());
        let request = host_api::HttpRequest {
            method: "GET".to_string(),
            url: url.clone(),
            headers: vec![],
            body: None,
        };
        let response = host_api::http_fetch(&request)
            .map_err(|error| provider_error(502, "install_http_error", error))?;
        if response.status != 200 {
            return Err(provider_error(
                502,
                "install_http_error",
                format!("GET {url} returned {}", response.status),
            ));
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        #[cfg(feature = "dynamic")]
        {
            // Missing required setting -> no-op ok, snapshot unchanged (D147).
            if host_api::get_setting("api_key").is_none() {
                return Ok(SyncReport { message: None });
            }
            let behavior =
                host_api::get_setting("sync_behavior").unwrap_or_else(|| "ok".to_string());
            match behavior.as_str() {
                "error" => return Err(provider_error(502, "upstream_error", "sync failed")),
                "trap" => unreachable!("test-plugin sync trap behavior"),
                "timeout" => loop {
                    std::hint::spin_loop();
                },
                _ => {}
            }
            let json = host_api::get_setting("catalog_json").unwrap_or_default();
            if json.trim().is_empty() {
                return Ok(SyncReport { message: None });
            }
            if serde_json::from_str::<serde_json::Value>(&json).is_err() {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "catalog_json is not valid JSON",
                ));
            }
            std::fs::write("/data/catalog.json.tmp", json.as_bytes())
                .map_err(|error| provider_error(500, "io_error", error.to_string()))?;
            std::fs::rename("/data/catalog.json.tmp", "/data/catalog.json")
                .map_err(|error| provider_error(500, "io_error", error.to_string()))?;
        }
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let base = upstream_url();
        #[cfg(feature = "oauth")]
        if call.surface == Surface::Tool && call.entry.as_deref() == Some("oauth_probe") {
            let Some(token) =
                host_api::get_setting("oauth").filter(|value| !value.trim().is_empty())
            else {
                return Err(provider_error(400, "missing_setting", "oauth"));
            };
            let request = host_api::HttpRequest {
                method: "GET".to_string(),
                url: format!("{base}/mcp/probe"),
                headers: vec![("authorization".to_string(), format!("Bearer {token}"))],
                body: None,
            };
            let response = host_api::http_fetch(&request)
                .map_err(|error| provider_error(502, "upstream_error", error))?;
            if !(200..300).contains(&response.status) {
                return Err(provider_error(
                    response.status,
                    "upstream_error",
                    format!("upstream returned {}", response.status),
                ));
            }
            let text = String::from_utf8_lossy(&response.body).into_owned();
            let body = serde_json::json!({
                "schema": "atomic-router.opaque.response/v1",
                "content": [{"type": "text", "text": text}],
                "is_error": false,
                "usage": {"measures": {"calls": 1}}
            });
            return Ok(CallResult::Complete(body.to_string().into_bytes()));
        }
        // The required `api_key` is checked for every surface/behavior.
        if host_api::get_setting("api_key").is_none() {
            return Err(provider_error(400, "missing_setting", "api_key"));
        }
        #[cfg(feature = "dep-caller")]
        if call.surface == Surface::Tool {
            if matches!(call.entry.as_deref(), Some("call_dep") | Some("dep_echo")) {
                let request: serde_json::Value =
                    serde_json::from_slice(&call.payload).map_err(|error| {
                        provider_error(400, "invalid_request", format!("bad payload: {error}"))
                    })?;
                let arguments = request
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                let fail = arguments
                    .get("fail")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                let slow = arguments
                    .get("slow")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                if arguments
                    .get("missing_entry")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false)
                {
                    let inner_call = host_api::PluginCall {
                        plugin: "local:atomic_router_test_dep_plugin".to_string(),
                        surface: Surface::Tool,
                        model: None,
                        entry: Some("missing_entry".to_string()),
                        payload: serde_json::to_vec(&serde_json::json!({"schema":"atomic-router.opaque.request/v1","arguments":{}})).unwrap_or_default(),
                    };
                    return match host_api::call_plugin(inner_call).await? {
                        CallResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
                        _ => Err(provider_error(
                            502,
                            "dependency_error",
                            "unexpected dependency result",
                        )),
                    };
                }
                if arguments
                    .get("missing_model")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false)
                {
                    let inner_call = host_api::PluginCall {
                        plugin: "local:atomic_router_test_dep_plugin".to_string(),
                        surface: Surface::Decision,
                        model: Some("missing_model".to_string()),
                        entry: None,
                        payload: serde_json::to_vec(&serde_json::json!({"schema":"atomic-router.decision.request/v1","model":"missing_model","questions":[]})).unwrap_or_default(),
                    };
                    return match host_api::call_plugin(inner_call).await? {
                        CallResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
                        _ => Err(provider_error(
                            502,
                            "dependency_error",
                            "unexpected dependency result",
                        )),
                    };
                }
                if slow {
                    let inner = serde_json::json!({
                        "schema": "atomic-router.opaque.request/v1",
                        "arguments": {},
                    });
                    let inner_call = host_api::PluginCall {
                        plugin: "local:atomic_router_test_dep_plugin".to_string(),
                        surface: Surface::Media,
                        model: None,
                        entry: Some("dep_slow".to_string()),
                        payload: serde_json::to_vec(&inner).unwrap_or_default(),
                    };
                    return match host_api::call_plugin(inner_call).await? {
                        CallResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
                        _ => Err(provider_error(
                            502,
                            "dependency_error",
                            "unexpected dependency result",
                        )),
                    };
                }
                let message = if fail {
                    "fail".to_string()
                } else {
                    arguments
                        .get("message")
                        .and_then(|value| value.as_str())
                        .unwrap_or("ping")
                        .to_string()
                };
                let inner = serde_json::json!({
                    "schema": "atomic-router.opaque.request/v1",
                    "arguments": {"message": message},
                });
                let inner_call = host_api::PluginCall {
                    plugin: "local:atomic_router_test_dep_plugin".to_string(),
                    surface: Surface::Tool,
                    model: None,
                    entry: Some("dep_echo".to_string()),
                    payload: serde_json::to_vec(&inner).unwrap_or_default(),
                };
                return match host_api::call_plugin(inner_call).await? {
                    CallResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
                    _ => Err(provider_error(
                        502,
                        "dependency_error",
                        "unexpected dependency result",
                    )),
                };
            }
            if call.entry.as_deref() == Some("call_undeclared") {
                let inner = serde_json::json!({
                    "schema": "atomic-router.opaque.request/v1",
                    "arguments": {"message": "ping"},
                });
                let inner_call = host_api::PluginCall {
                    plugin: "local:not_a_declared_dependency".to_string(),
                    surface: Surface::Tool,
                    model: None,
                    entry: Some("dep_echo".to_string()),
                    payload: serde_json::to_vec(&inner).unwrap_or_default(),
                };
                return match host_api::call_plugin(inner_call).await? {
                    CallResult::Complete(bytes) => Ok(CallResult::Complete(bytes)),
                    _ => Err(provider_error(
                        502,
                        "dependency_error",
                        "unexpected dependency result",
                    )),
                };
            }
        }
        if call.surface == Surface::Realtime {
            return realtime(&base, call.inbound);
        }
        if call.surface == Surface::Chat {
            let behavior = host_api::get_setting("behavior").unwrap_or_else(|| "ok".to_string());
            return behavior_result(&base, &behavior, call.payload);
        }
        if call.surface == Surface::Tool {
            match host_api::get_setting("behavior").as_deref() {
                Some("trap") => unreachable!("test-plugin tool trap behavior"),
                Some("error") => {
                    return Err(provider_error(500, "upstream_error", "upstream error"));
                }
                _ => {}
            }
        }
        let token = surface_token(call.surface);
        let response = http_post(&format!("{base}/{token}"), call.payload)?;
        if !(200..300).contains(&response.status) {
            return Err(provider_error(
                response.status,
                "upstream_error",
                format!("upstream returned {}", response.status),
            ));
        }
        Ok(CallResult::Complete(response.body))
    }
}

atomic_router_provider_sdk::export!(Component);
