//! MCP tool definitions, `tools/list` pagination, opaque content/error mapping and the
//! `search_tool` argument handling (data-shapes §6/§7, D30, D63, D64, D66, D70, D90, D104,
//! D105).

use std::sync::Arc;

use atomic_router_catalog::Catalog;
use atomic_router_control::Control;
use atomic_router_provider_host::HostError;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::AttemptStatus;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rmcp::model::{ContentBlock, EmbeddedResource, ResourceContents, Tool};
use serde_json::{Value, json};

use atomic_router_telemetry::CallTracker;

/// Per-request call attribution for one `tools/call` (D148): request id, shared attempt
/// counter and nested `call-plugin` attempt buffer. `outer_deadline` is `None` when
/// `[timeouts] total_ms = 0` (no total deadline, D248).
pub fn call_tracker(request_id: &str, outer_deadline: Option<tokio::time::Instant>) -> CallTracker {
    let buffer = Arc::new(atomic_router_telemetry::AttemptBuffer::new());
    let mut context = atomic_router_provider_host::CallContext::new(request_id, outer_deadline);
    context.telemetry_sink = Some(buffer.clone());
    CallTracker { context, buffer }
}

/// The FTS5 search tool's MCP name (router-owned, D70, D86).
pub const SEARCH_TOOL_NAME: &str = "search_tool";
/// `tools/list` page size (data-shapes §7).
pub const PAGE_SIZE: usize = 100;

/// `search_tool`'s manifest: `{query: string, limit?: 1..50}`.
pub fn search_tool_definition() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "description": "Full-text query over catalog tool names, descriptions, tags and schemas" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 },
        },
        "required": ["query"],
    });
    let mut tool = Tool::default();
    tool.name = SEARCH_TOOL_NAME.to_string().into();
    tool.description = Some(
        "Searches the router's catalog tools and media entries (SQLite FTS5 bm25); returns \
         {\"results\":[{\"name\",\"description\",\"plugin_id\",\"score\",\"price\",\"sort_price\"}]}"
            .to_string()
            .into(),
    );
    tool.input_schema = Arc::new(schema.as_object().cloned().unwrap_or_default());
    tool
}

/// The 40 `admin_*` tools generated from the annotated admin functions (D63, D93, D190, D247, D251).
pub fn admin_tool_definitions() -> Vec<Tool> {
    Control::admin_ops()
        .into_iter()
        .map(|meta| {
            let schema = (meta.schema)();
            let object = schema.as_object().cloned().unwrap_or_default();
            let mut tool = Tool::default();
            tool.name = meta.mcp.into();
            tool.description = Some(meta.description.into());
            tool.input_schema = Arc::new(object);
            tool
        })
        .collect()
}

/// One catalog entry's MCP tool definition: its manifest description and `inputSchema`.
pub fn catalog_tool_definition(mcp_name: &str, description: &str, input_schema: &Value) -> Tool {
    let mut tool = Tool::default();
    tool.name = mcp_name.to_string().into();
    tool.description = Some(description.to_string().into());
    tool.input_schema = Arc::new(input_schema.as_object().cloned().unwrap_or_default());
    tool
}

/// Every MCP tool in `tools/list` order (data-shapes §7, D204): `search_tool` first, then
/// the 40 admin tools sorted by name, then the catalog entries sorted by `mcp_name`.
pub fn all_tools(catalog: &Catalog) -> Result<Vec<Tool>, RouterError> {
    let mut tools: Vec<Tool> = vec![search_tool_definition()];
    let mut admin = admin_tool_definitions();
    admin.sort_by(|a, b| a.name.cmp(&b.name));
    tools.extend(admin);
    tools.extend(catalog.tools_for_merge()?.into_iter().map(|entry| {
        catalog_tool_definition(&entry.mcp_name, &entry.description, &entry.input_schema)
    }));
    Ok(tools)
}

fn encode_cursor(name: &str) -> String {
    URL_SAFE_NO_PAD.encode(name.as_bytes())
}

fn decode_cursor(cursor: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(cursor).ok()?;
    String::from_utf8(bytes).ok()
}

/// A malformed `tools/list` cursor (mapped to JSON-RPC `-32602`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCursor;

impl std::fmt::Display for InvalidCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid cursor")
    }
}

impl std::error::Error for InvalidCursor {}

