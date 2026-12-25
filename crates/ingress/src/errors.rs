//! Data-plane response helpers: request id header and the OpenAI error envelope
//! (data-shapes §4, D68, D105).

use atomic_router_shared::error::RouterError;
use atomic_router_shared::surface::WireFormat;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

pub const REQUEST_ID_HEADER: &str = "x-request-id";
/// The provider/plugin attribution header on upstream pass-through errors (D203).
pub const PROVIDER_HEADER: &str = "x-atomic-router-provider";

/// Adds the `X-Request-Id` header to a response (allocated for every data-plane request).
pub fn with_request_id(mut response: Response, request_id: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(request_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }
    response
}

/// Adds `X-Atomic-Router-Provider: <plugin_id>` when the error carries
/// `details.provider` (an upstream pass-through error, D203).
pub fn with_provider_header(mut response: Response, error: &RouterError) -> Response {
    if let Some(provider) = error
        .details
        .as_ref()
        .and_then(|details| details.get("provider"))
        .and_then(serde_json::Value::as_str)
        && let Ok(value) = HeaderValue::from_str(provider)
    {
        response
            .headers_mut()
            .insert(HeaderName::from_static(PROVIDER_HEADER), value);
    }
    response
}

/// The OpenAI data-plane error response for a router error.
pub fn error_response(error: &RouterError, request_id: &str) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = atomic_router_translation::error_body(WireFormat::OpenaiChat, error);
    let response = with_request_id((status, axum::Json(body)).into_response(), request_id);
    with_provider_header(response, error)
}

/// A 200 JSON response with the request id header.
pub fn json_ok(body: Value, request_id: &str) -> Response {
    with_request_id(
        (StatusCode::OK, axum::Json(body)).into_response(),
        request_id,
    )
}
