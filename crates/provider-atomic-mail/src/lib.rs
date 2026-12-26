//! Atomic Mail provider module (`atomic-mail`) for atomic-router (D149).
//!
//! Wraps Atomic Mail's hosted Streamable-HTTP MCP server (`https://mcp.atomicmail.ai/mcp`,
//! `Authorization: Bearer <inbox-api-key>`) as opaque MCP `tool` entries. `sync()` runs
//! `initialize` (protocol `2025-06-18`, stateless) then paginated `tools/list` (cursor,
//! ≤ 10 pages) and writes the normalized tool list to `/data/catalog.json` atomically;
//! with `api_key` unset it returns `ok` and leaves the snapshot (keyless installs
//! succeed). `describe()` returns one `tool` entry per snapshotted tool — `mail_<tool>`,
//! `mail_help` first, free per call (`calls` 0.0), `output_schema` from MCP
//! `outputSchema` when it is an object — and no entries without a snapshot. `invoke()`
//! maps `atomic-router.opaque.request/v1` to `tools/call` with the original MCP tool name
//! and the `arguments` object verbatim and answers
//! `atomic-router.opaque.response/v1` (`content` verbatim, `isError` → `is_error`,
//! `measures.calls = 1`). `catalog_ttl_s = 86400`.

#![recursion_limit = "256"]

mod catalog;
mod mcp;

use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

use crate::catalog::{ENTRY_PREFIX, ToolRecord, read_snapshot, snapshot_entries, write_snapshot};
use crate::mcp::{Client, HostTransport, Transport};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://mcp.atomicmail.ai/mcp";
const CATALOG_TTL_S: u32 = 86400;
const DATA_DIR: &str = "/data";
const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";
const HOST: &str = "mcp.atomicmail.ai";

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

fn skill_description(contents: &str) -> String {
    contents
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn skill() -> Skill {
    let contents = include_str!("../../../skills/atomic-mail/SKILL.md");
    Skill {
        name: "atomic-mail".to_string(),
        description: skill_description(contents),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            contents: contents.to_string(),
        }],
    }
}

fn descriptor_with(tools: &[ToolRecord]) -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: snapshot_entries(tools),
        skills: vec![skill()],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "Atomic Mail inbox API key (sent as Authorization: Bearer)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "Atomic Mail MCP endpoint URL",
            ),
        ],
        hosts: vec![HOST.to_string()],
        dependencies: vec![],
        catalog_ttl_s: CATALOG_TTL_S,
        oauth: None,
    }
}

fn descriptor() -> Descriptor {
    descriptor_with(&read_snapshot(Path::new(DATA_DIR)).tools)
}

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn setting_nonempty(name: &str) -> Option<String> {
    host_api::get_setting(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn valid_http_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.chars().any(char::is_whitespace) {
        return false;
    }
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    if hostport.is_empty() {
        return false;
    }
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((host, _)) => host,
            None => return false,
        }
    } else if let Some((host, port)) = hostport.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        host
    } else {
        hostport
    };
    !host.is_empty()
}

/// Validates the settings `install()` sees. Absent values are tolerated (D87); a present
/// empty `api_key` or a non-http(s) `base_url` is `invalid_setting`.
fn validate_settings(api_key: Option<&str>, base_url: Option<&str>) -> Result<(), ProviderError> {
    if let Some(api_key) = api_key
        && api_key.trim().is_empty()
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "api_key must not be empty",
        ));
    }
    if let Some(base_url) = base_url {
        let trimmed = base_url.trim();
        if trimmed.is_empty() || !valid_http_url(trimmed) {
            return Err(provider_error(
                400,
                "invalid_setting",
                "base_url must be an http(s) URL",
            ));
        }
    }
    Ok(())
}

/// Parses `atomic-router.opaque.request/v1` and returns its `arguments` object.
fn parse_opaque_request(payload: &[u8]) -> Result<Map<String, Value>, ProviderError> {
    let value: Value = serde_json::from_slice(payload).map_err(|error| {
        provider_error(
            400,
            "invalid_request",
            format!("invalid opaque payload: {error}"),
        )
    })?;
    let request = value.as_object().ok_or_else(|| {
        provider_error(
            400,
            "invalid_request",
            "opaque payload must be a JSON object",
        )
    })?;
    match request.get("schema").and_then(Value::as_str) {
        Some(schema) if schema == OPAQUE_REQUEST_SCHEMA => {}
        Some(other) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("opaque payload schema is `{other}`"),
            ));
        }
        None => {
            return Err(provider_error(
                400,
                "invalid_request",
                "opaque payload has no schema",
            ));
        }
    }
    match request.get("arguments") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(arguments)) => Ok(arguments.clone()),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            "opaque payload arguments must be a JSON object",
        )),
    }
}

