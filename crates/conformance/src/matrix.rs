//! The contract matrix: fixture comparison (`translation`), contract predicate,
//! descriptor validation (`shared::validate`), `describe`, `install`, `sync`, a chat
//! stream, an opaque tool call, an error return, and the budgets (implementation-plan
//! "Provider conformance kit", contract 0.2.0 D147).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use atomic_router_provider_host::{
    CallContext, CallOutcome, DependencyProvider, DescribeResult, HostConfig, HostError,
    HostInvocation, InstalledDependency, ProviderHost,
};
use atomic_router_shared::price::Price;
use atomic_router_shared::settings::{SettingsSnapshot, SettingsSource};
use atomic_router_shared::surface::{Surface, WireFormat};
use atomic_router_shared::validate;
use atomic_router_translation::{
    ChatStreamEncoder, Extensions, decode_chat_request, decode_chat_response, encode_chat_response,
    opaque_request, parse_chat_event,
};
use axum::Router;
use axum::extract::{Path as AxumPath, State};
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use serde_json::{Value, json};
use tokio::net::TcpListener;

/// The exact contract string (D84).
pub const CONTRACT: &str = "atomic-router:provider@0.4.0";
const PLUGIN_KEY: &str = "local:conformance";

const DESCRIBE_MS: u64 = 5_000;
const INSTALL_MS: u64 = 30_000;
/// `sync_ms` default (data-shapes §2, D147).
const SYNC_MS: u64 = 180_000;
const FIRST_EVENT_MS: u64 = 30_000;
const CPU_BUDGET_MS: u64 = 5_000;
const MEMORY_MIB: u64 = 256;
const MAX_INSTANCES: usize = 8;
/// Bound on the rest of a chat stream after the first event: `first_event_ms` covers
/// only invoke start → first response event (data-shapes §2).
const STREAM_REST_MS: u64 = 30_000;
/// `tool_run_ms` default (data-shapes §9).
const TOOL_RUN_MS: u64 = 60_000;

/// Timing budgets the kit enforces. [`Budgets::default`] is the contract default
/// (`describe_ms` 5 s, `install_ms` 30 s, `first_event_ms` 30 s; data-shapes §2). [`run`]
/// always uses the default; [`run_with`] lets a caller relax the host-speed limits for
/// slow environments (for example the network-plugin conformance test on a cold CI
/// runner) without weakening the default budget checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    pub describe_ms: u64,
    pub install_ms: u64,
    pub first_event_ms: u64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            describe_ms: DESCRIBE_MS,
            install_ms: INSTALL_MS,
            first_event_ms: FIRST_EVENT_MS,
        }
    }
}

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

struct KitSettings {
    snapshots: std::collections::HashMap<String, SettingsSnapshot>,
}

impl SettingsSource for KitSettings {
    fn snapshot(&self, plugin_key: &str) -> SettingsSnapshot {
        self.snapshots.get(plugin_key).cloned().unwrap_or_default()
    }
}

#[derive(Clone)]
struct DepNode {
    key: String,
    slug: String,
    hosts: Vec<String>,
    entries: std::collections::HashMap<(atomic_router_shared::surface::EntryKind, String), Price>,
    models: std::collections::HashMap<(Surface, String), Price>,
    declared: Vec<String>,
    wasm_path: std::path::PathBuf,
    data_dir: std::path::PathBuf,
    settings: SettingsSnapshot,
}

/// In-memory dependency resolver built from the kit's `--dep` map and each dependency's
/// described descriptor (D148).
struct KitDependencies {
    main_key: String,
    main_declared: Vec<String>,
    nodes: std::collections::HashMap<String, DepNode>,
}

impl DependencyProvider for KitDependencies {
    fn declared(&self, plugin_key: &str) -> Result<Vec<String>, String> {
        if plugin_key == self.main_key {
            Ok(self.main_declared.clone())
        } else {
            Ok(self
                .nodes
                .get(plugin_key)
                .map(|node| node.declared.clone())
                .unwrap_or_default())
        }
    }

    fn installed(&self, id_or_key: &str) -> Result<Option<InstalledDependency>, String> {
        let key =
            validate::dependency_plugin_key(id_or_key).unwrap_or_else(|| id_or_key.to_string());
        Ok(self.nodes.get(&key).map(|node| InstalledDependency {
            id: key.clone(),
            plugin_key: node.key.clone(),
            slug: node.slug.clone(),
            status: atomic_router_shared::surface::PluginStatus::Active,
            hosts: node.hosts.clone(),
        }))
    }

    fn entry(
        &self,
        plugin_key: &str,
        local_name: &str,
        kind: atomic_router_shared::surface::EntryKind,
    ) -> Result<Option<Price>, String> {
        Ok(self
            .nodes
            .get(plugin_key)
            .and_then(|node| node.entries.get(&(kind, local_name.to_string())).cloned()))
    }

