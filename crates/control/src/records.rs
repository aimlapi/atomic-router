//! Request record admin operations: list with filters/cursor/counts/CSV, get with
//! attempts (data-shapes §6 ops 18–19, §8, D68, D105, D109, D140, D141).

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::{RequestKind, RequestStatus};
use atomic_router_store::records::{RecordCounts, RecordFilter};
use atomic_router_store::rows::{AttemptRow, RequestRow};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::Control;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

fn record_json(row: &RequestRow, entry: Option<&str>) -> Value {
    json!({
        "id": row.id,
        "started_at": row.started_at,
        "finished_at": row.finished_at,
        "kind": row.kind.as_str(),
        "wire_format": row.wire_format.as_str(),
        "model": row.model,
        "entry": entry,
        "status": row.status.as_str(),
        "http_status": row.http_status,
        "latency_ms": row.latency_ms,
        "tokens_in": row.tokens_in,
        "tokens_out": row.tokens_out,
        "cached_tokens_in": row.cached_tokens_in,
        "cost_usd": row.cost_usd,
        "error_code": row.error_code,
        "error_message": row.error_message,
        "attempts": row.attempts,
        "tool_rounds": row.tool_rounds,
        "prompt_breakdown": row.prompt_tokens_router.map(|router_prompt| json!({
            "router_prompt": router_prompt,
            "merged_tools": row.prompt_tokens_merged_tools.unwrap_or(0),
            "client": row.prompt_tokens_client.unwrap_or(0),
        })),
        "media_output": row.media_output,
    })
}

fn attempt_json(row: &AttemptRow) -> Value {
    json!({
        "id": row.id,
        "request_id": row.request_id,
        "attempt_index": row.attempt_index,
        "kind": row.kind.as_str(),
        "plugin_id": row.plugin_id,
        "provider_model": row.provider_model,
        "entry": row.entry,
        "status": row.status.as_str(),
        "http_status": row.http_status,
        "latency_ms": row.latency_ms,
        "tokens_in": row.tokens_in,
        "tokens_out": row.tokens_out,
        "cached_tokens_in": row.cached_tokens_in,
        "cost_usd": row.cost_usd,
        "usage": row.usage,
        "error_code": row.error_code,
        "error_message": row.error_message,
        "started_at": row.started_at,
    })
}

fn counts_json(counts: &RecordCounts) -> Value {
    let group = |key_field: &str, rows: &[atomic_router_store::records::RecordGroup]| -> Value {
        Value::Array(
            rows.iter()
                .map(|row| {
                    json!({
                        key_field: row.key,
                        "requests": row.requests,
                        "cost_usd": row.cost_usd,
                    })
                })
                .collect(),
        )
    };
    json!({
        "requests": counts.requests,
        "tokens_in": counts.tokens_in,
        "tokens_out": counts.tokens_out,
        "cached_tokens_in": counts.cached_tokens_in,
        "cost_usd": counts.cost_usd,
        "by_model": group("model", &counts.by_model),
        "by_alias": group("alias", &counts.by_alias),
        "by_plugin": group("plugin_id", &counts.by_plugin),
    })
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RecordsListArgs {
    #[arg(query)]
    pub limit: Option<i64>,
    #[arg(query)]
    pub before: Option<String>,
    #[arg(query)]
    pub model: Option<String>,
    #[arg(query)]
    pub alias: Option<String>,
    #[arg(query)]
    pub plugin: Option<String>,
    #[arg(query)]
    pub kind: Option<String>,
    #[arg(query)]
    pub status: Option<String>,
}

#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RecordIdArgs {
    #[arg(path)]
    pub id: String,
}

fn parse_before(text: &str) -> Result<(i64, String), RouterError> {
    let (started, id) = text.split_once(':').ok_or_else(|| {
        invalid_field(
            "before",
            format!("cursor must be <started_at>:<id>, got {text:?}"),
        )
    })?;
    let started_at = started.parse::<i64>().map_err(|_| {
        invalid_field(
            "before",
            format!("cursor started_at must be an integer: {started:?}"),
        )
    })?;
    if id.is_empty() {
        return Err(invalid_field("before", "cursor id must be non-empty"));
    }
    Ok((started_at, id.to_string()))
}

