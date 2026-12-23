//! `GET /v1/models`: canonical names of all standardized-surface models (deduplicated,
//! sorted by id ascending) in the OpenAI shape, or the Anthropic shape iff
//! `anthropic-version` or `x-api-key` is present (data-shapes §5, D76).

use std::sync::Arc;

use axum::http::HeaderMap;
use axum::response::Response;
use serde_json::json;

use crate::IngressState;
use crate::errors;

pub(crate) fn handle(
    state: Arc<IngressState>,
    request_id: String,
    headers: &HeaderMap,
) -> Response {
    let names = match state.catalog.canonical_models() {
        Ok(names) => names,
        Err(error) => return errors::error_response(&error, &request_id),
    };
    let anthropic = headers.contains_key("anthropic-version") || headers.contains_key("x-api-key");
    let body = if anthropic {
        let data: Vec<serde_json::Value> = names
            .iter()
            .map(|id| {
                json!({
                    "id": id,
                    "display_name": id,
                    "created_at": "1970-01-01T00:00:00Z",
                    "type": "model",
                })
            })
            .collect();
        json!({
            "data": data,
            "has_more": false,
            "first_id": names.first(),
            "last_id": names.last(),
        })
    } else {
        let data: Vec<serde_json::Value> = names
            .iter()
            .map(|id| {
                json!({
                    "id": id,
                    "object": "model",
                    "created": 0,
                    "owned_by": "atomic-router",
                })
            })
            .collect();
        json!({
            "object": "list",
            "data": data,
        })
    };
    errors::json_ok(body, &request_id)
}
