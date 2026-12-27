//! The admin axum router: mounts the annotated ops, the bearer check on every
//! `/api/v1/admin/*` request, the admin 404/405 envelopes and the argument extractor
//! used by `#[admin_op]` (D79, D93).

use std::collections::HashMap;
use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Control;

/// Where an admin op argument comes from (data-shapes §6, D93).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgSource {
    /// Query for GET/DELETE, body for POST/PUT.
    Default,
    Path,
    Query,
    Body,
}

/// Coercion kind of a query/path argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    String,
    Bool,
    Number,
}

/// One field of an `#[admin_args]` struct, emitted as `<Args>::FIELDS`.
#[derive(Debug, Clone, Copy)]
pub struct ArgField {
    pub name: &'static str,
    pub source: ArgSource,
    pub optional: bool,
    pub kind: ArgKind,
}

/// Metadata of one admin op: used by the MCP admin tools in P4.
#[derive(Debug, Clone, Copy)]
pub struct AdminOpMeta {
    pub mcp: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
}

/// The 40 admin routes (data-shapes §6): `(method, path pattern)`. Used by the fallback
/// to tell a wrong method (405) from an unknown path (404).
const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/v1/admin/plugins"),
    ("POST", "/api/v1/admin/plugins"),
    ("GET", "/api/v1/admin/plugins/{plugin_id}"),
    ("DELETE", "/api/v1/admin/plugins/{plugin_id}"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/refresh"),
    ("GET", "/api/v1/admin/plugins/updates"),
    ("POST", "/api/v1/admin/plugins/updates/check"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/update"),
    ("POST", "/api/v1/admin/plugins/update-all"),
    ("GET", "/api/v1/admin/settings"),
    ("PUT", "/api/v1/admin/settings/{plugin_id}/{name}"),
    ("GET", "/api/v1/admin/aliases"),
    ("PUT", "/api/v1/admin/aliases/{alias}"),
    ("DELETE", "/api/v1/admin/aliases/{alias}"),
    ("GET", "/api/v1/admin/models"),
    (
        "PUT",
        "/api/v1/admin/models/{plugin_id}/{surface}/{declared_name}/price",
    ),
    (
        "DELETE",
        "/api/v1/admin/models/{plugin_id}/{surface}/{declared_name}/price",
    ),
    ("GET", "/api/v1/admin/tools"),
    ("GET", "/api/v1/admin/tools/search"),
    (
        "PUT",
        "/api/v1/admin/tools/{plugin_id}/{kind}/{local_name}/price",
    ),
    (
        "DELETE",
        "/api/v1/admin/tools/{plugin_id}/{kind}/{local_name}/price",
    ),
    ("GET", "/api/v1/admin/records"),
    ("GET", "/api/v1/admin/records/{id}"),
    ("GET", "/api/v1/admin/connect"),
    ("GET", "/api/v1/admin/update"),
    ("POST", "/api/v1/admin/update/check"),
    ("POST", "/api/v1/admin/update/apply"),
    ("POST", "/api/v1/admin/update/ignore"),
    ("GET", "/api/v1/admin/analytics"),
    ("GET", "/api/v1/admin/registries"),
    ("POST", "/api/v1/admin/registries"),
    ("GET", "/api/v1/admin/registries/{registry_id}"),
    ("DELETE", "/api/v1/admin/registries/{registry_id}"),
    ("POST", "/api/v1/admin/registries/{registry_id}/sync"),
    ("GET", "/api/v1/admin/registries/{registry_id}/plugins"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/oauth/start"),
    ("GET", "/api/v1/admin/plugins/{plugin_id}/oauth"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/oauth/complete"),
    ("DELETE", "/api/v1/admin/plugins/{plugin_id}/oauth"),
    ("POST", "/api/v1/admin/plugins/{plugin_id}/oauth/cancel"),
];

/// The 40 admin `(method, path pattern)` routes (data-shapes §6), exposed for the
/// regression test that keeps `admin_ops()`/`ROUTES`/`call_admin_op` in sync.
pub fn admin_routes() -> &'static [(&'static str, &'static str)] {
    ROUTES
}

/// Builds the admin listener router: the 40 ops, the admin 404/405 envelopes, the CSV
/// middleware for `/records` and `/analytics`, and the bearer check on every
/// `/api/v1/admin/*` request.
pub fn router(control: Arc<Control>) -> Router {
    let routes = Control::routes(Router::new())
        .fallback(fallback)
        .method_not_allowed_fallback(method_not_allowed);
    routes
        .layer(from_fn_with_state(
            control.clone(),
            crate::records::csv_middleware,
        ))
        .layer(from_fn_with_state(
            control.clone(),
            crate::analytics::analytics_csv_middleware,
        ))
        .layer(from_fn_with_state(
            control.clone(),
            crate::auth::require_bearer,
        ))
        .with_state(control)
}

/// Wrong method on a mounted route → 405 `method_not_allowed` in the admin envelope.
async fn method_not_allowed() -> Response {
    error_response(&RouterError::new(
        ErrorKind::MethodNotAllowed,
        "method not allowed",
    ))
}

/// Unknown path → 404; wrong method on one of the not-yet-mounted patterns → 405.
async fn fallback(request: Request) -> Response {
    let method = request.method().as_str().to_string();
    let path = request.uri().path().to_string();
    let known = ROUTES
        .iter()
        .any(|(_, pattern)| path_matches(pattern, &path).is_some());
    let allowed = ROUTES.iter().any(|(route_method, pattern)| {
        *route_method == method && path_matches(pattern, &path).is_some()
    });
    let error = if known && !allowed {
        RouterError::new(ErrorKind::MethodNotAllowed, "method not allowed")
    } else {
        RouterError::new(ErrorKind::NotFound, "not found")
    };
    error_response(&error)
}

fn path_matches(template: &str, path: &str) -> Option<Vec<(String, String)>> {
    let template_parts: Vec<&str> = template.split('/').collect();
    let path_parts: Vec<&str> = path.split('/').collect();
    if template_parts.len() != path_parts.len() {
        return None;
    }
    let mut params = Vec::new();
    for (expected, actual) in template_parts.iter().zip(path_parts.iter()) {
        if expected.starts_with('{') && expected.ends_with('}') {
            if actual.is_empty() {
                return None;
            }
            params.push((
                expected[1..expected.len() - 1].to_string(),
                percent_decode(actual, false),
            ));
        } else if expected != actual {
            return None;
        }
    }
    Some(params)
}

/// Percent-decodes a path segment or query component (`+` → space when `plus_as_space`).
pub fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = hex_value(bytes[index + 1]);
                let low = hex_value(bytes[index + 2]);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn parse_query(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(key, true), percent_decode(value, true));
    }
    map
}

