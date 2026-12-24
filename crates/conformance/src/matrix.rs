//! The contract matrix: fixture comparison (`translation`), contract predicate,
//! descriptor validation (`shared::validate`), `describe`, `install`, a chat stream, an
//! opaque tool call, an error return, and the budgets (implementation-plan "Provider
//! conformance kit").

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use atomic_router_provider_host::{
    CallOutcome, DescribeResult, HostConfig, HostError, HostInvocation, ProviderHost,
};
use atomic_router_shared::settings::{SettingsSnapshot, SettingsSource};
use atomic_router_shared::surface::{Surface, WireFormat};
use atomic_router_shared::validate;
use atomic_router_translation::{
    ChatStreamEncoder, Extensions, decode_chat_request, decode_chat_response, encode_chat_response,
    opaque_request, parse_chat_event,
};
use axum::Router;
use axum::extract::Path as AxumPath;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::net::TcpListener;

/// The exact contract string (D84).
pub const CONTRACT: &str = "atomic-router:provider@0.1.0";
const PLUGIN_KEY: &str = "local:conformance";

const DESCRIBE_MS: u64 = 5_000;
const INSTALL_MS: u64 = 30_000;
const FIRST_EVENT_MS: u64 = 30_000;
const CPU_BUDGET_MS: u64 = 5_000;
const MEMORY_MIB: u64 = 256;
const MAX_INSTANCES: usize = 8;
/// Bound on the rest of a chat stream after the first event: `first_event_ms` covers
/// only invoke start → first response event (data-shapes §2).
const STREAM_REST_MS: u64 = 30_000;
/// `tool_run_ms` default (data-shapes §9).
const TOOL_RUN_MS: u64 = 60_000;

/// One check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// The report of one kit run: one check per item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    /// True when every check passed.
    pub fn all_passed(&self) -> bool {
        self.checks.iter().all(|check| check.ok)
    }

    /// One line per check: `ok <name>: <detail>` / `FAIL <name>: <detail>`.
    pub fn lines(&self) -> Vec<String> {
        self.checks
            .iter()
            .map(|check| {
                format!(
                    "{} {}: {}",
                    if check.ok { "ok" } else { "FAIL" },
                    check.name,
                    check.detail
                )
            })
            .collect()
    }

    fn push(&mut self, name: &str, result: Result<String, String>) {
        match result {
            Ok(detail) => self.checks.push(Check {
                name: name.to_string(),
                ok: true,
                detail,
            }),
            Err(detail) => self.checks.push(Check {
                name: name.to_string(),
                ok: false,
                detail,
            }),
        }
    }
}

struct StaticSettings(SettingsSnapshot);

impl SettingsSource for StaticSettings {
    fn snapshot(&self, _plugin_key: &str) -> SettingsSnapshot {
        self.0.clone()
    }
}

fn host_config() -> HostConfig {
    HostConfig {
        cpu_budget_ms: CPU_BUDGET_MS,
        memory_mib: MEMORY_MIB,
        max_instances: MAX_INSTANCES,
        describe_ms: DESCRIBE_MS,
        install_ms: INSTALL_MS,
    }
}

/// Runs the whole kit against the plugin at `path` (golden fixtures + all plugin checks).
pub fn run(path: impl AsRef<Path>) -> Report {
    let mut report = Report::default();
    report.push("golden_fixtures", check_fixtures());
    let wasm = match std::fs::read(path.as_ref()) {
        Ok(wasm) => wasm,
        Err(error) => {
            report.push("read", Err(format!("{}: {error}", path.as_ref().display())));
            return report;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report.push("runtime", Err(error.to_string()));
            return report;
        }
    };
    let plugin_report = runtime.block_on(run_plugin(&wasm));
    report.checks.extend(plugin_report.checks);
    report
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_data_dir() -> std::path::PathBuf {
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "atomic-router-conformance-{}-{unique}",
        std::process::id()
    ))
}

