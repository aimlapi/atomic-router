//! Opt-in data-plane hardening (D136): presented-token extraction, a per-token fixed-window
//! rate limiter and CORS header helpers. With the default empty config the data plane stays
//! any-key and sends no CORS headers (D15).

use std::collections::HashMap;

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// Presented data-plane token: `Authorization: Bearer <token>`, else `x-api-key`.
pub fn presented_token(headers: &HeaderMap) -> Option<String> {
    if let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    {
        return Some(token.to_string());
    }
    headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// Fixed one-minute window counter keyed by token ("anonymous" when no token was presented).
#[derive(Debug, Default)]
pub struct RateLimiter {
    window: i64,
    counts: HashMap<String, u64>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts one request for `key` in the current minute; `Err(retry_after_s)` when
    /// `limit` is exceeded, with the seconds until the next fixed window starts (D203).
    pub fn check(&mut self, key: &str, limit: u64, now_ms: i64) -> Result<(), u64> {
        let window = now_ms.div_euclid(60_000);
        if window != self.window {
            self.window = window;
            self.counts.clear();
        }
        let count = self.counts.entry(key.to_string()).or_insert(0);
        if *count >= limit {
            let window_end_ms = (window + 1) * 60_000;
            let remaining_ms = (window_end_ms - now_ms).max(1);
            Err(((remaining_ms + 999) / 1000).max(1) as u64)
        } else {
            *count += 1;
            Ok(())
        }
    }
}

/// The `Access-Control-Allow-Origin` value for `origin` when it matches the configured
/// origins (`"*"` matches everything and is echoed as `*`).
pub fn cors_value(allowed_origins: &[String], origin: Option<&str>) -> Option<String> {
    let origin = origin?;
    if allowed_origins.iter().any(|allowed| allowed == "*") {
        return Some("*".to_string());
    }
    allowed_origins
        .iter()
        .find(|allowed| allowed.as_str() == origin)
        .map(|_| origin.to_string())
}

/// Adds CORS response headers when an `Origin` matches the configured allowlist.
pub fn with_cors(
    allowed_origins: &[String],
    origin: Option<&str>,
    mut response: Response,
) -> Response {
    if allowed_origins.is_empty() {
        return response;
    }
    if let Some(value) = cors_value(allowed_origins, origin)
        && let Ok(value) = HeaderValue::from_str(&value)
    {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
}

/// CORS preflight response (`204`): headers only when the origin matches the allowlist.
pub fn preflight(allowed_origins: &[String], origin: Option<&str>) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "authorization, content-type, anthropic-version, x-api-key, mcp-protocol-version",
        ),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(value) = cors_value(allowed_origins, origin)
        && let Ok(value) = HeaderValue::from_str(&value)
    {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_counts_per_key_and_window() {
        let mut limiter = RateLimiter::new();
        assert!(limiter.check("a", 2, 0).is_ok());
        assert!(limiter.check("a", 2, 1).is_ok());
        assert_eq!(limiter.check("a", 2, 2), Err(60));
        assert!(limiter.check("b", 2, 2).is_ok());
        assert!(limiter.check("a", 2, 60_000).is_ok());
        assert_eq!(limiter.check("a", 1, 60_500), Err(60));
        assert_eq!(limiter.check("c", 0, 60_500), Err(60));
    }

    #[test]
    fn cors_matching() {
        let allowed = vec!["https://app.example".to_string()];
        assert_eq!(
            cors_value(&allowed, Some("https://app.example")).as_deref(),
            Some("https://app.example")
        );
        assert_eq!(cors_value(&allowed, Some("https://evil.example")), None);
        assert_eq!(cors_value(&allowed, None), None);
        let any = vec!["*".to_string()];
        assert_eq!(
            cors_value(&any, Some("https://evil.example")).as_deref(),
            Some("*")
        );
    }
}
