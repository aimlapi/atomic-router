//! `rmcp` `ServerHandler`: tools/list + tools/call (catalog entries, `search_tool`, the 29
//! admin tools), skills/resources, instructions (data-shapes §6/§7, D41, D47, D63, D64,
//! D66, D70, D90, D99, D104, D105, D247).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_catalog::refresh::lazy_refresh;
use atomic_router_catalog::{ToolEntry, ToolResolution};
use atomic_router_provider_host::{CallOutcome, HostInvocation};
use atomic_router_shared::budget::{BudgetPeriod, window_start_ms};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::is_zero_price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, EntryKind, RequestKind, RequestStatus, Surface, WireFormat,
};
use atomic_router_telemetry::{AttemptDraft, RequestDraft, Usage};
use rmcp::ErrorData as McpError;
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetSkillRequestParams,
    GetSkillResult, Implementation, ListResourcesResult, ListSkillsResult, ListToolsResult,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::tools::{
    ToolsPageError, call_tracker, content_blocks, host_error, list_tools_page, opaque_request,
    protocol_failure, search_results_json, search_tool_args, tool_by_name, total_timeout,
};
use crate::{McpRequestId, McpState, skills};

/// Static server instructions (D47): the router's skills come first, then `search_tool`.
pub const INSTRUCTIONS: &str = "\
atomic-router is a local router for LLM, tool, media and realtime providers. \
The router bundles four skills: `atomic-router` (endpoints, models, search_tool and the admin \
tools), `atomic-router-plugins` (install, catalogs, sync, dependencies), \
`atomic-router-security` (caveats, secrets, what leaves the machine) and `add-a-plugin` \
(build and install a provider module), and installed plugins may declare their own (listed \
by `skills/list` under `skill://<owner>/<skill>/SKILL.md`; the short \
`skill://<skill>/SKILL.md` also resolves when one owner has it). Read the relevant skills \
with `skills/get` and `resources/read` before using the router. Use `search_tool` to find \
catalog tools and media entries, then `tools/call` with the registered name (or the \
declared short name when it is unambiguous). Call `admin_update_info` to check for a newer \
router release. If a tool result includes `update.available=true`, offer the user to apply \
it from the Admin UI (or `admin_update_apply`). Call `admin_plugins_updates` to list newer \
contract-compatible plugin versions; `admin_plugins_update` / `admin_plugins_update_all` \
installs them (Admin UI Plugins page has the buttons).";

/// The MCP server handler: one cheap cloneable handle over the shared state.
#[derive(Clone)]
pub struct McpServer {
    state: Arc<McpState>,
}

impl McpServer {
    pub fn new(state: Arc<McpState>) -> Self {
        Self { state }
    }
}

fn internal(error: impl std::fmt::Display) -> McpError {
    McpError::internal_error(format!("router error: {error}"), None)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// The request id allocated for this `tools/call` response (`X-Request-Id`, D68, D105).
fn request_id(context: &RequestContext<RoleServer>) -> String {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<McpRequestId>())
        .map(|id| id.0.clone())
        .unwrap_or_else(|| Uuid::now_v7().to_string())
}

enum EntryOutcome {
    Done {
        content: Vec<ContentBlock>,
        is_error: bool,
        usage: Option<Usage>,
        media_output: Option<Value>,
    },
    Failed {
        error: RouterError,
        status: AttemptStatus,
        http_status: Option<i64>,
        usage: Option<Usage>,
    },
}