fn filter_from_args(args: &RecordsListArgs) -> Result<RecordFilter, RouterError> {
    let before = match &args.before {
        Some(text) => Some(parse_before(text)?),
        None => None,
    };
    let kind = match &args.kind {
        Some(token) => Some(
            token
                .parse::<RequestKind>()
                .map_err(|error| invalid_field("kind", error))?,
        ),
        None => None,
    };
    let status = match &args.status {
        Some(token) => Some(
            token
                .parse::<RequestStatus>()
                .map_err(|error| invalid_field("status", error))?,
        ),
        None => None,
    };
    Ok(RecordFilter {
        limit: args.limit.unwrap_or(50).clamp(1, 500),
        before,
        model: args.model.clone(),
        alias: args.alias.clone(),
        plugin: args.plugin.clone(),
        kind,
        status,
    })
}

/// RFC 4180 field escaping plus a leading apostrophe for spreadsheet formula sigils
/// (`=`, `+`, `-`, `@`) so provider-controlled `error_message` cannot execute as a formula.
fn csv_escape(value: &str) -> String {
    let guarded = if value.starts_with(['=', '+', '-', '@']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn csv_opt(value: Option<&str>) -> String {
    value.map(csv_escape).unwrap_or_default()
}

/// CSV export cap: all rows matching the filters (pagination ignored), up to this many
/// rows, ordered `started_at DESC, id DESC` (D142).
const CSV_MAX_ROWS: i64 = 10_000;

const CSV_HEADER: &str = "id,started_at,finished_at,kind,wire_format,model,status,http_status,latency_ms,tokens_in,tokens_out,cached_tokens_in,cost_usd,error_code,error_message,attempts,tool_rounds,prompt_tokens_router,prompt_tokens_merged_tools,prompt_tokens_client";

fn csv_row(row: &RequestRow) -> String {
    let uint = |value: Option<i64>| value.map(|v| v.to_string()).unwrap_or_default();
    [
        csv_escape(&row.id),
        row.started_at.to_string(),
        row.finished_at.to_string(),
        csv_escape(row.kind.as_str()),
        csv_escape(row.wire_format.as_str()),
        csv_opt(row.model.as_deref()),
        csv_escape(row.status.as_str()),
        uint(row.http_status),
        row.latency_ms.to_string(),
        row.tokens_in.to_string(),
        row.tokens_out.to_string(),
        row.cached_tokens_in.to_string(),
        row.cost_usd.to_string(),
        csv_opt(row.error_code.as_deref()),
        csv_opt(row.error_message.as_deref()),
        row.attempts.to_string(),
        row.tool_rounds.to_string(),
        uint(row.prompt_tokens_router),
        uint(row.prompt_tokens_merged_tools),
        uint(row.prompt_tokens_client),
    ]
    .join(",")
}

fn args_from_query(query: &str) -> Result<RecordsListArgs, RouterError> {
    let map = crate::router::parse_query(query);
    let limit = match map.get("limit") {
        Some(text) => Some(text.parse::<i64>().map_err(|_| {
            invalid_field("limit", format!("`limit` must be an integer, got {text:?}"))
        })?),
        None => None,
    };
    Ok(RecordsListArgs {
        limit,
        before: map.get("before").cloned(),
        model: map.get("model").cloned(),
        alias: map.get("alias").cloned(),
        plugin: map.get("plugin").cloned(),
        kind: map.get("kind").cloned(),
        status: map.get("status").cloned(),
    })
}

/// REST CSV export middleware for `GET /api/v1/admin/records`: `?format=csv` or
/// `Accept: text/csv` returns the same filtered rows as RFC 4180 CSV (D141); `format=json`
/// and everything else falls through to the JSON admin op.
pub(crate) async fn csv_middleware(
    State(control): State<Arc<Control>>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != axum::http::Method::GET
        || request.uri().path() != "/api/v1/admin/records"
    {
        return next.run(request).await;
    }
    let query = request.uri().query().unwrap_or_default().to_string();
    let map = crate::router::parse_query(&query);
    let accept_csv = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/csv"));
    let format = map.get("format").map(String::as_str);
    if let Some(format) = format
        && !matches!(format, "json" | "csv")
    {
        let error = invalid_field(
            "format",
            format!("`format` must be json or csv, got {format:?}"),
        );
        tracing::info!(op = "admin_records_list", surface = "rest", ok = false, error_code = %error.code, "admin op");
        return crate::router::error_response(&error);
    }
    let csv = match format {
        Some("csv") => true,
        Some("json") => false,
        _ => accept_csv,
    };
    if !csv {
        return next.run(request).await;
    }
    let result = args_from_query(&query)
        .and_then(|args| {
            let mut filter = filter_from_args(&args)?;
            // CSV exports the whole filtered result (no page window), capped at 10_000.
            filter.before = None;
            filter.limit = CSV_MAX_ROWS;
            control.records_csv(&filter)
        })
        .map(|body| {
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                    (
                        header::CONTENT_DISPOSITION,
                        "attachment; filename=\"records.csv\"".to_string(),
                    ),
                ],
                body,
            )
                .into_response()
        });
    match &result {
        Ok(_) => tracing::info!(
            op = "admin_records_list",
            surface = "rest",
            ok = true,
            "admin op"
        ),
        Err(error) => tracing::info!(
            op = "admin_records_list",
            surface = "rest",
            ok = false,
            error_code = %error.code,
            "admin op"
        ),
    }
    result.unwrap_or_else(|error| crate::router::error_response(&error))
}