/// One page of tools in the order given (D204: `search_tool`, admin tools, catalog):
/// filtered to the items after the tool named by `cursor`, at most [`PAGE_SIZE`] items,
/// plus the opaque cursor of the next page (D105).
pub fn paginate_tools(
    tools: Vec<Tool>,
    cursor: Option<&str>,
) -> Result<(Vec<Tool>, Option<String>), InvalidCursor> {
    let start = match cursor {
        Some(cursor) => {
            let after = decode_cursor(cursor).ok_or(InvalidCursor)?;
            match tools.iter().position(|tool| tool.name.as_ref() == after) {
                Some(position) => position + 1,
                None => return Ok((Vec::new(), None)),
            }
        }
        None => 0,
    };
    let mut page: Vec<Tool> = tools.into_iter().skip(start).collect();
    let has_more = page.len() > PAGE_SIZE;
    page.truncate(PAGE_SIZE);
    let next = if has_more {
        page.last().map(|tool| encode_cursor(tool.name.as_ref()))
    } else {
        None
    };
    Ok((page, next))
}

/// Error from [`list_tools_page`]: an invalid cursor (`-32602`) or a store failure.
#[derive(Debug)]
pub enum ToolsPageError {
    InvalidCursor,
    Store(RouterError),
}

/// One page of `tools/list` (H-2): `search_tool`, the sorted admin tools, then a SQL
/// keyset page of catalog entries ordered by `mcp_name` (`list_entries_page_after`).
/// Only the page's entry rows are loaded (schema JSON parsed for <= `PAGE_SIZE` entries).
pub fn list_tools_page(
    catalog: &Catalog,
    cursor: Option<&str>,
) -> Result<(Vec<Tool>, Option<String>), ToolsPageError> {
    let mut prefix: Vec<Tool> = vec![search_tool_definition()];
    let mut admin = admin_tool_definitions();
    admin.sort_by(|a, b| a.name.cmp(&b.name));
    prefix.extend(admin);
    let (start_in_prefix, catalog_after) = match cursor {
        None => (0, None),
        Some(cursor) => {
            let after = decode_cursor(cursor).ok_or(ToolsPageError::InvalidCursor)?;
            match prefix.iter().position(|tool| tool.name.as_ref() == after) {
                Some(position) => (position + 1, None),
                None => {
                    let exists = catalog
                        .db()
                        .entry_mcp_name_exists(&after)
                        .map_err(|error| {
                            ToolsPageError::Store(RouterError::new(
                                ErrorKind::Internal,
                                format!("catalog: {error}"),
                            ))
                        })?;
                    if exists {
                        (prefix.len(), Some(after))
                    } else {
                        return Ok((Vec::new(), None));
                    }
                }
            }
        }
    };
    let mut tools: Vec<Tool> = prefix.into_iter().skip(start_in_prefix).collect();
    let remaining = PAGE_SIZE.saturating_sub(tools.len()) + 1;
    let rows = catalog
        .db()
        .list_entries_page_after(catalog_after.as_deref(), remaining)
        .map_err(|error| {
            ToolsPageError::Store(RouterError::new(
                ErrorKind::Internal,
                format!("catalog: {error}"),
            ))
        })?;
    tools.extend(rows.iter().map(|entry| {
        catalog_tool_definition(&entry.mcp_name, &entry.description, &entry.input_schema)
    }));
    let has_more = tools.len() > PAGE_SIZE;
    tools.truncate(PAGE_SIZE);
    let next = if has_more {
        tools.last().map(|tool| encode_cursor(tool.name.as_ref()))
    } else {
        None
    };
    Ok((tools, next))
}

/// Looks up one MCP tool definition by name without materializing the whole catalog
/// (H-2): `search_tool`, admin tools, else a single `entries` row by `mcp_name`.
pub fn tool_by_name(catalog: &Catalog, name: &str) -> Option<Tool> {
    if name == SEARCH_TOOL_NAME {
        return Some(search_tool_definition());
    }
    if name.starts_with("admin_") {
        return admin_tool_definitions()
            .into_iter()
            .find(|tool| tool.name.as_ref() == name);
    }
    let entry = catalog.db().get_entry_by_mcp_name(name).ok().flatten()?;
    Some(catalog_tool_definition(
        &entry.mcp_name,
        &entry.description,
        &entry.input_schema,
    ))
}

/// The full `atomic-router.opaque.request/v1` envelope (D90).
pub fn opaque_request(arguments: Value) -> Value {
    json!({
        "schema": "atomic-router.opaque.request/v1",
        "arguments": arguments,
    })
}

