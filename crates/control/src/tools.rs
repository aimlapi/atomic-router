//! Tool entry admin operations: list, search, set price, reset price (data-shapes §6
//! ops 14–17, D62, D70, D86, D105, D109).

use std::collections::HashMap;

use atomic_router_catalog::Catalog;
use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::price::sort_price;
use atomic_router_shared::surface::{EntryKind, PriceSource, Surface};
use atomic_router_store::rows::EntryRow;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;
use crate::models::{PriceInput, resolve_plugin, validate_price};

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn parse_kind(token: &str) -> Result<EntryKind, RouterError> {
    token
        .parse::<EntryKind>()
        .map_err(|_| RouterError::invalid_field("kind", format!("unknown entry kind {token:?}")))
}

/// The admin `ToolEntry` shape (full: includes `input_schema`/`output_schema`).
pub(crate) fn tool_entry_json(plugin_id: &str, row: &EntryRow) -> Value {
    tool_entry_json_fields(plugin_id, row, true)
}

/// The admin `ToolEntry` shape: `full` adds `input_schema`/`output_schema`; the summary
/// form omits both keys (D299).
pub(crate) fn tool_entry_json_fields(plugin_id: &str, row: &EntryRow, full: bool) -> Value {
    let mut entry = json!({
        "plugin_id": plugin_id,
        "plugin_key": row.plugin_key,
        "kind": row.kind.as_str(),
        "local_name": row.local_name,
        "mcp_name": row.mcp_name,
        "description": row.description,
        "tags": row.tags,
        "plugin_price": row.plugin_price,
        "price": row.price,
        "price_source": row.price_source.as_str(),
        "sort_price": row.sort_price,
        "refreshed_at": row.refreshed_at,
    });
    if full && let Some(object) = entry.as_object_mut() {
        object.insert("input_schema".to_string(), row.input_schema.clone());
        object.insert(
            "output_schema".to_string(),
            row.output_schema.clone().unwrap_or(Value::Null),
        );
    }
    entry
}