    fn model(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
    ) -> Result<Option<Price>, String> {
        Ok(self.nodes.get(plugin_key).and_then(|node| {
            node.models
                .get(&(surface, declared_name.to_string()))
                .cloned()
        }))
    }

    fn wasm(&self, plugin_key: &str) -> Result<Vec<u8>, String> {
        let node = self
            .nodes
            .get(plugin_key)
            .ok_or_else(|| format!("dependency {plugin_key} not mapped"))?;
        std::fs::read(&node.wasm_path)
            .map_err(|error| format!("read {}: {error}", node.wasm_path.display()))
    }

    fn data_dir(&self, plugin_key: &str) -> Result<std::path::PathBuf, String> {
        self.nodes
            .get(plugin_key)
            .map(|node| node.data_dir.clone())
            .ok_or_else(|| format!("dependency {plugin_key} not mapped"))
    }
}

async fn build_kit_dependencies(
    describe_host: &ProviderHost,
    descriptor: &Value,
    dependencies: &DependencyMap,
    data_dir: &Path,
    kit_url: &str,
) -> Result<(KitDependencies, Vec<String>), String> {
    let main_declared: Vec<String> = descriptor
        .get("dependencies")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut canonical_map: std::collections::HashMap<String, std::path::PathBuf> =
        std::collections::HashMap::new();
    for (declared, path) in dependencies {
        let canonical =
            validate::dependency_plugin_key(declared).unwrap_or_else(|| declared.clone());
        canonical_map.insert(declared.clone(), path.clone());
        canonical_map.insert(canonical, path.clone());
    }
    let mut nodes: std::collections::HashMap<String, DepNode> = std::collections::HashMap::new();
    let mut missing: Vec<String> = Vec::new();
    let mut stack: Vec<String> = main_declared.clone();
    while let Some(declared) = stack.pop() {
        let Some(key) = validate::dependency_plugin_key(&declared) else {
            continue;
        };
        if nodes.contains_key(&key) {
            continue;
        }
        let Some(path) = canonical_map
            .get(&declared)
            .or_else(|| canonical_map.get(&key))
            .cloned()
        else {
            missing.push(declared);
            continue;
        };
        let wasm =
            std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
        let slug = atomic_router_shared::naming::slug(&key);
        let dep_data = data_dir.join("deps").join(&slug);
        std::fs::create_dir_all(&dep_data).map_err(|error| error.to_string())?;
        let dep_descriptor = match describe_host.describe(&key, &wasm, &dep_data, &[]).await {
            Ok(DescribeResult::Descriptor(descriptor)) => descriptor,
            Ok(DescribeResult::Incompatible { message, .. }) => {
                return Err(format!("dependency {key} incompatible: {message}"));
            }
            Err(error) => return Err(format!("dependency {key} describe: {error}")),
        };
        let declared_deps: Vec<String> = dep_descriptor
            .get("dependencies")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        for child in &declared_deps {
            stack.push(child.clone());
        }
        let hosts = runtime_hosts(&dep_descriptor);
        let settings = snapshot_from_descriptor(&dep_descriptor, kit_url, true);
        let mut entries = std::collections::HashMap::new();
        for entry in dep_descriptor
            .get("entries")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let kind = match entry.get("kind").and_then(Value::as_str) {
                Some("media") => atomic_router_shared::surface::EntryKind::Media,
                _ => atomic_router_shared::surface::EntryKind::Tool,
            };
            let manifest = entry.get("manifest").cloned().unwrap_or(Value::Null);
            let name = manifest
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let Ok(price) = serde_json::from_value::<Price>(
                manifest.get("price").cloned().unwrap_or(Value::Null),
            ) {
                entries.insert((kind, name), price);
            }
        }
        let mut models = std::collections::HashMap::new();
        for model in dep_descriptor
            .get("models")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let name = model
                .get("declared_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let Ok(surface) = model
                .get("surface")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .parse::<Surface>()
            else {
                continue;
            };
            if let Ok(price) =
                serde_json::from_value::<Price>(model.get("price").cloned().unwrap_or(Value::Null))
            {
                models.insert((surface, name), price);
            }
        }
        nodes.insert(
            key.clone(),
            DepNode {
                key,
                slug,
                hosts,
                entries,
                models,
                declared: declared_deps,
                wasm_path: path,
                data_dir: dep_data,
                settings,
            },
        );
    }
    Ok((
        KitDependencies {
            main_key: PLUGIN_KEY.to_string(),
            main_declared,
            nodes,
        },
        missing,
    ))
}