/// Maps the opaque response's content blocks to MCP content blocks: standard MCP shapes
/// pass through; the provider-contract flat `{"type":"resource","uri","mimeType","text"}`
/// is lifted into the nested MCP `resource` block; anything else falls back to text.
pub fn content_blocks(blocks: &[Value]) -> Vec<ContentBlock> {
    blocks.iter().map(content_block).collect()
}

fn content_block(block: &Value) -> ContentBlock {
    if block.get("type").and_then(Value::as_str) == Some("resource")
        && block.get("resource").is_none()
        && let Some(uri) = block.get("uri").and_then(Value::as_str)
    {
        let mime_type = block
            .get("mimeType")
            .and_then(Value::as_str)
            .map(str::to_string);
        let contents = if let Some(text) = block.get("text").and_then(Value::as_str) {
            Some(ResourceContents::TextResourceContents {
                uri: uri.to_string(),
                mime_type,
                text: text.to_string(),
                meta: None,
            })
        } else {
            block.get("blob").and_then(Value::as_str).map(|blob| {
                ResourceContents::BlobResourceContents {
                    uri: uri.to_string(),
                    mime_type,
                    blob: blob.to_string(),
                    meta: None,
                }
            })
        };
        if let Some(contents) = contents {
            return ContentBlock::Resource(EmbeddedResource::new(contents));
        }
    }
    serde_json::from_value::<ContentBlock>(block.clone())
        .unwrap_or_else(|_| ContentBlock::text(block.to_string()))
}

/// Maps one host invocation failure to the router error and attempt status for an opaque
/// `tools/call` (same classification as the ingress tool loop, D81, D109).
pub fn host_error(
    plugin_id: &str,
    error: HostError,
    deadline_key: &'static str,
) -> (RouterError, AttemptStatus, Option<i64>) {
    match error {
        HostError::Timeout => (
            RouterError::new(
                ErrorKind::Timeout,
                format!("timed out (deadline: {deadline_key})"),
            )
            .with_details(json!({ "deadline": deadline_key })),
            AttemptStatus::Timeout,
            None,
        ),
        HostError::Trap(message) => (
            RouterError::new(ErrorKind::WasmTrap, format!("wasm trap: {message}")),
            AttemptStatus::Error,
            None,
        ),
        HostError::Provider {
            status,
            code,
            message,
        } => {
            if status == 400 && code == "missing_setting" {
                let (plugin, setting) = missing_setting_target(plugin_id, &message);
                (
                    RouterError::new(
                        ErrorKind::ConfigurationError,
                        format!(
                            "missing required setting `{setting}` for plugin {plugin}; set it in the admin UI (Plugins) or PUT /api/v1/admin/settings/{}/{} with {{\"value\":\"<your key>\"}}",
                            percent_encode(&plugin),
                            percent_encode(&setting),
                        ),
                    )
                    .with_details(json!({ "plugin_id": plugin, "setting": setting }))
                    .with_hint("set the key on Plugins → the plugin → Settings, or call admin_settings_set")
                    .with_example(format!(
                        "PUT /api/v1/admin/settings/{}/{} with {{\"value\":\"<your key>\"}}",
                        percent_encode(&plugin),
                        percent_encode(&setting),
                    )),
                    AttemptStatus::Error,
                    Some(400),
                )
            } else {
                (
                    RouterError::provider_error(status, code, message)
                        .with_details(json!({ "provider": plugin_id })),
                    AttemptStatus::Error,
                    Some(status as i64),
                )
            }
        }
        HostError::Protocol(message) | HostError::NotComponent(message) => (
            RouterError::new(ErrorKind::ChainExhausted, message),
            AttemptStatus::Error,
            None,
        ),
    }
}

/// The `total_ms` expiry outcome for a `tools/call`.
pub fn total_timeout() -> (RouterError, AttemptStatus, Option<i64>) {
    (
        RouterError::new(ErrorKind::Timeout, "timed out (deadline: total_ms)")
            .with_details(json!({ "deadline": "total_ms" })),
        AttemptStatus::Timeout,
        None,
    )
}

/// The protocol-failure outcome (undecodable or schema-less opaque response).
pub fn protocol_failure(message: impl Into<String>) -> (RouterError, AttemptStatus, Option<i64>) {
    (
        RouterError::new(ErrorKind::ChainExhausted, message),
        AttemptStatus::Error,
        None,
    )
}