fn opaque_bytes(content: Vec<Value>, is_error: bool) -> Result<Vec<u8>, ProviderError> {
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": content,
        "is_error": is_error,
        "usage": {"measures": {"calls": 1}},
    });
    serde_json::to_vec(&out)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

/// `sync()` body, parameterized for tests: returns `Ok(None)` when `api_key` is unset
/// (no network, snapshot untouched) or `Ok(Some(tool count))` after writing the snapshot.
fn sync_with<T: Transport>(
    transport: &mut T,
    api_key: Option<&str>,
    base_url: &str,
    dir: &Path,
) -> Result<Option<usize>, ProviderError> {
    let Some(api_key) = api_key else {
        return Ok(None);
    };
    let mut client = Client::new(transport, base_url, api_key);
    let tools = client.list_tools()?;
    let count = tools.len();
    write_snapshot(dir, &tools)?;
    Ok(Some(count))
}

/// `invoke()` body, parameterized for tests. `snapshot` is the last persisted tool list
/// (used to reject unknown `mail_<tool>` entries; no snapshot means format-check only).
fn invoke_with<T: Transport>(
    transport: &mut T,
    call: &Invocation,
    api_key: Option<&str>,
    base_url: &str,
    snapshot: &[ToolRecord],
) -> Result<CallResult, ProviderError> {
    match call.surface {
        Surface::Tool => {}
        _ => {
            return Err(provider_error(
                400,
                "unsupported_surface",
                "atomic-mail supports tool entries only",
            ));
        }
    }
    let api_key = api_key.ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
    let arguments = parse_opaque_request(&call.payload)?;
    let entry = call
        .entry
        .as_deref()
        .filter(|entry| !entry.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "opaque invocation has no entry"))?;
    let tool = entry
        .strip_prefix(ENTRY_PREFIX)
        .filter(|tool| !tool.is_empty())
        .ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("unknown opaque entry `{entry}`"),
            )
        })?;
    if !snapshot.is_empty() && !snapshot.iter().any(|record| record.name == tool) {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("unknown opaque entry `{entry}`"),
        ));
    }
    let mut client = Client::new(transport, base_url, api_key);
    let outcome = client.call_tool(tool, &arguments)?;
    Ok(CallResult::Complete(opaque_bytes(
        outcome.content,
        outcome.is_error,
    )?))
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let api_key = host_api::get_setting("api_key");
        let base_url = host_api::get_setting("base_url");
        validate_settings(api_key.as_deref(), base_url.as_deref())?;
        if api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .is_none()
        {
            host_api::log(
                host_api::LogLevel::Warn,
                "atomic-mail: api_key is not set; set it before syncing or invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        let api_key = setting_nonempty("api_key");
        let base_url = setting_nonempty("base_url").unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let mut transport = HostTransport;
        sync_with(
            &mut transport,
            api_key.as_deref(),
            &base_url,
            Path::new(DATA_DIR),
        )?;
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let api_key = setting_nonempty("api_key");
        let base_url = setting_nonempty("base_url").unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let snapshot = read_snapshot(Path::new(DATA_DIR));
        let mut transport = HostTransport;
        invoke_with(
            &mut transport,
            &call,
            api_key.as_deref(),
            &base_url,
            &snapshot.tools,
        )
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{MockTransport, json_response, sse_response};

    fn test_snapshot() -> Vec<ToolRecord> {
        catalog::sample_tools()
    }

    fn invocation(entry: Option<&str>, payload: &[u8]) -> Invocation {
        Invocation {
            surface: Surface::Tool,
            model: None,
            entry: entry.map(str::to_string),
            payload: payload.to_vec(),
            inbound: None,
        }
    }

    fn opaque_request(arguments: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schema": OPAQUE_REQUEST_SCHEMA,
            "arguments": arguments,
        }))
        .expect("json")
    }

    fn init_ok() -> mcp::Response {
        json_response(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"protocolVersion": "2025-06-18"}
        }))
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-atomic-mail-lib-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn descriptor_carries_settings_hosts_skill_and_ttl() {
        let descriptor = descriptor_with(&test_snapshot());
        assert_eq!(descriptor.contract, CONTRACT);
        assert!(descriptor.models.is_empty());
        assert_eq!(descriptor.hosts, vec![HOST.to_string()]);
        assert_eq!(descriptor.catalog_ttl_s, 86400);
        assert!(descriptor.dependencies.is_empty());
        assert_eq!(
            descriptor
                .entries
                .iter()
                .map(|entry| entry.manifest.name.as_str())
                .collect::<Vec<_>>(),
            vec!["mail_help", "mail_read_inbox", "mail_send_email"]
        );
        assert_eq!(descriptor.settings.len(), 2);
        assert_eq!(descriptor.settings[0].name, "api_key");
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert_eq!(descriptor.settings[0].default, None);
        assert_eq!(descriptor.settings[1].name, "base_url");
        assert_eq!(descriptor.settings[1].kind, SettingKind::Url);
        assert!(!descriptor.settings[1].required);
        assert_eq!(
            descriptor.settings[1].default.as_deref(),
            Some(DEFAULT_BASE_URL)
        );

        assert_eq!(descriptor.skills.len(), 1);
        let skill = &descriptor.skills[0];
        assert_eq!(skill.name, "atomic-mail");
        assert!(!skill.description.is_empty());
        assert_eq!(skill.files.len(), 1);
        assert_eq!(skill.files[0].path, "SKILL.md");
        assert_eq!(
            skill.description,
            skill.files[0]
                .contents
                .lines()
                .find_map(|line| line.strip_prefix("description:"))
                .map(|value| value.trim().to_string())
                .expect("frontmatter description")
        );
        assert!(
            skill.files[0]
                .contents
                .starts_with("---\nname: atomic-mail\n")
        );
        assert!(skill.files[0].contents.len() <= 128 * 1024);
        // Keyless descriptor: no snapshot on disk in a host test.
        assert!(descriptor_with(&[]).entries.is_empty());
    }

    #[test]
    fn skill_documents_tools_send_rule_and_limits() {
        let contents = skill().files[0].contents.clone();
        for tool in [
            "mail_read_inbox",
            "mail_read_message",
            "mail_search_messages",
            "mail_send_email",
            "mail_reply_to_message",
            "mail_list_agents",
            "mail_search",
            "mail_fetch",
            "mail_send_invite",
            "mail_update_invite",
            "mail_cancel_invite",
            "mail_list_invites",
            "mail_respond_to_invite",
            "mail_help",
        ] {
            assert!(contents.contains(tool), "skill missing {tool}");
        }
        assert!(contents.contains("confirm"));
        assert!(contents.contains("100 messages/day"));
        assert!(contents.contains("50 recipients"));
        assert!(contents.contains("1 MB"));
        assert!(contents.contains("100 MB"));
        assert!(contents.contains("custom-domain"));
        assert!(contents.contains("verbatim"));
        assert!(contents.contains("methodResponses"));
    }

    #[test]
    fn settings_validation_accepts_defaults_and_rejects_bad_values() {
        assert!(validate_settings(None, None).is_ok());
        assert!(validate_settings(Some("key"), Some(DEFAULT_BASE_URL)).is_ok());
        assert!(validate_settings(Some("key"), Some("http://127.0.0.1:8080/mcp")).is_ok());
        assert_eq!(
            validate_settings(Some("  "), None)
                .expect_err("empty key")
                .code,
            "invalid_setting"
        );
        for bad in ["", "ftp://x", "https://", "not a url", "https://x:port"] {
            assert_eq!(
                validate_settings(None, Some(bad))
                    .expect_err("bad base")
                    .code,
                "invalid_setting"
            );
        }
        assert!(valid_http_url("https://mcp.atomicmail.ai/mcp"));
        assert!(valid_http_url("https://[::1]:8443/mcp"));
        assert!(!valid_http_url("https://"));
    }

    #[test]
    fn sync_without_key_is_a_no_op_and_keeps_the_snapshot() {
        let dir = temp_dir("nokey");
        let mut transport = MockTransport::new(vec![]);
        let before = read_snapshot(&dir);
        let result = sync_with(&mut transport, None, DEFAULT_BASE_URL, &dir).expect("no-op");
        assert_eq!(result, None);
        assert!(transport.requests.is_empty(), "no network without a key");
        assert_eq!(read_snapshot(&dir), before);
        assert!(!dir.join(catalog::SNAPSHOT_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_with_key_paginates_writes_the_snapshot_and_describe_exposes_entries() {
        let dir = temp_dir("sync");
        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "tools": [{
                        "name": "send_email",
                        "description": "Send an email",
                        "inputSchema": {"type": "object", "properties": {"to": {"type": "string"}}},
                        "outputSchema": {"type": "object"}
                    }],
                    "nextCursor": "page-2"
                }
            }))),
            Ok(sse_response(&[
                json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {}}),
                json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "result": {
                        "tools": [
                            {
                                "name": "help",
                                "description": "Documentation",
                                "inputSchema": {"type": "object"}
                            },
                            {
                                "name": "read_inbox",
                                "description": "Read the inbox",
                                "inputSchema": "not-an-object"
                            }
                        ]
                    }
                }),
            ])),
        ]);
        let count = sync_with(&mut transport, Some("secret"), DEFAULT_BASE_URL, &dir)
            .expect("sync")
            .expect("wrote snapshot");
        assert_eq!(count, 3);
        assert_eq!(transport.requests.len(), 3);
        assert_eq!(transport.requests[0].2["method"], "initialize");
        assert_eq!(transport.requests[1].2["method"], "tools/list");
        assert_eq!(transport.requests[1].2["params"], json!({}));
        assert_eq!(transport.requests[2].2["method"], "tools/list");
        assert_eq!(
            transport.requests[2].2["params"],
            json!({"cursor": "page-2"})
        );
        assert_eq!(transport.requests[2].0, DEFAULT_BASE_URL);
        assert!(
            transport.requests[2]
                .1
                .contains(&("authorization".to_string(), "Bearer secret".to_string()))
        );

        let snapshot = read_snapshot(&dir);
        assert_eq!(snapshot.version, catalog::SNAPSHOT_VERSION);
        assert_eq!(snapshot.tools.len(), 3);
        let entries = snapshot_entries(&snapshot.tools);
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["mail_help", "mail_send_email", "mail_read_inbox"]
        );
        // Non-object MCP inputSchema fell back to the permissive object schema.
        let read_inbox = &entries[2].manifest;
        let fallback: Value =
            serde_json::from_str(&read_inbox.input_schema).expect("fallback schema");
        assert_eq!(
            fallback,
            json!({"type": "object", "additionalProperties": true})
        );
        // outputSchema absent on the MCP tool → no output_schema.
        assert_eq!(entries[0].manifest.output_schema, None);
        assert_eq!(
            entries[1].manifest.output_schema.as_deref(),
            Some(r#"{"type":"object"}"#)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_failure_keeps_the_previous_snapshot() {
        let dir = temp_dir("syncfail");
        let tools = test_snapshot();
        write_snapshot(&dir, &tools).expect("seed");
        let mut transport = MockTransport::new(vec![Ok(mcp::Response {
            status: 500,
            headers: vec![],
            body: b"boom".to_vec(),
        })]);
        let error = sync_with(&mut transport, Some("secret"), DEFAULT_BASE_URL, &dir)
            .expect_err("sync error");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(read_snapshot(&dir).tools, tools);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invoke_maps_opaque_request_to_tools_call_and_opaque_response() {
        let snapshot = test_snapshot();
        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "content": [{"type": "text", "text": "{\"messages\":[]}"}],
                    "isError": false
                }
            }))),
        ]);
        let call = invocation(
            Some("mail_read_inbox"),
            &opaque_request(json!({"limit": 5})),
        );
        let result = invoke_with(
            &mut transport,
            &call,
            Some("secret"),
            DEFAULT_BASE_URL,
            &snapshot,
        )
        .expect("invoke");
        let CallResult::Complete(bytes) = result else {
            panic!("complete expected");
        };
        let response: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(response["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(
            response["content"],
            json!([{"type": "text", "text": "{\"messages\":[]}"}])
        );
        assert_eq!(response["is_error"], false);
        assert_eq!(response["usage"], json!({"measures": {"calls": 1}}));
        assert!(response["usage"]["measures"].get("usd").is_none());

        assert_eq!(transport.requests.len(), 2);
        assert_eq!(transport.requests[0].2["method"], "initialize");
        let tools_call = &transport.requests[1].2;
        assert_eq!(tools_call["method"], "tools/call");
        assert_eq!(tools_call["params"]["name"], "read_inbox");
        assert_eq!(tools_call["params"]["arguments"], json!({"limit": 5}));
        assert_eq!(transport.requests[1].1, mcp::request_headers("secret"));
        assert_eq!(transport.requests[1].0, DEFAULT_BASE_URL);
    }

    #[test]
    fn invoke_maps_is_error_true_to_is_error() {
        let snapshot = test_snapshot();
        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "content": [{"type": "text", "text": "missing message_id"}],
                    "isError": true
                }
            }))),
        ]);
        let call = invocation(
            Some("mail_send_email"),
            &opaque_request(json!({"to": "a@example.com"})),
        );
        let result = invoke_with(
            &mut transport,
            &call,
            Some("secret"),
            DEFAULT_BASE_URL,
            &snapshot,
        )
        .expect("invoke");
        let CallResult::Complete(bytes) = result else {
            panic!("complete expected");
        };
        let response: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(response["is_error"], true);
        assert_eq!(
            response["content"],
            json!([{"type": "text", "text": "missing message_id"}])
        );
        assert_eq!(response["usage"], json!({"measures": {"calls": 1}}));
        let tools_call = &transport.requests[1].2;
        assert_eq!(tools_call["params"]["name"], "send_email");
        assert_eq!(
            tools_call["params"]["arguments"],
            json!({"to": "a@example.com"})
        );
    }

    #[test]
    fn invoke_rejects_missing_key_bad_entries_and_bad_payloads() {
        let snapshot = test_snapshot();
        let payload = opaque_request(json!({}));
        let mut transport = MockTransport::new(vec![]);
        let call = invocation(Some("mail_help"), &payload);
        let error = invoke_with(&mut transport, &call, None, DEFAULT_BASE_URL, &snapshot)
            .expect_err("missing key");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "missing_setting");
        assert_eq!(error.message, "api_key");
        assert!(transport.requests.is_empty());

        let error = invoke_with(
            &mut transport,
            &call,
            Some("key"),
            DEFAULT_BASE_URL,
            &snapshot,
        )
        .expect_err("no scripted response");
        assert_eq!(error.code, "internal");

        let mut transport = MockTransport::new(vec![]);
        for (entry, payload, expected) in [
            (
                Some("hirebase_estimate"),
                opaque_request(json!({})),
                "invalid_request",
            ),
            (Some("mail_"), opaque_request(json!({})), "invalid_request"),
            (
                Some("mail_unknown"),
                opaque_request(json!({})),
                "invalid_request",
            ),
            (None, opaque_request(json!({})), "invalid_request"),
            (Some("mail_help"), b"not json".to_vec(), "invalid_request"),
            (
                Some("mail_help"),
                br#"{"schema":"wrong","arguments":{}}"#.to_vec(),
                "invalid_request",
            ),
            (
                Some("mail_help"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":[]}"#.to_vec(),
                "invalid_request",
            ),
        ] {
            let call = invocation(entry, &payload);
            let error = invoke_with(
                &mut transport,
                &call,
                Some("key"),
                DEFAULT_BASE_URL,
                &snapshot,
            )
            .expect_err("rejected");
            assert_eq!(error.code, expected, "entry={entry:?}");
            assert_eq!(error.status, 400, "entry={entry:?}");
        }
        assert!(transport.requests.is_empty(), "rejections need no network");

        let mut transport = MockTransport::new(vec![]);
        let mut call = invocation(Some("mail_help"), &opaque_request(json!({})));
        call.surface = Surface::Chat;
        let error = invoke_with(
            &mut transport,
            &call,
            Some("key"),
            DEFAULT_BASE_URL,
            &snapshot,
        )
        .expect_err("surface");
        assert_eq!(error.code, "unsupported_surface");
        assert_eq!(error.status, 400);
    }

    #[test]
    fn invoke_without_snapshot_accepts_any_mail_entry_name() {
        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {"content": [{"type": "text", "text": "ok"}]}
            }))),
        ]);
        let call = invocation(Some("mail_help"), &opaque_request(json!({})));
        let result =
            invoke_with(&mut transport, &call, Some("key"), DEFAULT_BASE_URL, &[]).expect("invoke");
        assert!(matches!(result, CallResult::Complete(_)));
    }

    #[test]
    fn sync_then_invoke_round_trip_through_the_snapshot() {
        let dir = temp_dir("roundtrip");
        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {"tools": [
                    {"name": "help", "description": "docs", "inputSchema": {"type": "object"}},
                    {"name": "read_inbox", "description": "inbox", "inputSchema": {"type": "object"}}
                ]}
            }))),
        ]);
        sync_with(&mut transport, Some("key"), DEFAULT_BASE_URL, &dir).expect("sync");
        let snapshot = read_snapshot(&dir);
        let descriptor = descriptor_with(&snapshot.tools);
        let names: Vec<&str> = descriptor
            .entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(names, vec!["mail_help", "mail_read_inbox"]);

        let mut transport = MockTransport::new(vec![
            Ok(init_ok()),
            Ok(json_response(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {"content": [], "isError": true}
            }))),
        ]);
        let call = invocation(Some("mail_read_inbox"), &opaque_request(json!({})));
        let result = invoke_with(
            &mut transport,
            &call,
            Some("key"),
            DEFAULT_BASE_URL,
            &snapshot.tools,
        )
        .expect("invoke");
        let CallResult::Complete(bytes) = result else {
            panic!("complete expected");
        };
        let response: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(response["is_error"], true);
        assert_eq!(response["content"], json!([]));
        assert_eq!(response["usage"], json!({"measures": {"calls": 1}}));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