async fn run_plugin(wasm: &[u8]) -> Report {
    let mut report = Report::default();
    let Some((kit_url, server)) = serve_stub().await else {
        report.push("stub_server", Err("cannot bind 127.0.0.1:0".to_string()));
        return report;
    };
    let data_dir = temp_data_dir();
    if let Err(error) = std::fs::create_dir_all(&data_dir) {
        report.push("data_dir", Err(error.to_string()));
        server.abort();
        return report;
    }

    let describe_host = match ProviderHost::new(
        host_config(),
        Arc::new(StaticSettings(SettingsSnapshot::new())),
    ) {
        Ok(host) => host,
        Err(error) => {
            report.push("host", Err(error.to_string()));
            let _ = std::fs::remove_dir_all(&data_dir);
            server.abort();
            return report;
        }
    };

    let started = Instant::now();
    let described = describe_host
        .describe(PLUGIN_KEY, wasm, &data_dir, &[])
        .await;
    let describe_elapsed = started.elapsed();
    let descriptor = match described {
        Ok(DescribeResult::Descriptor(descriptor)) => {
            report.push(
                "describe",
                if describe_elapsed <= Duration::from_millis(DESCRIBE_MS) {
                    Ok(format!(
                        "{} ms (budget {DESCRIBE_MS} ms)",
                        describe_elapsed.as_millis()
                    ))
                } else {
                    Err(format!(
                        "{} ms exceeds describe_ms {DESCRIBE_MS} ms",
                        describe_elapsed.as_millis()
                    ))
                },
            );
            let contract = descriptor
                .get("contract")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            report.push(
                "contract",
                if contract == CONTRACT {
                    Ok(format!("contract = {contract}"))
                } else {
                    Err(format!("expected {CONTRACT}, got {contract:?}"))
                },
            );
            report.push(
                "descriptor",
                validate::validate(PLUGIN_KEY, &descriptor)
                    .map(|()| "descriptor valid".to_string())
                    .map_err(|errors| errors.messages().join("; ")),
            );
            Some(descriptor)
        }
        Ok(DescribeResult::Incompatible { contract, message }) => {
            report.push(
                "describe",
                Err(format!("incompatible: {message} ({contract:?})")),
            );
            report.push(
                "contract",
                Err(format!("expected {CONTRACT}, got {contract:?}")),
            );
            report.push("descriptor", Err("no descriptor".to_string()));
            None
        }
        Err(error) => {
            report.push("describe", Err(error.to_string()));
            report.push("contract", Err("describe failed".to_string()));
            report.push("descriptor", Err("describe failed".to_string()));
            None
        }
    };

    let Some(descriptor) = descriptor else {
        for name in [
            "install",
            "chat_stream",
            "opaque_tool_call",
            "error_return",
            "budgets",
        ] {
            report.push(name, Err("no descriptor".to_string()));
        }
        let _ = std::fs::remove_dir_all(&data_dir);
        server.abort();
        return report;
    };

    let hosts: Vec<String> = descriptor
        .get("hosts")
        .and_then(Value::as_array)
        .map(|hosts| {
            hosts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let kit_snapshot = snapshot_from_descriptor(&descriptor, &kit_url, true);
    let error_snapshot = snapshot_from_descriptor(&descriptor, &kit_url, false);
    let kit_host = ProviderHost::new(host_config(), Arc::new(StaticSettings(kit_snapshot)));
    let error_host = ProviderHost::new(host_config(), Arc::new(StaticSettings(error_snapshot)));
    let (kit_host, error_host) = match (kit_host, error_host) {
        (Ok(kit), Ok(error)) => (kit, error),
        (Err(error), _) | (_, Err(error)) => {
            report.push("host", Err(error.to_string()));
            let _ = std::fs::remove_dir_all(&data_dir);
            server.abort();
            return report;
        }
    };

    // install
    let started = Instant::now();
    let install = kit_host
        .install(
            PLUGIN_KEY,
            wasm,
            &data_dir,
            &hosts,
            Duration::from_millis(INSTALL_MS),
        )
        .await;
    let install_elapsed = started.elapsed();
    report.push(
        "install",
        match install {
            Ok(()) if install_elapsed <= Duration::from_millis(INSTALL_MS) => Ok(format!(
                "{} ms (budget {INSTALL_MS} ms)",
                install_elapsed.as_millis()
            )),
            Ok(()) => Err(format!(
                "{} ms exceeds install_ms {INSTALL_MS} ms",
                install_elapsed.as_millis()
            )),
            Err(error) => Err(error.to_string()),
        },
    );

    let chat_model = descriptor
        .get("models")
        .and_then(Value::as_array)
        .and_then(|models| {
            models
                .iter()
                .find(|model| model.get("surface").and_then(Value::as_str) == Some("chat"))
        })
        .and_then(|model| model.get("declared_name").and_then(Value::as_str))
        .map(str::to_string);
    let chat_request = chat_model.as_ref().map(|model| {
        json!({
            "schema": "atomic-router.chat.request/v1",
            "model": model,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "ping"}]}],
            "stream": true,
        })
    });

    // chat stream
    let mut first_event_elapsed = None;
    let chat_result = match (&chat_model, &chat_request) {
        (Some(model), Some(request)) => {
            chat_stream_check(
                &kit_host,
                wasm,
                &data_dir,
                &hosts,
                model,
                request,
                &mut first_event_elapsed,
            )
            .await
        }
        _ => Err("no chat model in descriptor".to_string()),
    };
    report.push("chat_stream", chat_result);

    // opaque tool call
    let tool_result = match first_entry(&descriptor, "tool") {
        Some((name, manifest)) => {
            opaque_tool_check(&kit_host, wasm, &data_dir, &hosts, &name, &manifest).await
        }
        None => Err("no tool entry in descriptor".to_string()),
    };
    report.push("opaque_tool_call", tool_result);

    // error return (every required setting omitted from the snapshot)
    let error_result = match (&chat_model, &chat_request) {
        (Some(model), Some(request)) => {
            error_return_check(&error_host, wasm, &data_dir, &hosts, model, request).await
        }
        _ => Err("no chat model in descriptor".to_string()),
    };
    report.push("error_return", error_result);

    // budgets
    report.push(
        "budgets",
        match first_event_elapsed {
            Some(first_event) => {
                let mut exceeded = Vec::new();
                if describe_elapsed > Duration::from_millis(DESCRIBE_MS) {
                    exceeded.push("describe_ms");
                }
                if install_elapsed > Duration::from_millis(INSTALL_MS) {
                    exceeded.push("install_ms");
                }
                if first_event > Duration::from_millis(FIRST_EVENT_MS) {
                    exceeded.push("first_event_ms");
                }
                if exceeded.is_empty() {
                    Ok(format!(
                        "describe={}ms/{DESCRIBE_MS}ms install={}ms/{INSTALL_MS}ms first_event={}ms/{FIRST_EVENT_MS}ms cpu_budget={CPU_BUDGET_MS}ms memory={MEMORY_MIB}MiB",
                        describe_elapsed.as_millis(),
                        install_elapsed.as_millis(),
                        first_event.as_millis()
                    ))
                } else {
                    Err(format!("exceeded: {}", exceeded.join(", ")))
                }
            }
            None => Err("no chat first-event measurement".to_string()),
        },
    );

    let _ = std::fs::remove_dir_all(&data_dir);
    server.abort();
    report
}

