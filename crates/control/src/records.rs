//! Request record admin operations: list with filters/cursor, get with attempts
//! (data-shapes §6 ops 18–19, §8, D68, D105, D109).

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::{RequestKind, RequestStatus};
use atomic_router_store::records::RecordFilter;
use atomic_router_store::rows::{AttemptRow, RequestRow};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Control;

fn store_internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

fn record_json(row: &RequestRow) -> Value {
    json!({
        "id": row.id,
        "started_at": row.started_at,
        "finished_at": row.finished_at,
        "kind": row.kind.as_str(),
        "wire_format": row.wire_format.as_str(),
        "model": row.model,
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

impl Control {
    #[admin_op(mcp = "admin_records_list", method = "GET", path = "/records")]
    /// Lists request records ordered by started_at DESC, id DESC with an exclusive cursor.
    async fn records_list(&self, args: RecordsListArgs) -> Result<Value, RouterError> {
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
        let filter = RecordFilter {
            limit: args.limit.unwrap_or(50).clamp(1, 500),
            before,
            model: args.model,
            kind,
            status,
        };
        let rows = self.db.list_records(&filter).map_err(store_internal)?;
        Ok(json!({
            "items": rows.iter().map(record_json).collect::<Vec<_>>(),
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
        Ok(json!({
            "request": record_json(&request),
            "attempts": attempts.iter().map(attempt_json).collect::<Vec<_>>(),
        }))
    }
}