fn host_config(budgets: Budgets) -> HostConfig {
    HostConfig {
        cpu_budget_ms: CPU_BUDGET_MS,
        memory_mib: MEMORY_MIB,
        max_instances: MAX_INSTANCES,
        describe_ms: budgets.describe_ms,
        install_ms: budgets.install_ms,
        sync_ms: SYNC_MS,
        tool_run_ms: TOOL_RUN_MS,
        media_ms: 300_000,
        decision_ms: 30_000,
        audio_ms: 300_000,
        embedding_ms: 30_000,
        total_ms: 600_000,
    }
}

/// Local wasm build per declared dependency id or plugin key (D148); wired into the
/// dependency checks in Stream 3.
pub type DependencyMap = std::collections::BTreeMap<String, std::path::PathBuf>;

/// Runs the whole kit against the plugin at `path` (golden fixtures + all plugin checks)
/// with the default [`Budgets`].
pub fn run(path: impl AsRef<Path>) -> Report {
    run_with(path, Budgets::default())
}

/// Runs the whole kit against the plugin at `path` (golden fixtures + all plugin checks)
/// with caller-supplied timing [`Budgets`]. The default budget check is the same as
/// [`run`]'s; only the thresholds change.
pub fn run_with(path: impl AsRef<Path>, budgets: Budgets) -> Report {
    run_with_dependencies(path, budgets, &DependencyMap::new())
}