/// First entry of `kind` in the descriptor: `(manifest.name, manifest)`.
fn first_entry(descriptor: &Value, kind: &str) -> Option<(String, Value)> {
    descriptor
        .get("entries")
        .and_then(Value::as_array)?
        .iter()
        .find(|entry| entry.get("kind").and_then(Value::as_str) == Some(kind))?
        .get("manifest")
        .and_then(|manifest| {
            manifest
                .get("name")
                .and_then(Value::as_str)
                .map(|name| (name.to_string(), manifest.clone()))
        })
}

fn placeholder(kind: &str) -> &'static str {
    match kind {
        "bool" => "true",
        "number" => "1",
        _ => "conformance",
    }
}

/// The static kit settings snapshot. `provider_host` reads the snapshot verbatim
/// (defaults are resolved by `store::Db::snapshot`), so optional settings with a declared
/// default are inserted explicitly: every `url` setting points at the stub, required
/// settings get a kind-valid placeholder (`include_required`), optional settings take
/// their declared default (or stay absent).
fn snapshot_from_descriptor(
    descriptor: &Value,
    kit_url: &str,
    include_required: bool,
) -> SettingsSnapshot {
    let mut snapshot = SettingsSnapshot::new();
    let settings = descriptor
        .get("settings")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for setting in settings {
        let Some(name) = setting.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let kind = setting
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("string");
        let required = setting
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default = setting.get("default").and_then(Value::as_str);
        if kind == "url" {
            snapshot.insert(name, kit_url);
        } else if required {
            if include_required {
                snapshot.insert(name, placeholder(kind));
            }
        } else if let Some(default) = default {
            snapshot.insert(name, default);
        }
    }
    snapshot
}