/// Parses `search_tool`'s arguments: `query` (required string) and `limit?` (1..50,
/// default 10, clamped); malformed arguments are `-32602` invalid params.
pub fn search_tool_args(args: &Value) -> Result<(String, i64), String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "search_tool requires a string `query` — call search_tool with {\"query\": \"image\", \"limit\": 10}"
                .to_string()
        })?;
    let limit = match args.get("limit") {
        None | Some(Value::Null) => 10,
        Some(value) => value.as_i64().ok_or_else(|| {
            "search_tool `limit` must be an integer — call search_tool with {\"query\": \"image\", \"limit\": 10}"
                .to_string()
        })?,
    };
    Ok((query.to_string(), limit.clamp(1, 50)))
}

/// Percent-encodes one path segment for admin URLs (`[A-Za-z0-9._~-]` unreserved).
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The `search_tool` text result:
/// `{"results":[{"name","description","plugin_id","score","price","sort_price"}]}` where
/// `name` is the registered `mcp_name` (data-shapes §6/§7, D143).
pub fn search_results_json(rows: &[atomic_router_catalog::search::SearchItem]) -> Value {
    json!({
        "results": rows
            .iter()
            .map(|row| json!({
                "name": row.name,
                "description": row.description,
                "plugin_id": row.plugin_id,
                "score": row.score,
                "price": row.price,
                "sort_price": row.sort_price,
            }))
            .collect::<Vec<_>>(),
    })
}