impl McpServer {
    /// True when `admin_settings_list reveal=true` may return plaintext secrets over MCP
    /// (D135): `[mcp] reveal_secrets = true`, or the request carries the admin bearer token.
    fn mcp_reveal_allowed(&self, context: &RequestContext<RoleServer>) -> bool {
        if self.state.config.reveal_secrets {
            return true;
        }
        context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.headers.get(axum::http::header::AUTHORIZATION))
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| self.state.control.admin_token_matches(token))
    }

    async fn call_search_tool(&self, args: &Value) -> Result<CallToolResult, McpError> {
        let (query, limit) =
            search_tool_args(args).map_err(|message| McpError::invalid_params(message, None))?;
        let rows = self
            .state
            .catalog
            .search_tool(&query, limit)
            .map_err(internal)?;
        let mut value = search_results_json(&rows);
        if let Some(update) = self.state.control.update_field() {
            value["update"] = update;
        }
        if rows.is_empty() {
            value["hint"] = json!(format!(
                "no catalog tool matched {query:?}; try fewer or broader words (for example \"image\" or \"search\"), or call tools/list"
            ));
        }
        let text = value.to_string();
        Ok(self.apply_update_meta(CallToolResult::success(vec![ContentBlock::text(text)])))
    }

    /// Adds `_meta["io.atomic-router/update"]` (D247) to a successful `tools/call` result
    /// when a newer/staged update is known; error results never carry it.
    fn apply_update_meta(&self, mut result: CallToolResult) -> CallToolResult {
        if result.is_error == Some(true) {
            return result;
        }
        if let Some(update) = self.state.control.update_meta() {
            let mut meta = result.meta.take().map(|meta| meta.0).unwrap_or_default();
            meta.insert("io.atomic-router/update".to_string(), update);
            result.meta = Some(rmcp::model::MetaObject(meta));
        }
        result
    }

    async fn call_entry(
        &self,
        entry: ToolEntry,
        args: Value,
        request_id: String,
        total_deadline: Option<tokio::time::Instant>,
    ) -> Result<CallToolResult, McpError> {
        let started_at = now_ms();
        let started = Instant::now();
        let tracker = call_tracker(&request_id, total_deadline);
        let attempt_index = tracker.next_attempt_index();
        let deadline_key = match entry.kind {
            EntryKind::Tool => "tool_run_ms",
            EntryKind::Media => "media_ms",
        };
        let config_ms = match entry.kind {
            EntryKind::Tool => self.state.config.tool_run_ms,
            EntryKind::Media => self.state.config.media_ms,
        };
        // D248: a per-entry `timeout_ms` override wins (`0` = no deadline, positive
        // clamped to 30 days); absent falls back to the surface key (`0` = no deadline).
        let deadline_ms = match entry.timeout_ms {
            Some(0) => None,
            Some(value) => {
                Some((value.max(0) as u64).min(atomic_router_shared::validate::MAX_TIMEOUT_MS))
            }
            None => (config_ms > 0).then_some(config_ms),
        };
        let attempt_kind = match entry.kind {
            EntryKind::Tool => AttemptKind::Tool,
            EntryKind::Media => AttemptKind::Media,
        };
        let outcome = self
            .invoke_entry(
                &entry,
                args,
                deadline_key,
                deadline_ms.map(Duration::from_millis),
                total_deadline,
                &tracker,
            )
            .await;
        let (content, is_error, status, http_status, error, usage, media_output) = match outcome {
            EntryOutcome::Done {
                content,
                is_error,
                usage,
                media_output,
            } => (
                content,
                is_error,
                AttemptStatus::Ok,
                None,
                None,
                usage,
                media_output,
            ),
            EntryOutcome::Failed {
                error,
                status,
                http_status,
                usage,
            } => (
                vec![ContentBlock::text(error.mcp_tool_error_text())],
                true,
                status,
                http_status,
                Some(error),
                usage,
                None,
            ),
        };
        let attempt = AttemptDraft {
            attempt_index,
            kind: attempt_kind,
            plugin_id: Some(entry.plugin_id.clone()),
            provider_model: None,
            entry: Some(entry.local_name.clone()),
            status,
            http_status,
            latency_ms: started.elapsed().as_millis() as i64,
            usage: usage.clone(),
            price: Some(entry.price.clone()),
            error_code: error.as_ref().map(|error| error.code.clone()),
            error_message: error.as_ref().map(|error| error.message.clone()),
            started_at,
        };
        let mut attempts = vec![attempt];
        attempts.extend(tracker.take_nested());
        let draft = RequestDraft {
            id: request_id,
            started_at,
            finished_at: now_ms(),
            kind: RequestKind::McpTool,
            wire_format: WireFormat::Mcp,
            model: None,
            status: if error.is_some() {
                RequestStatus::Error
            } else {
                RequestStatus::Ok
            },
            http_status: None,
            error_code: error.as_ref().map(|error| error.code.clone()),
            error_message: error.as_ref().map(|error| error.message.clone()),
            tool_rounds: 0,
            prompt_breakdown: None,
            media_output,
            attempts,
        };
        self.state.telemetry.record(&draft);
        if is_error {
            Ok(CallToolResult::error(content))
        } else {
            Ok(self.apply_update_meta(CallToolResult::success(content)))
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn invoke_entry(
        &self,
        entry: &ToolEntry,
        args: Value,
        deadline_key: &'static str,
        deadline: Option<Duration>,
        total_deadline: Option<tokio::time::Instant>,
        tracker: &atomic_router_telemetry::CallTracker,
    ) -> EntryOutcome {
        let slug = naming::slug(&entry.plugin_key);
        let module_path = self
            .state
            .managed_dir
            .join("plugins")
            .join(&slug)
            .join("module.wasm");
        let wasm = match self
            .state
            .host
            .load_module_async(&entry.plugin_key, &module_path)
            .await
        {
            Ok(wasm) => wasm,
            Err(error) => {
                let (error, status, http_status) = protocol_failure(error);
                return EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                };
            }
        };
        let hosts = match self.state.catalog.plugin_hosts(&entry.plugin_key) {
            Ok(hosts) => hosts.unwrap_or_default(),
            Err(error) => {
                let (error, status, http_status) = protocol_failure(error.message);
                return EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                };
            }
        };
        let payload = match serde_json::to_vec(&opaque_request(args)) {
            Ok(payload) => payload,
            Err(error) => {
                let (error, status, http_status) =
                    protocol_failure(format!("serialize opaque request: {error}"));
                return EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                };
            }
        };
        let data_dir = atomic_router_provider_host::data_dir(&self.state.managed_dir, &slug);
        let invocation = HostInvocation {
            surface: Surface::from(entry.kind),
            model: None,
            entry: Some(entry.local_name.clone()),
            payload,
            context: tracker.context.clone(),
        };
        let invoke = self.state.host.invoke_with_deadline(
            &entry.plugin_key,
            &wasm.bytes,
            &data_dir,
            &hosts,
            &invocation,
            deadline,
        );
        let outcome = match total_deadline {
            Some(at) => tokio::time::timeout_at(at, invoke).await.ok(),
            None => Some(invoke.await),
        };
        match outcome {
            None => {
                let (error, status, http_status) = total_timeout();
                EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                }
            }
            Some(Err(error)) => {
                let (error, status, http_status) =
                    host_error(&entry.plugin_id, error, deadline_key);
                EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                }
            }
            Some(Ok(CallOutcome::Complete(bytes))) => {
                let response = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .filter(|value| {
                        value.get("schema").and_then(Value::as_str)
                            == Some("atomic-router.opaque.response/v1")
                    });
                let Some(response) = response else {
                    let (error, status, http_status) =
                        protocol_failure("invalid opaque response envelope");
                    return EntryOutcome::Failed {
                        error,
                        status,
                        http_status,
                        usage: None,
                    };
                };
                let blocks = response
                    .get("content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let content = content_blocks(&blocks);
                let is_error = response
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let usage = Usage::from_json(response.get("usage").unwrap_or(&Value::Null));
                let media_output = if entry.kind == EntryKind::Media {
                    atomic_router_shared::media::media_output_json(&blocks)
                } else {
                    None
                };
                EntryOutcome::Done {
                    content,
                    is_error,
                    usage: Some(usage),
                    media_output,
                }
            }
            Some(Ok(CallOutcome::Stream(_))) | Some(Ok(CallOutcome::Session(_))) => {
                let (error, status, http_status) =
                    protocol_failure("tool invoke returned a non-complete result");
                EntryOutcome::Failed {
                    error,
                    status,
                    http_status,
                    usage: None,
                }
            }
        }
    }
}