async fn chat_stream_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    model: &str,
    request: &Value,
    first_event_elapsed: &mut Option<Duration>,
) -> Result<String, String> {
    let payload = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface: Surface::Chat,
        model: Some(model.to_string()),
        entry: None,
        payload,
    };
    let started = Instant::now();
    let outcome = host
        .invoke(
            PLUGIN_KEY,
            wasm,
            data_dir,
            hosts,
            &invocation,
            Duration::from_millis(FIRST_EVENT_MS),
        )
        .await;
    let first_elapsed = started.elapsed();
    *first_event_elapsed = Some(first_elapsed);
    if first_elapsed > Duration::from_millis(FIRST_EVENT_MS) {
        return Err(format!(
            "first event took {} ms, over first_event_ms {FIRST_EVENT_MS} ms",
            first_elapsed.as_millis()
        ));
    }
    let mut stream = match outcome {
        Ok(CallOutcome::Stream(stream)) => stream,
        Ok(CallOutcome::Complete(_)) => {
            return Err("stream request returned a complete result".to_string());
        }
        Ok(CallOutcome::Session(_)) => {
            return Err("stream request returned a session".to_string());
        }
        Err(error) => return Err(error.to_string()),
    };
    let rest = Duration::from_millis(STREAM_REST_MS);
    let mut events = 0usize;
    let mut finished = false;
    for _ in 0..1000 {
        let item = match tokio::time::timeout(rest, stream.next_item()).await {
            Ok(Ok(Some(item))) => item,
            Ok(Ok(None)) => break,
            Ok(Err(error)) => return Err(format!("stream item error: {error}")),
            Err(_) => return Err(format!("stream stalled over {STREAM_REST_MS} ms")),
        };
        let event =
            parse_chat_event(&item).map_err(|error| format!("invalid chat event: {error}"))?;
        events += 1;
        if event.get("type").and_then(Value::as_str) == Some("finish") {
            finished = true;
            break;
        }
    }
    if !finished {
        return Err("chat stream did not end with a finish event".to_string());
    }
    Ok(format!(
        "{events} events, first in {} ms (budget {FIRST_EVENT_MS} ms)",
        first_elapsed.as_millis()
    ))
}

fn sample_number(schema: &serde_json::Map<String, Value>, integer: bool) -> Option<Value> {
    let minimum = schema.get("minimum").and_then(Value::as_f64);
    let exclusive_min = schema
        .get("exclusiveMinimum")
        .and_then(|value| match value {
            Value::Number(number) => number.as_f64(),
            Value::Bool(true) => minimum,
            _ => None,
        });
    let maximum = schema.get("maximum").and_then(Value::as_f64);
    let exclusive_max = schema
        .get("exclusiveMaximum")
        .and_then(|value| match value {
            Value::Number(number) => number.as_f64(),
            Value::Bool(true) => maximum,
            _ => None,
        });
    let lower = match (minimum, exclusive_min) {
        (Some(min), Some(exclusive)) if exclusive == min => min + 1.0,
        (Some(min), Some(exclusive)) => min.max(exclusive + 1.0),
        (Some(min), None) => min,
        (None, Some(exclusive)) => exclusive + 1.0,
        (None, None) => 1.0,
    };
    let mut value = lower;
    if integer {
        value = value.ceil();
    }
    if let Some(max) = maximum
        && value > max
    {
        return None;
    }
    if let Some(exclusive) = exclusive_max
        && value >= exclusive
    {
        value = if integer {
            (exclusive - 1.0).floor()
        } else {
            exclusive - 0.5
        };
    }
    if let Some(min) = minimum
        && value < min
    {
        return None;
    }
    if let Some(exclusive) = exclusive_min
        && value <= exclusive
    {
        return None;
    }
    if let Some(max) = maximum
        && value > max
    {
        return None;
    }
    if let Some(exclusive) = exclusive_max
        && value >= exclusive
    {
        return None;
    }
    Some(if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    })
}

fn sample_value(schema: &Value, depth: usize) -> Option<Value> {
    if depth > 8 {
        return None;
    }
    let object = schema.as_object()?;
    if let Some(value) = object.get("const") {
        return Some(value.clone());
    }
    if let Some(values) = object.get("enum").and_then(Value::as_array) {
        return values.first().cloned();
    }
    // Constraints the synthesizer cannot guarantee: let the caller fall back to the
    // invalid-input probe instead of guessing a value that may fail plugin validation.
    if object.contains_key("pattern")
        || object.contains_key("format")
        || object.contains_key("allOf")
    {
        return None;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(branches) = object.get(key).and_then(Value::as_array) {
            for branch in branches {
                if let Some(value) = sample_value(branch, depth + 1) {
                    return Some(value);
                }
            }
            return None;
        }
    }
    let kind = match object.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).next()?,
        _ => {
            if object.get("properties").is_some() || object.get("required").is_some() {
                "object"
            } else {
                return None;
            }
        }
    };
    match kind {
        "string" => {
            let minimum = object
                .get("minLength")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1) as usize;
            let mut text = if minimum > "conformance".len() {
                "x".repeat(minimum)
            } else {
                "conformance".to_string()
            };
            if let Some(maximum) = object.get("maxLength").and_then(Value::as_u64)
                && text.len() > maximum as usize
            {
                text.truncate(maximum as usize);
            }
            Some(Value::String(text))
        }
        "integer" => sample_number(object, true),
        "number" => sample_number(object, false),
        "boolean" => Some(Value::Bool(true)),
        "null" => Some(Value::Null),
        "array" => {
            let min_items = object.get("minItems").and_then(Value::as_u64).unwrap_or(0) as usize;
            let items = object.get("items");
            if min_items == 0 {
                return Some(json!([]));
            }
            let item = sample_value(items?, depth + 1)?;
            Some(Value::Array(vec![item; min_items]))
        }
        "object" => sample_object(schema, depth),
        _ => None,
    }
}