fn coerce(text: &str, kind: ArgKind, field: &str) -> Result<Value, RouterError> {
    match kind {
        ArgKind::String => Ok(Value::String(text.to_string())),
        ArgKind::Bool => match text {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(RouterError::invalid_field(
                field,
                format!("`{field}` must be a boolean, got {text:?}"),
            )),
        },
        ArgKind::Number => text
            .parse::<i64>()
            .map(|value| Value::Number(value.into()))
            .map_err(|_| {
                RouterError::invalid_field(
                    field,
                    format!("`{field}` must be an integer, got {text:?}"),
                )
            }),
    }
}

/// Extracts one annotated op's `Args` from the request: percent-decoded path params, query
/// parameters coerced by field kind, and the JSON body object. Bodies are capped at
/// `body_limit_bytes` (413 `payload_too_large`, D115); a non-empty POST/PUT/DELETE body
/// requires `Content-Type: application/json` (415 `unsupported_media_type` otherwise,
/// D203) while an empty body needs no Content-Type; any other extraction failure is a 400
/// `invalid_request`.
pub async fn extract_args<T: DeserializeOwned>(
    request: Request,
    template: &str,
    method: &str,
    fields: &[ArgField],
    body_limit_bytes: usize,
) -> Result<T, RouterError> {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or_default().to_string();
    let params = path_matches(template, &path)
        .ok_or_else(|| RouterError::new(ErrorKind::InvalidRequest, "path does not match"))?;
    let query_map = parse_query(&query);
    let body_bytes = axum::body::to_bytes(body, body_limit_bytes)
        .await
        .map_err(|_| {
            RouterError::new(
                ErrorKind::PayloadTooLarge,
                format!("request body exceeds {body_limit_bytes} bytes"),
            )
        })?;
    if matches!(method, "POST" | "PUT" | "DELETE") && !body_bytes.is_empty() {
        let content_type = parts
            .headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let media_type = content_type.split(';').next().unwrap_or("").trim();
        if !media_type.eq_ignore_ascii_case("application/json") {
            return Err(RouterError::new(
                ErrorKind::UnsupportedMediaType,
                "admin requests with a body must use Content-Type: application/json",
            ));
        }
    }
    let body_json: Option<Value> = if body_bytes.is_empty() {
        None
    } else {
        Some(serde_json::from_slice(&body_bytes).map_err(|error| {
            RouterError::new(
                ErrorKind::InvalidRequest,
                format!("request body is not valid JSON: {error}"),
            )
            .with_hint("check for a trailing comma, single quotes or a missing quote")
            .with_docs(RouterError::DOCS_USAGE)
        })?)
    };

    let mut map = serde_json::Map::new();
    for field in fields {
        let source = match field.source {
            ArgSource::Default => {
                if method == "GET" || method == "DELETE" {
                    ArgSource::Query
                } else {
                    ArgSource::Body
                }
            }
            other => other,
        };
        match source {
            ArgSource::Path => {
                let value = params
                    .iter()
                    .find(|(name, _)| name == field.name)
                    .map(|(_, value)| value.clone())
                    .ok_or_else(|| {
                        RouterError::invalid_field(
                            field.name,
                            format!("missing path parameter `{}`", field.name),
                        )
                    })?;
                map.insert(field.name.to_string(), Value::String(value));
            }
            ArgSource::Query => match query_map.get(field.name) {
                Some(text) => {
                    let value = coerce(text, field.kind, field.name)?;
                    map.insert(field.name.to_string(), value);
                }
                None => {
                    if !field.optional {
                        return Err(RouterError::invalid_field(
                            field.name,
                            format!("missing query parameter `{}`", field.name),
                        ));
                    }
                }
            },
            ArgSource::Body => {
                let value = body_json.as_ref().and_then(|body| body.get(field.name));
                match value {
                    Some(value) => {
                        map.insert(field.name.to_string(), value.clone());
                    }
                    None => {
                        if !field.optional {
                            let error = RouterError::invalid_field(
                                field.name,
                                format!("missing body field `{}`", field.name),
                            );
                            return Err(if field.name == "value" {
                                error
                                    .with_hint(
                                        "send {\"value\": \"<string>\"}, or {\"value\": null} to clear it",
                                    )
                                    .with_example("{\"value\": \"sk-…\"}")
                            } else {
                                error.with_hint(
                                    "send the admin op's JSON body (see spec/data-shapes.md §6 or the admin UI)",
                                )
                            });
                        }
                    }
                }
            }
            ArgSource::Default => unreachable!(),
        }
    }

    let text = serde_json::to_string(&Value::Object(map))
        .map_err(|error| RouterError::new(ErrorKind::Internal, error.to_string()))?;
    let mut deserializer = serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize::<_, T>(&mut deserializer).map_err(|error| {
        let path = error.path().to_string();
        let message = if path.is_empty() || path == "." {
            format!("invalid admin request: {}", error.inner())
        } else {
            format!("invalid admin request: {path}: {}", error.inner())
        };
        RouterError::new(ErrorKind::InvalidRequest, message)
            .with_hint("send the admin op's JSON body (see spec/data-shapes.md §6 or the admin UI)")
            .with_docs(RouterError::DOCS_USAGE)
    })
}

/// `Ok(Output)` → 200 JSON body; `Err(RouterError)` → its admin envelope and status.
pub fn result_response<T: Serialize>(result: Result<T, RouterError>) -> Response {
    result_response_with_status(result, 200)
}

/// `Ok(Output)` → `ok_status` JSON body (`#[admin_op(status = 202)]`); `Err(RouterError)`
/// → its admin envelope and status.
pub fn result_response_with_status<T: Serialize>(
    result: Result<T, RouterError>,
    ok_status: u16,
) -> Response {
    match result {
        Ok(output) => match serde_json::to_value(output) {
            Ok(value) => {
                let status = StatusCode::from_u16(ok_status).unwrap_or(StatusCode::OK);
                (status, axum::Json(value)).into_response()
            }
            Err(error) => error_response(&RouterError::new(ErrorKind::Internal, error.to_string())),
        },
        Err(error) => error_response(&error),
    }
}

/// The admin error envelope with the error's HTTP status (data-shapes §4).
pub fn error_response(error: &RouterError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, axum::Json(error.admin_envelope())).into_response()
}