/// [`run_with`] with a dependency map (`declared id`/plugin key → local wasm path, D148).
pub fn run_with_dependencies(
    path: impl AsRef<Path>,
    budgets: Budgets,
    dependencies: &DependencyMap,
) -> Report {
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
    let plugin_report = runtime.block_on(run_plugin(&wasm, budgets, dependencies));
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

async fn run_plugin(wasm: &[u8], budgets: Budgets, dependencies: &DependencyMap) -> Report {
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
        host_config(budgets),
        Arc::new(KitSettings {
            snapshots: std::collections::HashMap::new(),
        }),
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
                if describe_elapsed <= Duration::from_millis(budgets.describe_ms) {
                    Ok(format!(
                        "{} ms (budget {} ms)",
                        describe_elapsed.as_millis(),
                        budgets.describe_ms
                    ))
                } else {
                    Err(format!(
                        "{} ms exceeds describe_ms {} ms",
                        describe_elapsed.as_millis(),
                        budgets.describe_ms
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
            "sync",
            "chat_stream",
            "opaque_tool_call",
            "error_return",
            "dependencies",
            "call_plugin",
            "budgets",
        ] {
            report.push(name, Err("no descriptor".to_string()));
        }
        let _ = std::fs::remove_dir_all(&data_dir);
        server.abort();
        return report;
    };

    let hosts = runtime_hosts(&descriptor);
    // D147: the contract exports `sync`; with the empty settings snapshot a plugin with a
    // required setting unset must return ok without network (keyless no-op).
    let started = Instant::now();
    let sync_result = describe_host
        .sync(PLUGIN_KEY, wasm, &data_dir, &hosts)
        .await;
    let sync_elapsed = started.elapsed();
    report.push(
        "sync",
        match sync_result {
            Ok(()) => Ok(format!(
                "{} ms (budget {SYNC_MS} ms)",
                sync_elapsed.as_millis()
            )),
            Err(error) => Err(error.to_string()),
        },
    );
    let kit_snapshot = snapshot_from_descriptor(&descriptor, &kit_url, true);
    let error_snapshot = snapshot_from_descriptor(&descriptor, &kit_url, false);
    let (kit_dependencies, missing_dependencies) = match build_kit_dependencies(
        &describe_host,
        &descriptor,
        dependencies,
        &data_dir,
        &kit_url,
    )
    .await
    {
        Ok(result) => result,
        Err(error) => {
            report.push("dependencies", Err(error.clone()));
            report.push("call_plugin", Err(error));
            let _ = std::fs::remove_dir_all(&data_dir);
            server.abort();
            return report;
        }
    };
    let kit_dependencies = Arc::new(kit_dependencies);
    let mut kit_snapshots = std::collections::HashMap::new();
    kit_snapshots.insert(PLUGIN_KEY.to_string(), kit_snapshot);
    for (key, node) in &kit_dependencies.nodes {
        kit_snapshots.insert(key.clone(), node.settings.clone());
    }
    let mut error_snapshots = std::collections::HashMap::new();
    error_snapshots.insert(PLUGIN_KEY.to_string(), error_snapshot);
    let kit_host = ProviderHost::new(
        host_config(budgets),
        Arc::new(KitSettings {
            snapshots: kit_snapshots,
        }),
    )
    .map(|host| host.with_dependencies(kit_dependencies.clone()));
    let error_host = ProviderHost::new(
        host_config(budgets),
        Arc::new(KitSettings {
            snapshots: error_snapshots,
        }),
    )
    .map(|host| host.with_dependencies(kit_dependencies.clone()));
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
            Duration::from_millis(budgets.install_ms),
        )
        .await;
    let install_elapsed = started.elapsed();
    report.push(
        "install",
        match install {
            Ok(()) if install_elapsed <= Duration::from_millis(budgets.install_ms) => Ok(format!(
                "{} ms (budget {} ms)",
                install_elapsed.as_millis(),
                budgets.install_ms
            )),
            Ok(()) => Err(format!(
                "{} ms exceeds install_ms {} ms",
                install_elapsed.as_millis(),
                budgets.install_ms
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

    // chat stream (skipped for tool-only / media-only plugins)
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
                budgets,
                &mut first_event_elapsed,
            )
            .await
        }
        _ => Ok("skipped: no chat model in descriptor".to_string()),
    };
    report.push("chat_stream", chat_result);

    // opaque tool/media call (the first tool entry, else the first media entry)
    let opaque_entry = first_opaque_entry(&descriptor);
    let tool_result = match &opaque_entry {
        Some((name, manifest, surface)) => {
            opaque_tool_check(&kit_host, wasm, &data_dir, &hosts, *surface, name, manifest).await
        }
        None => Ok("skipped: no tool or media entry in descriptor".to_string()),
    };
    report.push("opaque_tool_call", tool_result);

    // error return (every required non-url setting omitted from the snapshot)
    let error_result = match (&chat_model, &chat_request) {
        (Some(model), Some(request)) => {
            error_return_check(
                &error_host,
                wasm,
                &data_dir,
                &hosts,
                model,
                request,
                budgets,
            )
            .await
        }
        _ => match &opaque_entry {
            Some((name, _, surface)) => {
                opaque_error_return_check(&error_host, wasm, &data_dir, &hosts, *surface, name)
                    .await
            }
            None => Ok("skipped: no chat model or opaque entry in descriptor".to_string()),
        },
    };
    report.push("error_return", error_result);

    // D148 dependency checks: descriptor dependency graph + call-plugin round trip.
    let dependencies_result =
        dependencies_check(&descriptor, &kit_dependencies, &missing_dependencies);
    report.push("dependencies", dependencies_result);
    let call_plugin_result =
        call_plugin_check(&kit_host, wasm, &data_dir, &hosts, &descriptor).await;
    report.push("call_plugin", call_plugin_result);

    // budgets
    let mut exceeded = Vec::new();
    if describe_elapsed > Duration::from_millis(budgets.describe_ms) {
        exceeded.push("describe_ms");
    }
    if install_elapsed > Duration::from_millis(budgets.install_ms) {
        exceeded.push("install_ms");
    }
    if let Some(first_event) = first_event_elapsed
        && first_event > Duration::from_millis(budgets.first_event_ms)
    {
        exceeded.push("first_event_ms");
    }
    let timings = match first_event_elapsed {
        Some(first_event) => format!(
            "describe={}ms/{}ms install={}ms/{}ms first_event={}ms/{}ms cpu_budget={CPU_BUDGET_MS}ms memory={MEMORY_MIB}MiB",
            describe_elapsed.as_millis(),
            budgets.describe_ms,
            install_elapsed.as_millis(),
            budgets.install_ms,
            first_event.as_millis(),
            budgets.first_event_ms
        ),
        None => format!(
            "describe={}ms/{}ms install={}ms/{}ms first_event=n/a (no chat model) cpu_budget={CPU_BUDGET_MS}ms memory={MEMORY_MIB}MiB",
            describe_elapsed.as_millis(),
            budgets.describe_ms,
            install_elapsed.as_millis(),
            budgets.install_ms
        ),
    };
    let budget_check = if !exceeded.is_empty() {
        Err(format!("exceeded: {} ({timings})", exceeded.join(", ")))
    } else {
        Ok(timings)
    };
    report.push("budgets", budget_check);

    let _ = std::fs::remove_dir_all(&data_dir);
    server.abort();
    report
}

fn dependencies_check(
    descriptor: &Value,
    deps: &KitDependencies,
    missing: &[String],
) -> Result<String, String> {
    let _ = descriptor;
    if deps.main_declared.is_empty() {
        return Ok("skipped: no dependencies".to_string());
    }
    let mut errors = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for id in &deps.main_declared {
        let Some(key) = validate::dependency_plugin_key(id) else {
            errors.push(format!("invalid dependency id {id:?}"));
            continue;
        };
        if !seen.insert(id.clone()) {
            errors.push(format!("duplicate dependency {id:?}"));
        }
        if key == deps.main_key {
            errors.push(format!("dependency {id:?} is the plugin's own key"));
        }
    }
    if !missing.is_empty() {
        errors.push(format!(
            "unmapped dependencies: {} (pass --dep <id>=<wasm>)",
            missing.join(", ")
        ));
    }
    let mut edges: Vec<(String, Vec<String>)> = vec![(
        deps.main_key.clone(),
        deps.main_declared
            .iter()
            .filter_map(|dependency| validate::dependency_plugin_key(dependency))
            .collect(),
    )];
    for (key, node) in &deps.nodes {
        edges.push((
            key.clone(),
            node.declared
                .iter()
                .filter_map(|dependency| validate::dependency_plugin_key(dependency))
                .collect(),
        ));
    }
    if let Some(cycle) = validate::dependency_cycle(&edges) {
        errors.push(format!("dependency cycle: {}", cycle.join(" -> ")));
    }
    if errors.is_empty() {
        Ok(format!(
            "{} dependencies valid ({} resolved)",
            deps.main_declared.len(),
            deps.nodes.len()
        ))
    } else {
        Err(errors.join("; "))
    }
}

fn probe_summary(probe: &OpaqueProbe) -> String {
    match probe {
        OpaqueProbe::Response { response, .. } => response_summary(response),
        OpaqueProbe::ProviderError {
            status,
            code,
            message,
        } => format!("provider-error {status} {code}: {message}"),
    }
}

async fn call_plugin_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    descriptor: &Value,
) -> Result<String, String> {
    let has_dependencies = descriptor
        .get("dependencies")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    if !has_dependencies {
        return Ok("skipped: no dependencies".to_string());
    }
    let has_tool = |name: &str| {
        descriptor
            .get("entries")
            .and_then(Value::as_array)
            .is_some_and(|entries| {
                entries.iter().any(|entry| {
                    entry.get("kind").and_then(Value::as_str) == Some("tool")
                        && entry
                            .get("manifest")
                            .and_then(|manifest| manifest.get("name"))
                            .and_then(Value::as_str)
                            == Some(name)
                })
            })
    };
    if !(has_tool("call_dep") && has_tool("call_undeclared")) {
        return Ok("dependencies resolved (no call_dep fixture entry)".to_string());
    }
    let ok = call_opaque(
        host,
        wasm,
        data_dir,
        hosts,
        Surface::Tool,
        "call_dep",
        json!({"message": "ping"}),
    )
    .await?;
    match &ok {
        OpaqueProbe::Response { response, .. } => {
            if response.get("is_error").and_then(Value::as_bool) == Some(true) {
                return Err(format!(
                    "call_dep returned is_error=true: {}",
                    response_summary(response)
                ));
            }
            let text = response
                .get("content")
                .and_then(Value::as_array)
                .and_then(|blocks| blocks.first())
                .and_then(|block| block.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !text.contains("dep_echo") {
                return Err(format!(
                    "call_dep response missing dep_echo content: {text:?}"
                ));
            }
        }
        other => {
            return Err(format!("call_dep failed: {}", probe_summary(other)));
        }
    }
    let failed = call_opaque(
        host,
        wasm,
        data_dir,
        hosts,
        Surface::Tool,
        "call_dep",
        json!({"message": "x", "fail": true}),
    )
    .await?;
    match &failed {
        OpaqueProbe::ProviderError { status, code, .. }
            if *status == 400 && code == "dep_error" => {}
        other => {
            return Err(format!(
                "dependency provider-error did not propagate: {}",
                probe_summary(other)
            ));
        }
    }
    let undeclared = call_opaque(
        host,
        wasm,
        data_dir,
        hosts,
        Surface::Tool,
        "call_undeclared",
        json!({}),
    )
    .await?;
    match &undeclared {
        OpaqueProbe::ProviderError { status, code, .. }
            if *status == 400 && code == "dependency_not_declared" => {}
        other => {
            return Err(format!(
                "undeclared dependency not rejected: {}",
                probe_summary(other)
            ));
        }
    }
    Ok(
        "call_plugin round-trip ok; dependency provider-error propagated; undeclared rejected"
            .to_string(),
    )
}

/// The loopback host of the in-process stub (`serve_stub`).
const STUB_HOST: &str = "127.0.0.1";

/// The runtime host allowlist for the kit's host calls: the descriptor's `hosts` plus
/// `127.0.0.1` because every `url` setting (`base_url` included) is rewritten to the
/// loopback stub, so network plugins must be allowed to reach it. The descriptor itself
/// is not modified; `validate` still checks its declared hosts.
fn runtime_hosts(descriptor: &Value) -> Vec<String> {
    let mut hosts: Vec<String> = descriptor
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
    if !hosts
        .iter()
        .any(|host| host.eq_ignore_ascii_case(STUB_HOST))
    {
        hosts.push(STUB_HOST.to_string());
    }
    hosts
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

/// First opaque entry: a `tool` entry when the plugin has one, else a `media` entry, with
/// the invoke surface that kind uses.
fn first_opaque_entry(descriptor: &Value) -> Option<(String, Value, Surface)> {
    first_entry(descriptor, "tool")
        .map(|(name, manifest)| (name, manifest, Surface::Tool))
        .or_else(|| {
            first_entry(descriptor, "media")
                .map(|(name, manifest)| (name, manifest, Surface::Media))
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

#[allow(clippy::too_many_arguments)]
async fn chat_stream_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    model: &str,
    request: &Value,
    budgets: Budgets,
    first_event_elapsed: &mut Option<Duration>,
) -> Result<String, String> {
    let payload = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface: Surface::Chat,
        model: Some(model.to_string()),
        entry: None,
        payload,
        context: CallContext::default(),
    };
    let started = Instant::now();
    let outcome = host
        .invoke(
            PLUGIN_KEY,
            wasm,
            data_dir,
            hosts,
            &invocation,
            Duration::from_millis(budgets.first_event_ms),
        )
        .await;
    let first_elapsed = started.elapsed();
    *first_event_elapsed = Some(first_elapsed);
    if first_elapsed > Duration::from_millis(budgets.first_event_ms) {
        return Err(format!(
            "first event took {} ms, over first_event_ms {} ms",
            first_elapsed.as_millis(),
            budgets.first_event_ms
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
        "{events} events, first in {} ms (budget {} ms)",
        first_elapsed.as_millis(),
        budgets.first_event_ms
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
    surface: Surface,
    entry_name: &str,
    arguments: Value,
) -> Result<OpaqueProbe, String> {
    let request = opaque_request(arguments);
    let payload = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface,
        model: None,
        entry: Some(entry_name.to_string()),
        payload,
        context: CallContext::default(),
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
    surface: Surface,
    entry_name: &str,
    manifest: &Value,
) -> Result<String, String> {
    let schema = manifest.get("input_schema").cloned().unwrap_or(Value::Null);
    let has_required = schema_has_required(&schema);
    let sample = sample_arguments(&schema);
    if has_required && let Some(sample) = sample {
        let probe =
            call_opaque(host, wasm, data_dir, hosts, surface, entry_name, json!({})).await?;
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
        let probe = call_opaque(host, wasm, data_dir, hosts, surface, entry_name, sample).await?;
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
    let probe = call_opaque(host, wasm, data_dir, hosts, surface, entry_name, json!({})).await?;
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

async fn opaque_error_return_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    surface: Surface,
    entry_name: &str,
) -> Result<String, String> {
    let payload =
        serde_json::to_vec(&opaque_request(json!({}))).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface,
        model: None,
        entry: Some(entry_name.to_string()),
        payload,
        context: CallContext::default(),
    };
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
    match outcome {
        Ok(Err(HostError::Provider { status, code, .. })) => {
            Ok(format!("provider-error {status} {code}"))
        }
        Ok(Ok(CallOutcome::Complete(bytes))) => {
            opaque_response(&bytes).map_err(|error| format!("invalid complete result: {error}"))?;
            Ok("valid complete result (no required settings)".to_string())
        }
        Ok(Ok(CallOutcome::Stream(_))) | Ok(Ok(CallOutcome::Session(_))) => {
            Err("opaque invoke returned a non-complete result".to_string())
        }
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("error return exceeded {TOOL_RUN_MS} ms")),
    }
}

async fn error_return_check(
    host: &ProviderHost,
    wasm: &[u8],
    data_dir: &Path,
    hosts: &[String],
    model: &str,
    request: &Value,
    budgets: Budgets,
) -> Result<String, String> {
    let payload = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    let invocation = HostInvocation {
        surface: Surface::Chat,
        model: Some(model.to_string()),
        entry: None,
        payload,
        context: CallContext::default(),
    };
    let outcome = tokio::time::timeout(
        Duration::from_millis(budgets.first_event_ms + 1_000),
        host.invoke(
            PLUGIN_KEY,
            wasm,
            data_dir,
            hosts,
            &invocation,
            Duration::from_millis(budgets.first_event_ms),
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
        Err(_) => Err(format!(
            "error return exceeded {} ms",
            budgets.first_event_ms
        )),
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
    let base = format!("http://127.0.0.1:{port}/kit");
    let app = Router::new()
        .route("/kit/install", get(|| async { axum::Json(json!({})) }))
        .route("/kit/chat", post(chat_stub))
        .route("/kit/{*path}", any(path_stub))
        .with_state(Arc::new(base.clone()));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Some((base, handle))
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

/// Responses for the test plugin's direct surface paths (`{base}/{surface}`). Network
/// plugins append their upstream API paths under `{base}` (for example `/chat/completions`
/// or `/v2/jobs/search`), handled by [`path_stub`].
fn surface_stub(path: &str) -> Option<Value> {
    let body = match path {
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
        _ => return None,
    };
    Some(body)
}

/// Catch-all stub for upstream API paths: canned, contract-valid responses keyed by the
/// path shape so network provider plugins answer from the stub and never reach a real
/// upstream. Every `url` setting points at this server (`{base}`).
async fn path_stub(
    State(base): State<Arc<String>>,
    method: Method,
    AxumPath(path): AxumPath<String>,
    body: axum::body::Bytes,
) -> Response {
    let path = path.trim_start_matches('/');
    if let Some(body) = surface_stub(path) {
        return axum::Json(body).into_response();
    }
    if path.ends_with("chat/completions") {
        return if wants_stream(&body) {
            (
                [(CONTENT_TYPE, "text/event-stream")],
                openai_chat_stream_stub(),
            )
                .into_response()
        } else {
            axum::Json(json!({
                "id": "conformance",
                "object": "chat.completion",
                "created": 0,
                "model": "conformance",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": "conformance"},
                    "finish_reason": "stop"
                }],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
            }))
            .into_response()
        };
    }
    if path.ends_with("embeddings") {
        return axum::Json(json!({
            "object": "list",
            "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2]}],
            "model": "conformance",
            "usage": {"prompt_tokens": 1, "total_tokens": 2}
        }))
        .into_response();
    }
    if path.ends_with("images/generations") || path.ends_with("images/edits") {
        return axum::Json(json!({
            "created": 0,
            "data": [{"url": "https://stub.invalid/conformance.png"}],
            "meta": {"usage": {"credits_used": 1, "usd_spent": 0.0008}}
        }))
        .into_response();
    }
    if path == "v1/tools" || path.starts_with("v1/tools/") {
        // aimlapi Agent Tools: search/list, run (sync `completed`), run poll.
        return axum::Json(json!({"status": "completed", "id": "conformance", "data": []}))
            .into_response();
    }
    if path == "v1/run" || path.starts_with("v1/runs/") {
        // monid run/poll: a run object (`runId` + `status`).
        return axum::Json(json!({
            "runId": "conformance",
            "status": "COMPLETED",
            "output": {}
        }))
        .into_response();
    }
    if path == "v1/models" {
        // fal model listing (only reached by a keyed sync; the kit's sync is keyless).
        return axum::Json(json!({
            "models": [{
                "endpoint_id": "kit/model",
                "metadata": {
                    "display_name": "Kit Model",
                    "description": "Conformance stub endpoint",
                    "model_url": "https://stub.invalid/kit/model"
                }
            }],
            "has_more": false
        }))
        .into_response();
    }
    if path == "api/models" {
        // fal.ai pricing prose pages.
        return axum::Json(json!({"items": [], "pages": 1, "page": 1, "size": 40, "total": 0}))
            .into_response();
    }
    if path == "api/openapi/queue/openapi.json" {
        // fal OpenAPI schema helper (`fal_schema`).
        return axum::Json(
            json!({"openapi": "3.1.0", "info": {"title": "conformance"}, "paths": {}}),
        )
        .into_response();
    }
    if path.starts_with("v1/") || path.starts_with("public/v1/") {
        // monid simple reads (`/v1/discover/endpoints`, `/v1/wallet/balance`, ...).
        return axum::Json(json!({})).into_response();
    }
    if path == "search" {
        // exa search: results + costDollars (reported as measures.usd).
        return axum::Json(json!({
            "requestId": "conformance",
            "results": [{
                "title": "Conformance",
                "url": "https://stub.invalid/conformance",
                "id": "https://stub.invalid/conformance",
                "publishedDate": "2026-01-01T00:00:00.000Z"
            }],
            "costDollars": {"total": 0.007}
        }))
        .into_response();
    }
    if path == "answer" {
        return axum::Json(json!({
            "requestId": "conformance",
            "answer": "conformance",
            "citations": [{"title": "Conformance", "url": "https://stub.invalid/conformance"}],
            "costDollars": {"total": 0.005}
        }))
        .into_response();
    }
    if path == "contents" {
        return axum::Json(json!({
            "requestId": "conformance",
            "results": [{
                "title": "Conformance",
                "url": "https://stub.invalid/conformance",
                "text": "conformance"
            }],
            "statuses": [{"id": "https://stub.invalid/conformance", "status": "success"}],
            "costDollars": {"total": 0.001}
        }))
        .into_response();
    }
    if path == "findSimilar" {
        return axum::Json(json!({
            "requestId": "conformance",
            "results": [{"title": "Conformance", "url": "https://stub.invalid/conformance"}],
            "costDollars": {"total": 0.004}
        }))
        .into_response();
    }
    if path == "agent/runs" || path.starts_with("agent/runs/") {
        // exa agent: a terminal run object.
        return axum::Json(json!({
            "id": "agent_run_conformance",
            "object": "agent_run",
            "status": "completed",
            "stopReason": "schema_satisfied",
            "createdAt": "2026-01-01T00:00:00Z",
            "completedAt": "2026-01-01T00:00:01Z",
            "request": {"query": "conformance"},
            "error": null,
            "output": {"text": "conformance", "structured": null, "grounding": []},
            "usage": {"agentComputeUnits": 0, "searches": 1, "emails": 0, "phoneNumbers": 0},
            "costDollars": {
                "total": 0.012,
                "agentCompute": 0,
                "search": 0.012,
                "emails": 0,
                "phoneNumbers": 0
            }
        }))
        .into_response();
    }
    if let Some(rest) = path.strip_prefix("videos/") {
        // openrouter video lookup (`or_video_get`) and media video poll.
        if rest.ends_with("/content") {
            return (
                [(CONTENT_TYPE, "video/mp4")],
                b"\x00\x00\x00\x18ftypmp42".to_vec(),
            )
                .into_response();
        }
        return axum::Json(json!({
            "id": "conformance",
            "status": "completed",
            "unsigned_urls": [format!("{base}/videos/conformance/content")],
            "usage": {"cost": 0}
        }))
        .into_response();
    }
    if path.starts_with("v2/video/generations") || path.starts_with("v2/generate/audio") {
        // aimlapi video/audio jobs: a terminal job object.
        return axum::Json(json!({
            "id": "conformance",
            "status": "completed",
            "data": [],
            "meta": {"usage": {"usd_spent": 0.0008}}
        }))
        .into_response();
    }
    if path.starts_with("v2/") {
        // hirebase: estimate carries `cost`; list endpoints default to empty arrays.
        let body = if path == "v2/jobs/estimate" {
            json!({"cost": 0})
        } else {
            json!({"jobs": [], "companies": [], "data": []})
        };
        return axum::Json(body).into_response();
    }
    if path == "_fal/result" || path.contains("/requests/") && !path.ends_with("/status") {
        return axum::Json(fal_output_stub()).into_response();
    }
    if path == "_fal/status"
        || path.contains("/requests/") && path.ends_with("/status")
        || method == Method::POST && path.contains('/')
    {
        // fal queue submit (`POST {base}/{owner}/{app}...`) and poll: completed immediately.
        return axum::Json(fal_queue_completed(&base)).into_response();
    }
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({
            "error": {"code": "not_found", "message": format!("stub has no route for {path:?}")}
        })),
    )
        .into_response()
}

fn wants_stream(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get("stream").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// OpenAI-style SSE stream for network chat plugins (openrouter, aimlapi): one content
/// delta, a final chunk with `finish_reason` and usage, then `[DONE]`.
fn openai_chat_stream_stub() -> String {
    [
        r#"data: {"id":"conformance","object":"chat.completion.chunk","created":0,"model":"conformance","choices":[{"index":0,"delta":{"role":"assistant","content":"conformance"},"finish_reason":null}]}"#,
        r#"data: {"id":"conformance","object":"chat.completion.chunk","created":0,"model":"conformance","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#,
        "data: [DONE]",
    ]
    .join("\n\n")
        + "\n\n"
}

fn fal_queue_completed(base: &str) -> Value {
    json!({
        "request_id": "conformance",
        "status": "COMPLETED",
        "status_url": format!("{base}/_fal/status"),
        "response_url": format!("{base}/_fal/result"),
    })
}

fn fal_output_stub() -> Value {
    json!({"images": [{"url": "https://stub.invalid/conformance.png"}]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_budgets_are_the_contract_defaults() {
        let budgets = Budgets::default();
        assert_eq!(budgets.describe_ms, DESCRIBE_MS);
        assert_eq!(budgets.install_ms, INSTALL_MS);
        assert_eq!(budgets.first_event_ms, FIRST_EVENT_MS);
    }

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

    #[test]
    fn runtime_hosts_adds_the_stub_host_once() {
        assert_eq!(
            runtime_hosts(&json!({"hosts": ["api.hirebase.org"]})),
            vec!["api.hirebase.org".to_string(), "127.0.0.1".to_string()]
        );
        assert_eq!(
            runtime_hosts(&json!({"hosts": ["127.0.0.1"]})),
            vec!["127.0.0.1".to_string()]
        );
        assert_eq!(runtime_hosts(&json!({})), vec!["127.0.0.1".to_string()]);
    }

    #[test]
    fn first_opaque_entry_prefers_tool_then_media_with_its_surface() {
        let descriptor = json!({
            "entries": [
                {"kind": "media", "manifest": {"name": "image_generate"}},
                {"kind": "tool", "manifest": {"name": "tools_search"}}
            ]
        });
        let (name, _, surface) = first_opaque_entry(&descriptor).expect("entry");
        assert_eq!(name, "tools_search");
        assert_eq!(surface, Surface::Tool);

        let descriptor = json!({
            "entries": [{"kind": "media", "manifest": {"name": "image_generate"}}]
        });
        let (name, _, surface) = first_opaque_entry(&descriptor).expect("entry");
        assert_eq!(name, "image_generate");
        assert_eq!(surface, Surface::Media);

        assert!(first_opaque_entry(&json!({"entries": []})).is_none());
    }
}