fn sample_object(schema: &Value, depth: usize) -> Option<Value> {
    let object = schema.as_object()?;
    let required = object
        .get("required")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if required.is_empty() {
        return Some(json!({}));
    }
    let properties = object.get("properties").and_then(Value::as_object)?;
    let mut out = serde_json::Map::new();
    for key in required {
        let key = key.as_str()?;
        let property = properties.get(key)?;
        out.insert(key.to_string(), sample_value(property, depth + 1)?);
    }
    Some(Value::Object(out))
}

fn schema_has_required(schema: &Value) -> bool {
    if schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| !required.is_empty())
    {
        return true;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(key).and_then(Value::as_array)
            && branches.iter().any(schema_has_required)
        {
            return true;
        }
    }
    false
}

/// Synthesizes an arguments object that satisfies `schema`'s required properties when
/// every required property has a synthesizable simple type (D138). `None` when no valid
/// arguments can be derived (the kit then falls back to the invalid-input probe).
fn sample_arguments(schema: &Value) -> Option<Value> {
    let object = schema.as_object()?;
    for key in ["anyOf", "oneOf"] {
        if let Some(branches) = object.get(key).and_then(Value::as_array) {
            let mut base_required: Vec<Value> = object
                .get("required")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let base_properties = object
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for branch in branches {
                let Some(branch) = branch.as_object() else {
                    continue;
                };
                let mut required = base_required.clone();
                if let Some(branch_required) = branch.get("required").and_then(Value::as_array) {
                    required.extend(branch_required.iter().cloned());
                }
                let mut properties = base_properties.clone();
                if let Some(branch_properties) = branch.get("properties").and_then(Value::as_object)
                {
                    for (name, value) in branch_properties {
                        properties.insert(name.clone(), value.clone());
                    }
                }
                let mut merged = serde_json::Map::new();
                merged.insert("type".to_string(), json!("object"));
                merged.insert("properties".to_string(), Value::Object(properties));
                if !required.is_empty() {
                    merged.insert("required".to_string(), Value::Array(required.clone()));
                }
                if let Some(value) = sample_object(&Value::Object(merged), 0) {
                    base_required.clear();
                    return Some(value);
                }
            }
            return if base_required.is_empty() {
                Some(json!({}))
            } else {
                None
            };
        }
    }
    sample_object(schema, 0)
}

enum OpaqueProbe {
    Response {
        response: Value,
        elapsed: Duration,
    },
    ProviderError {
        status: u16,
        code: String,
        message: String,
    },
}

fn opaque_response(bytes: &[u8]) -> Result<Value, String> {
    let response: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("opaque response is not JSON: {error}"))?;
    if response.get("schema").and_then(Value::as_str) != Some("atomic-router.opaque.response/v1") {
        return Err("opaque response schema mismatch".to_string());
    }
    if !response.get("content").is_some_and(Value::is_array) {
        return Err("opaque response content is not an array".to_string());
    }
    if !response.get("is_error").is_some_and(Value::is_boolean) {
        return Err("opaque response is_error is not a bool".to_string());
    }
    Ok(response)
}

fn response_summary(response: &Value) -> String {
    let text = response
        .get("content")
        .and_then(Value::as_array)
        .and_then(|blocks| blocks.first())
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let text: String = text.chars().take(120).collect();
    if text.is_empty() {
        format!("is_error={}", response["is_error"])
    } else {
        format!("is_error={} text={text:?}", response["is_error"])
    }
}