fn closest_names(query: &str, names: &[String]) -> Vec<String> {
    fn distance(left: &str, right: &str) -> usize {
        let left: Vec<char> = left.chars().collect();
        let right: Vec<char> = right.chars().collect();
        let mut previous: Vec<usize> = (0..=right.len()).collect();
        let mut current = vec![0usize; right.len() + 1];
        for (i, lc) in left.iter().enumerate() {
            current[0] = i + 1;
            for (j, rc) in right.iter().enumerate() {
                let cost = usize::from(lc != rc);
                current[j + 1] = (previous[j] + cost)
                    .min(previous[j + 1] + 1)
                    .min(current[j] + 1);
            }
            std::mem::swap(&mut previous, &mut current);
        }
        previous[right.len()]
    }
    let threshold = (query.chars().count() / 3).max(2);
    let mut scored: Vec<(usize, &str)> = names
        .iter()
        .map(|name| (distance(query, name), name.as_str()))
        .filter(|(distance, _)| *distance <= threshold)
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    scored
        .into_iter()
        .take(5)
        .map(|(_, name)| name.to_string())
        .collect()
}

fn unknown_tool_error(name: &str, suggestions: Vec<String>) -> McpError {
    let message = if suggestions.is_empty() {
        format!("unknown tool: {name}; call search_tool or tools/list to see available tools")
    } else {
        format!(
            "unknown tool: {name}; did you mean: {}?",
            suggestions.join(", ")
        )
    };
    McpError::invalid_params(
        message,
        (!suggestions.is_empty()).then(|| json!({ "candidates": suggestions })),
    )
}