/// Splits a dependency-qualified missing-setting message (`"api_key (dependency <plugin
/// key>)"`, D347) into the plugin that declares the setting and the setting name; an
/// unqualified message keeps the called plugin.
fn missing_setting_target(plugin_id: &str, message: &str) -> (String, String) {
    if let Some((setting, rest)) = message.split_once(" (dependency ")
        && let Some(dependency) = rest.strip_suffix(')')
        && !dependency.is_empty()
    {
        return (dependency.to_string(), setting.to_string());
    }
    (plugin_id.to_string(), message.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn synthetic_tool(index: usize) -> Tool {
        let mut tool = Tool::default();
        tool.name = format!("tool_{index:03}").into();
        tool.description = Some(format!("synthetic {index}").into());
        tool.input_schema = Arc::new(Map::new());
        tool
    }

    #[test]
    fn p4_mcp_pagination_order() {
        // 205 synthetic entries in list order (the caller's order is preserved, D204).
        let tools: Vec<Tool> = (0..205).map(synthetic_tool).collect();

        let (page1, cursor1) = paginate_tools(tools.clone(), None).unwrap();
        assert_eq!(page1.len(), 100);
        assert_eq!(page1.first().unwrap().name, "tool_000");
        assert_eq!(page1.last().unwrap().name, "tool_099");
        let names: Vec<&str> = page1.iter().map(|tool| tool.name.as_ref()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "page sorted by name ascending");
        let cursor1 = cursor1.expect("next cursor");

        let (page2, cursor2) = paginate_tools(tools.clone(), Some(&cursor1)).unwrap();
        assert_eq!(page2.len(), 100);
        assert_eq!(page2.first().unwrap().name, "tool_100");
        assert_eq!(page2.last().unwrap().name, "tool_199");
        let cursor2 = cursor2.expect("next cursor");

        let (page3, cursor3) = paginate_tools(tools.clone(), Some(&cursor2)).unwrap();
        assert_eq!(page3.len(), 5);
        assert_eq!(page3.first().unwrap().name, "tool_200");
        assert_eq!(page3.last().unwrap().name, "tool_204");
        assert!(cursor3.is_none());

        // The same cursor returns the same page (cursor stable).
        let (again, again_cursor) = paginate_tools(tools.clone(), Some(&cursor1)).unwrap();
        let again_names: Vec<&str> = again.iter().map(|tool| tool.name.as_ref()).collect();
        assert_eq!(
            again_names,
            page2.iter().map(|t| t.name.as_ref()).collect::<Vec<_>>()
        );
        assert_eq!(again_cursor, Some(cursor2));
        assert!(paginate_tools(tools.clone(), Some("!!not-base64!!")).is_err());
        // An unknown cursor name yields an empty page; list order is not re-sorted.
        let (empty, none) = paginate_tools(tools, Some(&encode_cursor("nope"))).unwrap();
        assert!(empty.is_empty());
        assert!(none.is_none());
    }

    #[test]
    fn content_blocks_map_flat_and_nested_resources() {
        let mapped = content_blocks(&[
            json!({"type": "text", "text": "hi"}),
            json!({"type": "image", "data": "AA==", "mimeType": "image/png"}),
            json!({"type": "resource", "uri": "file://x", "mimeType": "text/markdown", "text": "body"}),
            json!({"type": "resource", "resource": {"uri": "file://y", "mimeType": "text/plain", "text": "nested"}}),
            json!({"type": "mystery", "x": 1}),
        ]);
        assert_eq!(mapped[0], ContentBlock::text("hi"));
        assert!(matches!(mapped[1], ContentBlock::Image(_)));
        match &mapped[2] {
            ContentBlock::Resource(embedded) => match &embedded.resource {
                ResourceContents::TextResourceContents {
                    uri,
                    mime_type,
                    text,
                    ..
                } => {
                    assert_eq!(uri, "file://x");
                    assert_eq!(mime_type.as_deref(), Some("text/markdown"));
                    assert_eq!(text, "body");
                }
                other => panic!("unexpected contents: {other:?}"),
            },
            other => panic!("expected resource block, got {other:?}"),
        }
        assert!(matches!(mapped[3], ContentBlock::Resource(_)));
        assert!(matches!(&mapped[4], ContentBlock::Text(text) if text.text.contains("mystery")));
    }

    #[test]
    fn search_tool_args_parse_and_clamp() {
        assert_eq!(
            search_tool_args(&json!({"query": "echo"})).unwrap(),
            ("echo".to_string(), 10)
        );
        assert_eq!(
            search_tool_args(&json!({"query": "echo", "limit": 0})).unwrap(),
            ("echo".to_string(), 1)
        );
        assert_eq!(
            search_tool_args(&json!({"query": "echo", "limit": 999})).unwrap(),
            ("echo".to_string(), 50)
        );
        assert!(search_tool_args(&json!({})).is_err());
        assert!(search_tool_args(&json!({"query": "x", "limit": "5"})).is_err());
    }

    #[test]
    fn host_errors_map_to_router_error_kinds() {
        let (error, status, http) = host_error(
            "local:x",
            HostError::Provider {
                status: 400,
                code: "missing_setting".to_string(),
                message: "api_key".to_string(),
            },
            "tool_run_ms",
        );
        assert_eq!(error.code, "configuration_error");
        assert_eq!(
            error.details,
            Some(json!({
                "plugin_id": "local:x",
                "setting": "api_key",
                "hint": "set the key on Plugins → the plugin → Settings, or call admin_settings_set",
                "example": "PUT /api/v1/admin/settings/local%3Ax/api_key with {\"value\":\"<your key>\"}",
            }))
        );
        assert_eq!(http, Some(400));
        let (error, status2, http2) = host_error("local:x", HostError::Timeout, "media_ms");
        assert_eq!(error.code, "timeout");
        assert_eq!(error.details, Some(json!({"deadline": "media_ms"})));
        assert_eq!(status2, AttemptStatus::Timeout);
        assert_eq!(http2, None);
        assert_eq!(status, AttemptStatus::Error);
    }
}

#[cfg(test)]
mod large_catalog_tests {
    use super::*;
    use atomic_router_shared::price::Price;
    use atomic_router_shared::surface::{EntryKind, PluginSource, PluginStatus, PriceSource};
    use atomic_router_store::Db;
    use atomic_router_store::rows::{EntryRow, PluginRow};

    fn plugin(key: &str) -> PluginRow {
        PluginRow {
            id: key.to_string(),
            plugin_key: key.to_string(),
            slug: "local_big".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/x.wasm".to_string(),
            version: None,
            sha256: "00".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec![],
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        }
    }

    fn synthetic_entry(plugin_key: &str, index: usize) -> EntryRow {
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        EntryRow {
            plugin_key: plugin_key.to_string(),
            kind: EntryKind::Tool,
            local_name: format!("tool{index:05}"),
            mcp_name: format!("local_big_tool{index:05}"),
            description: format!("synthetic {index}"),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            tags: vec![],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: atomic_router_shared::price::SORT_PRICE_NONE,
            refreshed_at: 1,
        }
    }

    #[test]
    fn tools_list_pages_load_only_the_page_and_cover_the_catalog_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = std::sync::Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("open"));
        db.insert_plugin(&plugin("local:big")).unwrap();
        let entries: Vec<EntryRow> = (0..5000).map(|i| synthetic_entry("local:big", i)).collect();
        db.replace_entries("local:big", &entries).unwrap();
        let catalog = Catalog::new(db.clone());

        let (first, cursor) = list_tools_page(&catalog, None).unwrap();
        assert_eq!(first.len(), PAGE_SIZE);
        assert_eq!(first[0].name, "search_tool");
        assert_eq!(first[1].name, "admin_aliases_list");
        let mut cursor = cursor.expect("next cursor");

        // Page 2 loads only its own 100 catalog rows (H-2).
        db.reset_entry_rows_read();
        let (second, next) = list_tools_page(&catalog, Some(&cursor)).unwrap();
        assert_eq!(second.len(), PAGE_SIZE);
        // Exactly the page plus one look-ahead row to compute `next_cursor`.
        assert_eq!(db.entry_rows_read(), PAGE_SIZE as u64 + 1);
        assert!(
            second
                .iter()
                .all(|tool| tool.name.starts_with("local_big_"))
        );
        cursor = next.expect("next cursor");

        let mut seen: std::collections::HashSet<String> =
            first.iter().map(|t| t.name.to_string()).collect();
        seen.extend(second.iter().map(|t| t.name.to_string()));
        while let Some(current) = Some(cursor.clone()) {
            let (page, next) = list_tools_page(&catalog, Some(&current)).unwrap();
            for tool in &page {
                assert!(
                    seen.insert(tool.name.to_string()),
                    "duplicate {}",
                    tool.name
                );
            }
            match next {
                Some(next) => cursor = next,
                None => break,
            }
        }
        assert_eq!(seen.len(), 1 + Control::admin_ops().len() + 5000);
        assert!(seen.contains(&entries[0].mcp_name));
        assert!(seen.contains(&entries[4999].mcp_name));

        // get_tool resolves one entry by name with a single row read.
        db.reset_entry_rows_read();
        let tool = tool_by_name(&catalog, &entries[2500].mcp_name).expect("tool");
        assert_eq!(tool.name, entries[2500].mcp_name);
        assert_eq!(db.entry_rows_read(), 1);
        assert!(tool_by_name(&catalog, "search_tool").is_some());
        assert!(tool_by_name(&catalog, "nope").is_none());
    }

    #[test]
    fn search_tool_ranks_by_the_usd_fallback_sort_price() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = std::sync::Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("open"));
        db.insert_plugin(&plugin("local:rank")).unwrap();
        let row = |local: &str, rules: Vec<atomic_router_shared::price::PriceRule>| {
            let price = Price {
                currency: "USD".to_string(),
                rules,
            };
            EntryRow {
                plugin_key: "local:rank".to_string(),
                kind: EntryKind::Tool,
                local_name: local.to_string(),
                mcp_name: atomic_router_shared::naming::mcp_name("local:rank", local),
                description: "synthetic ranking entry".to_string(),
                input_schema: json!({"type": "object"}),
                output_schema: None,
                tags: vec!["synthetic".to_string()],
                sort_price: atomic_router_shared::price::sort_price(
                    atomic_router_shared::surface::Surface::Tool,
                    &price,
                ),
                plugin_price: price.clone(),
                price,
                price_source: PriceSource::Plugin,
                refreshed_at: 1,
            }
        };
        let rule = |measure: &str, rate: f64, per: f64| atomic_router_shared::price::PriceRule {
            measure: measure.to_string(),
            rate,
            per,
        };
        let entries = vec![
            row("unknown", vec![]),
            row("usd_only", vec![rule("usd", 1.0, 1.0)]),
            row("cheap", vec![rule("calls", 0.01, 1.0)]),
        ];
        db.replace_entries("local:rank", &entries).unwrap();
        let catalog = Catalog::new(db.clone());
        let hits = catalog.search_tool("synthetic", 10).unwrap();
        let names: Vec<&str> = hits.iter().map(|hit| hit.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                entries[2].mcp_name.as_str(),
                entries[1].mcp_name.as_str(),
                entries[0].mcp_name.as_str(),
            ]
        );
        assert_eq!(hits[0].sort_price, 0.01);
        assert_eq!(hits[1].sort_price, 1.0);
        assert_eq!(
            hits[2].sort_price,
            atomic_router_shared::price::SORT_PRICE_NONE
        );
    }
}