async fn call_opaque(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    entry_name: &str,
    arguments: Value,
) -> Result<OpaqueProbe, String> {
    let request = opaque_request(arguments);
    let payload = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface: Surface::Tool,
        model: None,
        entry: Some(entry_name.to_string()),
        payload,
    };
    let started = Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_millis(TOOL_RUN_MS + 1_000),
        host.invoke(
            PLUGIN_KEY,
            wasm,
            data_dir,
            hosts,
            &invocation,
            Duration::from_millis(TOOL_RUN_MS),
        ),
    )
    .await;
    let elapsed = started.elapsed();
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(_) => return Err(format!("tool invoke exceeded {TOOL_RUN_MS} ms")),
    };
    match outcome {
        Ok(CallOutcome::Complete(bytes)) => Ok(OpaqueProbe::Response {
            response: opaque_response(&bytes)?,
            elapsed,
        }),
        Ok(CallOutcome::Stream(_)) | Ok(CallOutcome::Session(_)) => {
            Err("tool invoke returned a non-complete result".to_string())
        }
        Err(HostError::Provider {
            status,
            code,
            message,
        }) => Ok(OpaqueProbe::ProviderError {
            status,
            code,
            message,
        }),
        Err(error) => Err(error.to_string()),
    }
}

fn is_invalid_input_rejection(probe: &OpaqueProbe) -> Option<String> {
    match probe {
        OpaqueProbe::Response { response, .. }
            if response.get("is_error").and_then(Value::as_bool) == Some(true) =>
        {
            Some(format!(
                "correctly rejected invalid input ({} )",
                response_summary(response)
            ))
        }
        OpaqueProbe::ProviderError {
            status,
            code,
            message,
        } if *status == 400 || *status == 422 => Some(format!(
            "correctly rejected invalid input (provider-error {status} {code}: {message})"
        )),
        _ => None,
    }
}

async fn opaque_tool_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    entry_name: &str,
    manifest: &Value,
) -> Result<String, String> {
    let schema = manifest.get("input_schema").cloned().unwrap_or(Value::Null);
    let has_required = schema_has_required(&schema);
    let sample = sample_arguments(&schema);
    if has_required && let Some(sample) = sample {
        let probe = call_opaque(host, wasm, data_dir, hosts, entry_name, json!({})).await?;
        let invalid_verdict = match is_invalid_input_rejection(&probe) {
            Some(verdict) => verdict,
            None => match &probe {
                OpaqueProbe::Response { response, .. } => format!(
                    "accepted empty arguments despite required fields ({})",
                    response_summary(response)
                ),
                OpaqueProbe::ProviderError {
                    status,
                    code,
                    message,
                } => {
                    return Err(format!(
                        "invalid-input probe failed: provider-error {status} {code}: {message}"
                    ));
                }
            },
        };
        let probe = call_opaque(host, wasm, data_dir, hosts, entry_name, sample).await?;
        let (response, elapsed) = match probe {
            OpaqueProbe::Response { response, elapsed } => (response, elapsed),
            OpaqueProbe::ProviderError {
                status,
                code,
                message,
            } => {
                return Err(format!(
                    "valid arguments (from input_schema) failed: provider-error {status} {code}: {message}"
                ));
            }
        };
        if response.get("is_error").and_then(Value::as_bool) == Some(true) {
            return Err(format!(
                "valid arguments (from input_schema) returned an error: {}",
                response_summary(&response)
            ));
        }
        return Ok(format!(
            "entry={entry_name} valid arguments ok in {} ms; {invalid_verdict}",
            elapsed.as_millis()
        ));
    }
    let probe = call_opaque(host, wasm, data_dir, hosts, entry_name, json!({})).await?;
    match probe {
        OpaqueProbe::Response { response, elapsed } => {
            let is_error = response.get("is_error").and_then(Value::as_bool) == Some(true);
            let detail = response_summary(&response);
            if has_required {
                if is_error {
                    Ok(format!(
                        "entry={entry_name} in {} ms; correctly rejected invalid input ({detail}; could not synthesize valid arguments from input_schema)",
                        elapsed.as_millis()
                    ))
                } else {
                    Ok(format!(
                        "entry={entry_name} in {} ms; accepted empty arguments despite required fields ({detail}; could not synthesize valid arguments from input_schema)",
                        elapsed.as_millis()
                    ))
                }
            } else {
                let note = if is_error {
                    format!(" ({detail})")
                } else {
                    String::new()
                };
                Ok(format!(
                    "entry={entry_name} in {} ms{note}",
                    elapsed.as_millis()
                ))
            }
        }
        OpaqueProbe::ProviderError {
            status,
            code,
            message,
        } => {
            let probe = OpaqueProbe::ProviderError {
                status,
                code: code.clone(),
                message: message.clone(),
            };
            if has_required {
                match is_invalid_input_rejection(&probe) {
                    Some(verdict) => Ok(format!(
                        "entry={entry_name} {verdict} (could not synthesize valid arguments from input_schema)"
                    )),
                    None => Err(format!(
                        "invalid-input probe failed: provider-error {status} {code}: {message}"
                    )),
                }
            } else {
                Err(format!(
                    "empty arguments are valid for input_schema but failed: provider-error {status} {code}: {message}"
                ))
            }
        }
    }
}