impl Control {
    /// RFC 4180 CSV (CRLF) of the filtered records — all matching rows up to
    /// `CSV_MAX_ROWS`, pagination ignored; REST only (D141, D142).
    pub(crate) fn records_csv(&self, filter: &RecordFilter) -> Result<String, RouterError> {
        let rows = self.db.list_records(filter).map_err(store_internal)?;
        let mut out = String::new();
        out.push_str(CSV_HEADER);
        out.push_str("\r\n");
        for row in &rows {
            out.push_str(&csv_row(row));
            out.push_str("\r\n");
        }
        Ok(out)
    }

    #[admin_op(mcp = "admin_records_list", method = "GET", path = "/records")]
    /// Lists request records ordered by started_at DESC, id DESC with an exclusive cursor,
    /// optional model/alias/plugin/kind/status filters, filter-wide counts grouped by
    /// model/alias/plugin, and the current spend-budget status.
    async fn records_list(&self, args: RecordsListArgs) -> Result<Value, RouterError> {
        let filter = filter_from_args(&args)?;
        let rows = self.db.list_records(&filter).map_err(store_internal)?;
        // L-4: one query for the first non-null attempt entry per MCP-tool record (was
        // one `list_attempts` per row).
        let mcp_ids: Vec<String> = rows
            .iter()
            .filter(|row| matches!(row.kind, RequestKind::McpTool))
            .map(|row| row.id.clone())
            .collect();
        let first_entries = self
            .db
            .first_attempt_entries(&mcp_ids)
            .map_err(store_internal)?;
        let entries: Vec<Option<String>> = rows
            .iter()
            .map(|row| {
                if !matches!(row.kind, RequestKind::McpTool) {
                    return None;
                }
                first_entries.get(&row.id).cloned()
            })
            .collect();
        let counts = self.db.record_counts(&filter).map_err(store_internal)?;
        let budget = self.budget_status()?;
        Ok(json!({
            "items": rows
                .iter()
                .zip(entries.iter())
                .map(|(row, entry)| record_json(row, entry.as_deref()))
                .collect::<Vec<_>>(),
            "counts": counts_json(&counts),
            "budget": budget,
        }))
    }

    #[admin_op(mcp = "admin_records_get", method = "GET", path = "/records/{id}")]
    /// Returns one request record with its attempt rows.
    async fn records_get(&self, args: RecordIdArgs) -> Result<Value, RouterError> {
        let request = self
            .db
            .get_record(&args.id)
            .map_err(store_internal)?
            .ok_or_else(|| RouterError::not_found("record", &args.id))?;
        let attempts = self.db.list_attempts(&args.id).map_err(store_internal)?;
        let entry = if matches!(request.kind, RequestKind::McpTool) {
            attempts.iter().find_map(|attempt| attempt.entry.clone())
        } else {
            None
        };
        Ok(json!({
            "request": record_json(&request, entry.as_deref()),
            "attempts": attempts.iter().map(attempt_json).collect::<Vec<_>>(),
        }))
    }
}