fn ambiguous_tool_error(name: &str, candidates: Vec<String>, example: String) -> McpError {
    McpError::invalid_params(
        format!(
            "ambiguous tool `{name}`: matches {}; use a provider-qualified name such as `{example}` or one of the registered names",
            candidates.join(", ")
        ),
        Some(json!({ "candidates": candidates, "example": example })),
    )
}

fn unknown_skill_error(uri: &str, suggestions: Vec<String>) -> McpError {
    let message = if suggestions.is_empty() {
        format!("unknown skill {uri}; call skills/list to see available skills")
    } else {
        format!(
            "unknown skill {uri}; did you mean: {}?",
            suggestions.join(", ")
        )
    };
    McpError::invalid_params(
        message,
        (!suggestions.is_empty()).then(|| json!({ "candidates": suggestions })),
    )
}

fn ambiguous_skill_error(uri: &str, candidates: Vec<String>) -> McpError {
    McpError::invalid_params(
        format!(
            "ambiguous skill {uri}: matches {}; use the full skill://<owner>/<skill>/SKILL.md URI",
            candidates.join(", ")
        ),
        Some(json!({ "candidates": candidates })),
    )
}

fn resource_not_found_error(uri: &str, suggestions: Vec<String>) -> McpError {
    let message = if suggestions.is_empty() {
        format!("resource not found: {uri}")
    } else {
        format!(
            "resource not found: {uri}; did you mean: {}?",
            suggestions.join(", ")
        )
    };
    McpError::resource_not_found(
        message,
        (!suggestions.is_empty()).then(|| json!({ "candidates": suggestions })),
    )
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_skills()
            .build();
        if let Some(tools) = capabilities.tools.as_mut() {
            tools.list_changed = Some(false);
        }
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new(
                "atomic-router",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let cursor = request.and_then(|request| request.cursor);
        let (page, next) = list_tools_page(&self.state.catalog, cursor.as_deref()).map_err(
            |error| match error {
                ToolsPageError::InvalidCursor => McpError::invalid_params("invalid cursor", None),
                ToolsPageError::Store(error) => internal(error),
            },
        )?;
        let mut result = ListToolsResult::with_all_items(page);
        result.next_cursor = next;
        Ok(result)
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tool_by_name(&self.state.catalog, name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        let mut args = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        let request_id = request_id(&context);

        // D135: over MCP, `admin_settings_list reveal=true` returns plaintext secrets only
        // when `[mcp] reveal_secrets = true` or the request carries the admin bearer token;
        // otherwise reveal is masked exactly like `reveal=false` (shape stays type-stable).
        if name == "admin_settings_list"
            && args.get("reveal").and_then(Value::as_bool) == Some(true)
            && !self.mcp_reveal_allowed(&context)
            && let Some(map) = args.as_object_mut()
        {
            map.insert("reveal".to_string(), json!(false));
        }

        if let Some(result) = self.state.control.call_admin_op(&name, args.clone()).await {
            let result = match result {
                Ok(value) => {
                    self.apply_update_meta(CallToolResult::success(vec![ContentBlock::text(
                        value.to_string(),
                    )]))
                }
                Err(error) => {
                    CallToolResult::error(vec![ContentBlock::text(error.mcp_tool_error_text())])
                }
            };
            return Ok(result.into());
        }
        if name.starts_with("admin_") {
            let names: Vec<String> = crate::tools::admin_tool_definitions()
                .into_iter()
                .map(|tool| tool.name.to_string())
                .collect();
            return Err(unknown_tool_error(&name, closest_names(&name, &names)));
        }
        if name == crate::tools::SEARCH_TOOL_NAME {
            return Ok(self.call_search_tool(&args).await?.into());
        }

        let total_deadline = self
            .state
            .config
            .total_ms
            .filter(|ms| *ms > 0)
            .map(|ms| tokio::time::Instant::now() + Duration::from_millis(ms));
        let entry = match self.state.catalog.resolve_tool(&name).map_err(internal)? {
            ToolResolution::Found(entry) => entry,
            ToolResolution::Ambiguous {
                candidates,
                example,
            } => {
                return Err(ambiguous_tool_error(&name, candidates, example));
            }
            ToolResolution::NotFound(_) => {
                let refresh = lazy_refresh(
                    self.state.catalog.db(),
                    &self.state.host,
                    &self.state.managed_dir,
                    self.state.config.refresh_min_interval_ms,
                    now_ms(),
                );
                let refreshed = match total_deadline {
                    Some(at) => tokio::time::timeout_at(at, refresh).await.ok(),
                    None => Some(refresh.await),
                };
                match refreshed {
                    None => {
                        let (error, _, _) = total_timeout();
                        return Ok(CallToolResult::error(vec![ContentBlock::text(
                            error.mcp_tool_error_text(),
                        )])
                        .into());
                    }
                    Some(Err(error)) => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(
                            error.mcp_tool_error_text(),
                        )])
                        .into());
                    }
                    Some(Ok(_)) => {}
                }
                match self.state.catalog.resolve_tool(&name).map_err(internal)? {
                    ToolResolution::Found(entry) => entry,
                    ToolResolution::Ambiguous {
                        candidates,
                        example,
                    } => {
                        return Err(ambiguous_tool_error(&name, candidates, example));
                    }
                    ToolResolution::NotFound(suggestions) => {
                        return Err(unknown_tool_error(&name, suggestions));
                    }
                }
            }
        };
        // S-01: `[limits] budget_usd` / `budget_period` applies to catalog `tools/call`
        // entries too (parity with the data-plane cap, D141): reject before invoking when
        // period spend (persisted + pending telemetry) has reached the cap. Zero-price
        // entries (no positive matched rate rule) bypass the cap and always run (D245).
        let priced = !is_zero_price(&entry.price);
        if priced && self.state.config.budget_usd > 0.0 {
            let period = self
                .state
                .config
                .budget_period
                .parse::<BudgetPeriod>()
                .unwrap_or(BudgetPeriod::Month);
            let since = window_start_ms(period, now_ms());
            let persisted = self
                .state
                .catalog
                .db()
                .spent_since(since)
                .map_err(internal)?;
            let spent = persisted + self.state.telemetry.pending_cost_usd();
            if spent >= self.state.config.budget_usd {
                let remaining = (self.state.config.budget_usd - spent).max(0.0);
                let error = RouterError::new(
                    ErrorKind::BudgetExceeded,
                    format!(
                        "spend budget exceeded: ${spent:.6} spent of ${:.6} for period {} (remaining ${remaining:.6})",
                        self.state.config.budget_usd,
                        period.as_str()
                    ),
                )
                .with_details(json!({
                    "limit": "budget_usd",
                    "budget_usd": self.state.config.budget_usd,
                    "spent_usd": spent,
                    "remaining_usd": remaining,
                    "period": period.as_str(),
                }));
                let now = now_ms();
                let draft = RequestDraft {
                    id: request_id,
                    started_at: now,
                    finished_at: now,
                    kind: RequestKind::McpTool,
                    wire_format: WireFormat::Mcp,
                    model: None,
                    status: RequestStatus::Error,
                    http_status: None,
                    error_code: Some(error.code.clone()),
                    error_message: Some(error.message.clone()),
                    tool_rounds: 0,
                    prompt_breakdown: None,
                    media_output: None,
                    attempts: Vec::new(),
                };
                self.state.telemetry.record(&draft);
                return Ok(CallToolResult::error(vec![ContentBlock::text(
                    error.mcp_tool_error_text(),
                )])
                .into());
            }
        }
        Ok(self
            .call_entry(entry, args, request_id, total_deadline)
            .await?
            .into())
    }

    async fn list_skills(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListSkillsResult, McpError> {
        skills::list_skills(&self.state).map_err(internal)
    }

    async fn get_skill(
        &self,
        request: GetSkillRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetSkillResult, McpError> {
        match skills::get_skill(&self.state, &request.uri).map_err(internal)? {
            skills::SkillGet::Found(result) => Ok(*result),
            skills::SkillGet::Ambiguous(candidates) => {
                Err(ambiguous_skill_error(&request.uri, candidates))
            }
            skills::SkillGet::NotFound(suggestions) => {
                Err(unknown_skill_error(&request.uri, suggestions))
            }
        }
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        skills::list_resources(&self.state).map_err(internal)
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        match skills::read_resource(&self.state, &request.uri).map_err(internal)? {
            skills::ResourceRead::Found(result) => Ok((*result).into()),
            skills::ResourceRead::Ambiguous(candidates) => {
                Err(ambiguous_skill_error(&request.uri, candidates))
            }
            skills::ResourceRead::NotFound(suggestions) => {
                Err(resource_not_found_error(&request.uri, suggestions))
            }
        }
    }
}