async fn error_return_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    model: &str,
    request: &Value,
) -> Result<String, String> {
    let payload = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface: Surface::Chat,
        model: Some(model.to_string()),
        entry: None,
        payload,
    };
    let outcome = tokio::time::timeout(
        Duration::from_millis(FIRST_EVENT_MS + 1_000),
        host.invoke(
            PLUGIN_KEY,
            wasm,
            data_dir,
            hosts,
            &invocation,
            Duration::from_millis(FIRST_EVENT_MS),
        ),
    )
    .await;
    match outcome {
        Ok(Err(HostError::Provider { status, code, .. })) => {
            Ok(format!("provider-error {status} {code}"))
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => {
            decode_chat_response(&bytes)
                .map_err(|error| format!("invalid complete result: {error}"))?;
            Ok("valid complete result (no required settings)".to_string())
        }
        Ok(Ok(CallOutcome::Stream(mut stream))) => {
            let item = match tokio::time::timeout(
                Duration::from_millis(STREAM_REST_MS),
                stream.next_item(),
            )
            .await
            {
                Ok(Ok(Some(item))) => item,
                Ok(Ok(None)) => return Err("stream ended with no event".to_string()),
                Ok(Err(error)) => return Err(error.to_string()),
                Err(_) => return Err("stream stalled".to_string()),
            };
            parse_chat_event(&item).map_err(|error| format!("invalid chat event: {error}"))?;
            Ok("valid stream result (no required settings)".to_string())
        }
        Ok(Ok(CallOutcome::Session(_))) => Err("chat invoke returned a session".to_string()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("error return exceeded {FIRST_EVENT_MS} ms")),
    }
}

/// Compares every golden JSON fixture via `translation` (the same assertions as the P3
/// golden test, run by the kit).
fn check_fixtures() -> Result<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut cases = 0usize;
    for (dir_name, wire_format) in [
        ("openai_chat", WireFormat::OpenaiChat),
        ("openai_responses", WireFormat::OpenaiResponses),
        ("anthropic_messages", WireFormat::AnthropicMessages),
    ] {
        let dir = root.join(dir_name);
        let read = |name: &str| -> Result<Value, String> {
            let path = dir.join(name);
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
        };
        let request = read("request_tool_call.json")?;
        let decoded = decode_chat_request(wire_format, &request["client_request"])
            .map_err(|error| format!("{dir_name} request decode: {error}"))?;
        if decoded.normalized != request["normalized_request"] {
            return Err(format!("{dir_name} normalized request mismatch"));
        }
        let response = read("response_tool_call.json")?;
        let client = encode_chat_response(
            wire_format,
            "test-chat",
            &response["provider_response"],
            &Extensions::new(),
        )
        .map_err(|error| format!("{dir_name} response encode: {error}"))?;
        if client != response["client_response"] {
            return Err(format!("{dir_name} client response mismatch"));
        }
        for case in ["stream_text_and_tool_delta.json", "stream_error.json"] {
            let stream = read(case)?;
            let events = stream["provider_events"]
                .as_array()
                .ok_or_else(|| format!("{dir_name} {case}: provider_events"))?;
            let mut encoder = ChatStreamEncoder::new(wire_format, "test-chat", Extensions::new());
            let mut bytes = Vec::new();
            for event in events {
                bytes.extend(encoder.push(event));
            }
            if !encoder.is_finished() {
                return Err(format!("{dir_name} {case}: stream must finish"));
            }
            let client_sse = stream["client_sse"]
                .as_str()
                .ok_or_else(|| format!("{dir_name} {case}: client_sse"))?;
            let rendered =
                String::from_utf8(bytes).map_err(|error| format!("{dir_name} {case}: {error}"))?;
            if rendered != client_sse {
                return Err(format!("{dir_name} {case}: client_sse mismatch"));
            }
            cases += 1;
        }
        cases += 2;
    }
    Ok(format!("{cases} golden cases match"))
}

async fn serve_stub() -> Option<(String, tokio::task::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let app = Router::new()
        .route("/kit/install", get(|| async { axum::Json(json!({})) }))
        .route("/kit/chat", post(chat_stub))
        .route("/kit/{surface}", post(surface_stub));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Some((format!("http://127.0.0.1:{port}/kit"), handle))
}