fn plugin_ids(control: &Control) -> Result<HashMap<String, String>, RouterError> {
    Ok(control
        .db
        .list_plugins()
        .map_err(store_internal)?
        .into_iter()
        .map(|plugin| (plugin.plugin_key, plugin.id))
        .collect())
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolsListArgs {
    /// Page size, 1..=500 (default 100).
    #[arg(query)]
    pub limit: Option<i64>,
    /// Cursor: the last `mcp_name` of the previous page for a plain list, or the numeric
    /// offset returned by the previous page's `next_cursor` when `q` is set.
    #[arg(query)]
    pub cursor: Option<String>,
    /// `summary` (default; omits `input_schema`/`output_schema`) or `full`.
    #[arg(query)]
    pub fields: Option<String>,
    /// Optional FTS search query (same ranking as `admin_tools_search`, paged with a real
    /// `total`).
    #[arg(query)]
    pub q: Option<String>,
    /// Optional entry kind filter: `tool` or `media`.
    #[arg(query)]
    pub kind: Option<String>,
    /// Optional plugin filter (plugin id, key, slug or short provider name).
    #[arg(query)]
    pub plugin: Option<String>,
    /// Exact `mcp_name` lookup (single row; ignores `q`/`cursor`).
    #[arg(query)]
    pub name: Option<String>,
    /// Optional price source filter: `plugin` or `operator`.
    #[arg(query)]
    pub price_source: Option<String>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolsSearchArgs {
    #[arg(query)]
    pub q: String,
    #[arg(query)]
    pub limit: Option<i64>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub kind: String,
    #[arg(path)]
    pub local_name: String,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ToolSetPriceArgs {
    #[arg(path)]
    pub plugin_id: String,
    #[arg(path)]
    pub kind: String,
    #[arg(path)]
    pub local_name: String,
    #[arg(body)]
    pub price: PriceInput,
}

impl Control {
    #[admin_op(mcp = "admin_tools_list", method = "GET", path = "/tools")]
    /// Lists catalog tool and media entries ordered by sort_price, then mcp_name (paged,
    /// summary by default; server-side `kind`/`plugin`/`price_source` filters, FTS `q`
    /// search with a real `total` and cursor paging, exact `name` lookup; D299, D336).
    async fn tools_list(&self, args: ToolsListArgs) -> Result<Value, RouterError> {
        let full = match args.fields.as_deref() {
            None | Some("") | Some("summary") => false,
            Some("full") => true,
            Some(other) => {
                return Err(RouterError::invalid_field(
                    "fields",
                    format!("must be summary or full, got {other:?}"),
                ));
            }
        };
        let kind = match args
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            Some(token) => Some(parse_kind(token)?),
            None => None,
        };
        let price_source = match args
            .price_source
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some("plugin") => Some(PriceSource::Plugin),
            Some("operator") => Some(PriceSource::Operator),
            Some(other) => {
                return Err(RouterError::invalid_field(
                    "price_source",
                    format!("must be plugin or operator, got {other:?}"),
                ));
            }
            None => None,
        };
        let plugin_key = match args
            .plugin
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(reference) => Some(self.resolve_plugin_ref(reference)?.plugin_key),
            None => None,
        };
        let filter = atomic_router_store::EntryFilter {
            kind,
            plugin_key: plugin_key.as_deref(),
            price_source,
        };
        let limit = args.limit.unwrap_or(100).clamp(1, 500) as usize;
        let plugins = plugin_ids(self)?;
        let to_item = |row: &EntryRow, plugins: &HashMap<String, String>| {
            let plugin_id = plugins.get(&row.plugin_key).cloned().unwrap_or_default();
            tool_entry_json_fields(&plugin_id, row, full)
        };
        // Exact-name lookup (D336): the UI detail dialog resolves one entry by `mcp_name`
        // without depending on FTS ranking.
        if let Some(name) = args
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            let Some(row) = self
                .db
                .get_entry_by_mcp_name(name)
                .map_err(store_internal)?
            else {
                return Ok(json!({ "items": [], "next_cursor": Value::Null, "total": 0 }));
            };
            let matches = filter.kind.is_none_or(|kind| row.kind == kind)
                && filter
                    .plugin_key
                    .is_none_or(|plugin_key| row.plugin_key == plugin_key)
                && filter
                    .price_source
                    .is_none_or(|price_source| row.price_source == price_source);
            let items = if matches {
                vec![to_item(&row, &plugins)]
            } else {
                Vec::new()
            };
            let total = items.len();
            return Ok(json!({ "items": items, "next_cursor": Value::Null, "total": total }));
        }
        let query = args.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
        if let Some(query) = query {
            // D336: FTS-ranked results are offset-paged (`cursor` is the numeric offset)
            // with the real match count as `total`; `limit` follows the list clamp 1..=500.
            let offset = match args
                .cursor
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
            {
                None => 0usize,
                Some(cursor) => cursor.parse::<usize>().map_err(|_| {
                    RouterError::invalid_field(
                        "cursor",
                        format!("q cursor must be a numeric offset, got {cursor:?}"),
                    )
                })?,
            };
            let total = self
                .db
                .count_entries_fts_filtered(query, &filter)
                .map_err(store_internal)?;
            let rows = self
                .db
                .search_entries_fts_filtered_page(query, &filter, limit, offset)
                .map_err(store_internal)?;
            let items: Vec<Value> = rows.iter().map(|row| to_item(row, &plugins)).collect();
            let next_offset = offset + items.len();
            let next_cursor = if !items.is_empty() && next_offset < total {
                Value::String(next_offset.to_string())
            } else {
                Value::Null
            };
            return Ok(json!({ "items": items, "next_cursor": next_cursor, "total": total }));
        }
        let total = self
            .db
            .count_entries_filtered(&filter)
            .map_err(store_internal)?;
        let cursor = args.cursor.as_deref().filter(|cursor| !cursor.is_empty());
        let mut rows = self
            .db
            .list_entries_page_filtered_after_price(&filter, cursor, limit + 1)
            .map_err(store_internal)?;
        let next_cursor = if rows.len() > limit {
            rows.get(limit - 1)
                .map(|row| Value::String(row.mcp_name.clone()))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        rows.truncate(limit);
        let items: Vec<Value> = rows.iter().map(|row| to_item(row, &plugins)).collect();
        Ok(json!({ "items": items, "next_cursor": next_cursor, "total": total }))
    }

    #[admin_op(mcp = "admin_tools_search", method = "GET", path = "/tools/search")]
    /// Searches catalog entries with FTS5 (same ranking as the MCP search_tool).
    async fn tools_search(&self, args: ToolsSearchArgs) -> Result<Value, RouterError> {
        let limit = args.limit.unwrap_or(10).clamp(1, 50);
        let catalog = Catalog::new(self.db.clone());
        let rows = catalog.search_tool(&args.q, limit)?;
        let items: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "name": row.name,
                    "description": row.description,
                    "plugin_id": row.plugin_id,
                    "score": row.score,
                    "price": row.price,
                    "sort_price": row.sort_price,
                })
            })
            .collect();
        Ok(json!({ "items": items }))
    }

    #[admin_op(
        mcp = "admin_tools_set_price",
        method = "PUT",
        path = "/tools/{plugin_id}/{kind}/{local_name}/price"
    )]
    /// Sets an operator price on a tool or media entry row.
    async fn tools_set_price(&self, args: ToolSetPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let kind = parse_kind(&args.kind)?;
        let price = validate_price(args.price)?;
        let scalar = sort_price(Surface::from(kind), &price);
        let updated = self
            .db
            .set_entry_price(&plugin.plugin_key, kind, &args.local_name, &price, scalar)
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("tool", &args.local_name));
        }
        let row = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        Ok(tool_entry_json(&plugin.id, &row))
    }

    #[admin_op(
        mcp = "admin_tools_reset_price",
        method = "DELETE",
        path = "/tools/{plugin_id}/{kind}/{local_name}/price"
    )]
    /// Resets a tool or media entry row to its plugin price.
    async fn tools_reset_price(&self, args: ToolPriceArgs) -> Result<Value, RouterError> {
        let plugin = resolve_plugin(self, &args.plugin_id)?;
        let kind = parse_kind(&args.kind)?;
        let existing = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        let scalar = sort_price(Surface::from(kind), &existing.plugin_price);
        let updated = self
            .db
            .reset_entry_price(&plugin.plugin_key, kind, &args.local_name, scalar)
            .map_err(store_internal)?;
        if !updated {
            return Err(RouterError::not_found("tool", &args.local_name));
        }
        let row = self
            .db
            .get_entry(&plugin.plugin_key, kind, &args.local_name)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("tool", &args.local_name))?;
        Ok(tool_entry_json(&plugin.id, &row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_provider_host::{HostConfig, ProviderHost};
    use atomic_router_shared::settings::SettingsSource;
    use atomic_router_shared::surface::{PluginSource, PluginStatus, PriceSource};
    use atomic_router_store::Db;
    use atomic_router_store::rows::PluginRow;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    fn test_control(dir: &tempfile::TempDir, entries_count: usize) -> Control {
        let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("open"));
        let plugin = PluginRow {
            id: "local:big".to_string(),
            plugin_key: "local:big".to_string(),
            slug: "local_big".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/big.wasm".to_string(),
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
        };
        db.insert_plugin(&plugin).unwrap();
        let price = atomic_router_shared::price::Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let entries: Vec<EntryRow> = (0..entries_count)
            .map(|index| {
                let local_name = format!("tool{index:05}");
                EntryRow {
                    plugin_key: "local:big".to_string(),
                    kind: EntryKind::Tool,
                    mcp_name: atomic_router_shared::naming::mcp_name("local:big", &local_name),
                    local_name,
                    description: format!("synthetic entry {index}"),
                    input_schema: json!({"type": "object", "title": format!("schema {index}")}),
                    output_schema: None,
                    tags: vec!["synthetic".to_string()],
                    plugin_price: price.clone(),
                    price: price.clone(),
                    price_source: PriceSource::Plugin,
                    sort_price: ((index % 7) as f64) * 0.5,
                    refreshed_at: 1,
                }
            })
            .collect();
        db.replace_entries("local:big", &entries).unwrap();
        let settings_source: Arc<dyn SettingsSource> = db.clone();
        let host = Arc::new(
            ProviderHost::new(
                HostConfig {
                    cpu_budget_ms: 5_000,
                    memory_mib: 256,
                    max_instances: 4,
                    describe_ms: 5_000,
                    install_ms: 30_000,
                    sync_ms: 30_000,
                    tool_run_ms: 60_000,
                    media_ms: 300_000,
                    decision_ms: 30_000,
                    audio_ms: 300_000,
                    embedding_ms: 30_000,
                    total_ms: 0,
                },
                settings_source,
            )
            .expect("host"),
        );
        Control::new(
            db,
            host,
            dir.path().to_path_buf(),
            "token".to_string(),
            64 * 1024 * 1024,
            10_000,
            1024 * 1024,
            0.0,
            "month".to_string(),
            Arc::new(AtomicU64::new(0)),
        )
    }

    async fn tools_list(control: &Control, args: Value) -> Result<Value, RouterError> {
        control
            .call_admin_op("admin_tools_list", args)
            .await
            .expect("arm")
    }

    #[tokio::test]
    async fn tools_list_defaults_to_100_summary_rows_with_cursor_and_total() {
        let dir = tempfile::tempdir().unwrap();
        let control = test_control(&dir, 250);
        let page = tools_list(&control, json!({})).await.expect("page");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 100);
        assert_eq!(page["total"], 250);
        assert!(page["next_cursor"].is_string(), "{page}");
        let first = &items[0];
        assert!(first.get("input_schema").is_none(), "{first}");
        assert!(first.get("output_schema").is_none(), "{first}");
        assert!(first["mcp_name"].is_string());
        assert!(first["sort_price"].is_number());
        // Ordered by sort_price ascending, ties mcp_name ascending.
        let mut previous = (f64::NEG_INFINITY, String::new());
        for item in items {
            let sort_price = item["sort_price"].as_f64().unwrap();
            let mcp_name = item["mcp_name"].as_str().unwrap().to_string();
            assert!(
                sort_price > previous.0 || (sort_price == previous.0 && mcp_name > previous.1),
                "out of order: {item}"
            );
            previous = (sort_price, mcp_name);
        }
    }

    #[tokio::test]
    async fn tools_list_keyset_pages_cover_every_entry_once_and_fields_full_has_schemas() {
        let dir = tempfile::tempdir().unwrap();
        let control = test_control(&dir, 520);
        let first = tools_list(&control, json!({"limit": 500}))
            .await
            .expect("first page");
        // `limit` clamps to 1..=500.
        assert_eq!(first["items"].as_array().unwrap().len(), 500);
        assert_eq!(first["total"], 520);
        let mut cursor = first["next_cursor"].as_str().unwrap().to_string();

        let full = tools_list(
            &control,
            json!({"limit": 500, "cursor": cursor, "fields": "full"}),
        )
        .await
        .expect("full page");
        let items = full["items"].as_array().unwrap();
        assert_eq!(items.len(), 20);
        assert!(full["next_cursor"].is_null());
        assert!(items[0].get("input_schema").is_some(), "{}", items[0]);
        assert!(items[0].get("output_schema").is_some());
        let mut seen = std::collections::HashSet::new();
        for item in first["items"].as_array().unwrap().iter().chain(items) {
            assert!(seen.insert(item["mcp_name"].as_str().unwrap().to_string()));
        }
        assert_eq!(seen.len(), 520);
        // Re-requesting the same cursor without `limit` uses the default page size and
        // returns the remaining 20 rows with no next cursor.
        let tail = tools_list(&control, json!({"cursor": cursor}))
            .await
            .expect("tail");
        assert_eq!(tail["items"].as_array().unwrap().len(), 20);
        assert!(tail["next_cursor"].is_null());

        // limit=0 clamps up to 1.
        let one = tools_list(&control, json!({"limit": 0}))
            .await
            .expect("one");
        assert_eq!(one["items"].as_array().unwrap().len(), 1);

        // Unknown cursor → empty page.
        let empty = tools_list(&control, json!({"cursor": "missing__entry"}))
            .await
            .expect("empty");
        assert!(empty["items"].as_array().unwrap().is_empty());
        cursor.clear();
    }

    #[tokio::test]
    async fn tools_list_q_reports_the_real_total_and_pages_by_offset_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let control = test_control(&dir, 60);
        let page = tools_list(&control, json!({"q": "synthetic", "limit": 10}))
            .await
            .expect("q search");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 10);
        assert_eq!(page["total"], 60);
        assert_eq!(page["next_cursor"], "10");
        assert!(items[0]["mcp_name"].as_str().unwrap().contains("tool"));

        // Walking the offset cursor covers every match once with no gaps.
        let mut seen = std::collections::HashSet::new();
        for item in items {
            assert!(seen.insert(item["mcp_name"].as_str().unwrap().to_string()));
        }
        let mut cursor = page["next_cursor"].as_str().unwrap().to_string();
        let mut pages = 1;
        while !cursor.is_empty() {
            let next = tools_list(
                &control,
                json!({"q": "synthetic", "limit": 10, "cursor": cursor}),
            )
            .await
            .expect("next page");
            assert_eq!(next["total"], 60);
            for item in next["items"].as_array().unwrap() {
                assert!(seen.insert(item["mcp_name"].as_str().unwrap().to_string()));
            }
            cursor = next["next_cursor"].as_str().unwrap_or("").to_string();
            pages += 1;
        }
        assert_eq!(pages, 6);
        assert_eq!(seen.len(), 60);
        // q follows the list limit clamp 1..=500 (no silent 50 cap).
        let all = tools_list(&control, json!({"q": "synthetic", "limit": 500}))
            .await
            .expect("all matches");
        assert_eq!(all["items"].as_array().unwrap().len(), 60);
        assert!(all["next_cursor"].is_null());
        // A non-numeric cursor is rejected.
        let error = tools_list(&control, json!({"q": "synthetic", "cursor": "abc"}))
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.details.unwrap()["field"], "cursor");

        let error = tools_list(&control, json!({"fields": "bogus"}))
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.details.unwrap()["field"], "fields");
    }

    #[tokio::test]
    async fn tools_list_filters_kind_plugin_price_source_and_looks_up_exact_names() {
        let dir = tempfile::tempdir().unwrap();
        let control = test_control(&dir, 30);
        // Add a second plugin with two media entries, one carrying an operator price.
        let other = PluginRow {
            id: "local:other".to_string(),
            plugin_key: "local:other".to_string(),
            slug: "local_other".to_string(),
            ..control
                .db
                .list_plugins()
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
        };
        control.db.insert_plugin(&other).unwrap();
        let price = atomic_router_shared::price::Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let media: Vec<EntryRow> = (0..2)
            .map(|index| {
                let local_name = format!("media{index}");
                EntryRow {
                    plugin_key: "local:other".to_string(),
                    kind: EntryKind::Media,
                    mcp_name: atomic_router_shared::naming::mcp_name("local:other", &local_name),
                    local_name,
                    description: format!("synthetic media {index}"),
                    input_schema: json!({"type": "object"}),
                    output_schema: None,
                    tags: vec![],
                    plugin_price: price.clone(),
                    price: price.clone(),
                    price_source: PriceSource::Plugin,
                    sort_price: 1.0 + index as f64,
                    refreshed_at: 1,
                }
            })
            .collect();
        control.db.replace_entries("local:other", &media).unwrap();
        // Promote one tool to an operator price on the first plugin.
        let promoted = atomic_router_shared::naming::mcp_name("local:big", "tool00007");
        control
            .db
            .set_entry_price("local:big", EntryKind::Tool, "tool00007", &price, 0.0)
            .unwrap();
        let promoted_row = control
            .db
            .get_entry_by_mcp_name(&promoted)
            .unwrap()
            .unwrap();
        assert_eq!(promoted_row.price_source, PriceSource::Operator);

        let media_page = tools_list(&control, json!({"kind": "media"}))
            .await
            .expect("media");
        assert_eq!(media_page["total"], 2);
        assert_eq!(media_page["items"].as_array().unwrap().len(), 2);
        assert!(
            media_page["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["kind"] == "media")
        );
        let tool_page = tools_list(&control, json!({"kind": "tool", "limit": 500}))
            .await
            .expect("tools");
        assert_eq!(tool_page["total"], 30);

        let plugin_page = tools_list(&control, json!({"plugin": "other"}))
            .await
            .expect("plugin");
        assert_eq!(plugin_page["total"], 2);
        assert!(
            plugin_page["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["plugin_key"] == "local:other")
        );
        let combined = tools_list(&control, json!({"kind": "media", "plugin": "local:big"}))
            .await
            .expect("combined");
        assert_eq!(combined["total"], 0);

        let operator_page = tools_list(&control, json!({"price_source": "operator"}))
            .await
            .expect("operator");
        assert_eq!(operator_page["total"], 1);
        assert_eq!(operator_page["items"][0]["mcp_name"], promoted);
        let plugin_price = tools_list(
            &control,
            json!({"price_source": "plugin", "plugin": "other", "limit": 1}),
        )
        .await
        .expect("plugin price");
        assert_eq!(plugin_price["total"], 2);

        // Exact-name lookup ignores the FTS ranking and returns only that row.
        let exact = tools_list(
            &control,
            json!({"name": promoted, "fields": "full", "q": "synthetic"}),
        )
        .await
        .expect("exact");
        assert_eq!(exact["total"], 1);
        assert!(exact["next_cursor"].is_null());
        assert_eq!(exact["items"].as_array().unwrap().len(), 1);
        assert_eq!(exact["items"][0]["mcp_name"], promoted);
        assert!(exact["items"][0].get("input_schema").is_some());
        let missing = tools_list(&control, json!({"name": "local_big__missing"}))
            .await
            .expect("missing");
        assert_eq!(missing["total"], 0);
        assert!(missing["items"].as_array().unwrap().is_empty());
        // q respects the kind/plugin filters too.
        let filtered_q = tools_list(&control, json!({"q": "synthetic", "kind": "media"}))
            .await
            .expect("filtered q");
        assert_eq!(filtered_q["total"], 2);
        assert_eq!(filtered_q["items"].as_array().unwrap().len(), 2);

        let error = tools_list(&control, json!({"kind": "bogus"}))
            .await
            .unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "kind");
        let error = tools_list(&control, json!({"price_source": "bogus"}))
            .await
            .unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "price_source");
        let error = tools_list(&control, json!({"plugin": "missing"}))
            .await
            .unwrap_err();
        assert_eq!(error.code, "not_found");
    }
}