async fn chat_stub() -> impl IntoResponse {
    let body = [
        r#"{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"conformance"}"#,
        r#"{"schema":"atomic-router.chat.event/v1","type":"usage","input_tokens":1,"output_tokens":1,"cached_input_tokens":0,"measures":{}}"#,
        r#"{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"stop"}"#,
    ]
    .join("\n")
        + "\n";
    ([(CONTENT_TYPE, "application/x-ndjson")], body)
}

async fn surface_stub(AxumPath(surface): AxumPath<String>) -> impl IntoResponse {
    let body = match surface.as_str() {
        "tool" | "media" => json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": "ok"}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}}
        }),
        "decision" => json!({
            "schema": "atomic-router.decision.response/v1",
            "answers": [],
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"requests": 1}}
        }),
        "embedding" => json!({
            "schema": "atomic-router.embedding.response/v1",
            "embeddings": [[0.1, 0.2]],
            "usage": {"input_tokens": 1, "output_tokens": 0, "cached_input_tokens": 0, "measures": {}}
        }),
        "audio_tts" => json!({
            "schema": "atomic-router.audio_tts.response/v1",
            "audio_base64": "",
            "mime": "audio/mpeg",
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
        }),
        "audio_stt" => json!({
            "schema": "atomic-router.audio_stt.response/v1",
            "text": "ok",
            "usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"seconds": 1}}
        }),
        _ => json!({"error": {"code": "not_found", "message": "unknown surface"}}),
    };
    axum::Json(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_arguments_derives_required_values() {
        assert_eq!(
            sample_arguments(&json!({"type": "object"})),
            Some(json!({}))
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {
                    "keywords": {"type": "string", "minLength": 3},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50},
                    "flag": {"type": "boolean"}
                },
                "required": ["keywords", "limit", "flag"]
            })),
            Some(json!({"keywords": "conformance", "limit": 1, "flag": true}))
        );
        // anyOf required branch merges with parent properties.
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {
                    "public_url": {"type": "string"},
                    "job_title": {"type": "string"}
                },
                "anyOf": [{"required": ["public_url"]}, {"required": ["job_title"]}]
            })),
            Some(json!({"public_url": "conformance"}))
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"x": {"type": "object", "additionalProperties": true}},
                "required": ["x"]
            })),
            Some(json!({"x": {}}))
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"x": {"type": "string"}},
                "required": []
            })),
            Some(json!({}))
        );
        // An unsupported required property yields None instead of guessing.
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"x": {"type": "weird"}},
                "required": ["x"]
            })),
            None
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"x": {"type": "string", "format": "uuid"}},
                "required": ["x"]
            })),
            None
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"x": {"type": "string", "pattern": "^[a-z]+$"}},
                "required": ["x"]
            })),
            None
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"n": {"type": "integer", "exclusiveMinimum": 5}},
                "required": ["n"]
            })),
            Some(json!({"n": 6}))
        );
        assert_eq!(
            sample_arguments(&json!({
                "type": "object",
                "properties": {"n": {"type": "number", "exclusiveMaximum": 1}},
                "required": ["n"]
            })),
            Some(json!({"n": 0.5}))
        );
        assert!(schema_has_required(&json!({
            "type": "object",
            "anyOf": [{"required": ["public_url"]}, {"required": ["job_title"]}]
        })));
        assert!(!schema_has_required(&json!({"type": "object"})));
    }

    #[test]
    fn invalid_input_verdict_classifies_rejections() {
        let response = json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": "message required"}],
            "is_error": true,
            "usage": {"measures": {"calls": 1}}
        });
        let rejection = is_invalid_input_rejection(&OpaqueProbe::Response {
            response,
            elapsed: Duration::from_millis(1),
        })
        .expect("is_error rejection");
        assert!(rejection.contains("correctly rejected invalid input"));
        assert!(rejection.contains("message required"));

        let provider = is_invalid_input_rejection(&OpaqueProbe::ProviderError {
            status: 400,
            code: "invalid_request".to_string(),
            message: "keywords field required".to_string(),
        })
        .expect("provider-error rejection");
        assert!(provider.contains("correctly rejected invalid input"));
        assert!(provider.contains("400 invalid_request"));

        let accepted = is_invalid_input_rejection(&OpaqueProbe::Response {
            response: json!({
                "schema": "atomic-router.opaque.response/v1",
                "content": [],
                "is_error": false,
                "usage": {"measures": {"calls": 1}}
            }),
            elapsed: Duration::from_millis(1),
        });
        assert!(accepted.is_none());
        let server_error = is_invalid_input_rejection(&OpaqueProbe::ProviderError {
            status: 500,
            code: "upstream_error".to_string(),
            message: "boom".to_string(),
        });
        assert!(server_error.is_none());
    }
}
