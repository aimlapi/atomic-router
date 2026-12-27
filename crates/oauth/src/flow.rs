//! OAuth wire primitives: callback query parsing, authorization URL building, token form
//! encoding, client authentication, and bounded/no-redirect HTTP (D271).

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use url::Url;

/// HTTP timeout for every OAuth manager request (D271).
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
/// Response body cap for every OAuth manager request (D271).
pub const HTTP_BODY_CAP: usize = 256 * 1024;
/// Pending flow retention before pruning (1 h, D271).
pub const FLOW_PRUNE_MS: i64 = 3_600_000;

/// Query parameters of an OAuth redirect/callback URL (RFC 6749 §4.1.2, RFC 9207).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallbackParams {
    pub code: Option<String>,
    pub state: Option<String>,
    pub iss: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
    /// Duplicate `code`/`state` query key rejected (`invalid_request`, D300).
    pub invalid_request: Option<String>,
}

/// Parses an OAuth redirect URL or raw query string (`code`, `state`, `iss`, `error`,
/// `error_description`; percent-decoded, `+` as space).
pub fn parse_callback(input: &str) -> CallbackParams {
    let query = match input.split_once('?') {
        Some((_, query)) => query,
        None => input.trim_start_matches('?'),
    };
    let query = query.split('#').next().unwrap_or(query);
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    // D300: a duplicate `code` or `state` key is ambiguous → `invalid_request`.
    let mut invalid_request: Option<String> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(key);
        if matches!(key.as_str(), "code" | "state") && map.contains_key(&key) {
            invalid_request.get_or_insert_with(|| key.clone());
        }
        map.insert(key, percent_decode(value));
    }
    let take = |key: &str| map.get(key).cloned().filter(|value| !value.is_empty());
    CallbackParams {
        code: take("code"),
        state: take("state"),
        iss: take("iss"),
        error: take("error"),
        error_description: take("error_description"),
        invalid_request,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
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
            b'+' => {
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

/// Form-encodes `(key, value)` pairs.
pub fn encode_form(pairs: &[(String, String)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        serializer.append_pair(key, value);
    }
    serializer.finish()
}

/// RFC 6749 §2.3.1 form-encoding of a client id/secret for HTTP Basic.
fn basic_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// Applies the descriptor's `client_auth` to a token/revocation request: form field
/// (`client_secret_post`) or HTTP Basic (`client_secret_basic`).
pub fn apply_client_auth(
    form: &mut Vec<(String, String)>,
    headers: &mut Vec<(String, String)>,
    client_id: &str,
    client_secret: Option<&str>,
    client_auth: &str,
) {
    let Some(secret) = client_secret.filter(|secret| !secret.is_empty()) else {
        return;
    };
    match client_auth {
        "client_secret_post" => form.push(("client_secret".to_string(), secret.to_string())),
        "client_secret_basic" => {
            let raw = format!("{}:{}", basic_encode(client_id), basic_encode(secret));
            headers.push((
                "authorization".to_string(),
                format!("Basic {}", STANDARD.encode(raw)),
            ));
        }
        _ => {}
    }
}

/// Builds the authorization URL with query parameters in a stable order: `response_type`,
/// `client_id`, `redirect_uri`, `scope`, `state`, `code_challenge`,
/// `code_challenge_method=S256`, `resource` when set, then `extra_authorize_params`.
#[allow(clippy::too_many_arguments)]
pub fn authorization_url(
    authorization_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    state: &str,
    code_challenge: &str,
    resource: Option<&str>,
    extra: &[(String, String)],
) -> Result<String, String> {
    let mut url = Url::parse(authorization_endpoint).map_err(|error| error.to_string())?;
    let mut pairs: Vec<(String, String)> = vec![
        ("response_type".to_string(), "code".to_string()),
        ("client_id".to_string(), client_id.to_string()),
        ("redirect_uri".to_string(), redirect_uri.to_string()),
    ];
    if !scope.is_empty() {
        pairs.push(("scope".to_string(), scope.to_string()));
    }
    pairs.push(("state".to_string(), state.to_string()));
    pairs.push(("code_challenge".to_string(), code_challenge.to_string()));
    pairs.push(("code_challenge_method".to_string(), "S256".to_string()));
    if let Some(resource) = resource.filter(|resource| !resource.is_empty()) {
        pairs.push(("resource".to_string(), resource.to_string()));
    }
    for (key, value) in extra {
        pairs.push((key.clone(), value.clone()));
    }
    // Preserve any query already present on the endpoint, appending our parameters.
    let mut query = url.query().unwrap_or("").to_string();
    let encoded = encode_form(&pairs);
    if query.is_empty() {
        query = encoded;
    } else if !encoded.is_empty() {
        query.push('&');
        query.push_str(&encoded);
    }
    url.set_query(Some(&query));
    Ok(url.to_string())
}

/// Token endpoint response (success or OAuth error shape).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenResponse {
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_description: Option<String>,
}

/// Maximum accepted length for a token string (access/refresh).
pub const MAX_TOKEN_BYTES: usize = 16 * 1024;
/// Maximum accepted length for a scope string.
pub const MAX_SCOPE_BYTES: usize = 8 * 1024;

fn bound_string(value: &mut Option<String>, max: usize) {
    if let Some(text) = value
        && text.len() > max
    {
        let mut end = max;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

impl TokenResponse {
    /// Caps hostile/unbounded AS strings at parse time (S8).
    pub fn bound(&mut self) {
        bound_string(&mut self.access_token, MAX_TOKEN_BYTES);
        bound_string(&mut self.refresh_token, MAX_TOKEN_BYTES);
        bound_string(&mut self.scope, MAX_SCOPE_BYTES);
        bound_string(&mut self.token_type, 64);
        bound_string(&mut self.error, 256);
        bound_string(&mut self.error_description, 1024);
    }
}

/// Device authorization response (RFC 8628 §3.2).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceAuthorization {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub interval: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_description: Option<String>,
}

impl DeviceAuthorization {
    /// Caps hostile/unbounded AS strings at parse time (S8).
    pub fn bound(&mut self) {
        fn cap(text: &mut String, max: usize) {
            if text.len() > max {
                let mut end = max;
                while end > 0 && !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
            }
        }
        cap(&mut self.device_code, MAX_TOKEN_BYTES);
        cap(&mut self.user_code, 512);
        cap(&mut self.verification_uri, 4096);
        bound_string(&mut self.verification_uri_complete, 4096);
        bound_string(&mut self.error, 256);
        bound_string(&mut self.error_description, 1024);
    }
}

/// Clamps a token lifetime in seconds to 0..=1 year and computes `expires_at` with
/// saturating arithmetic (S8).
pub fn expires_at_from(now_ms: i64, seconds: Option<i64>) -> Option<i64> {
    seconds.map(|seconds| {
        now_ms.saturating_add(seconds.clamp(0, 365 * 24 * 3600).saturating_mul(1000))
    })
}

/// Default lifetime of a refreshable grant whose token response omits `expires_in`
/// (1 h, D300): without it the token would never be refreshed.
pub const DEFAULT_REFRESHABLE_EXPIRES_IN_S: i64 = 3_600;

/// `expires_at` for a grant: an explicit `expires_in` (clamped), else a 1 h expiry when
/// the grant is refreshable (D300), else `None`.
pub fn grant_expires_at(now_ms: i64, expires_in: Option<i64>, refreshable: bool) -> Option<i64> {
    expires_at_from(now_ms, expires_in).or_else(|| {
        refreshable.then(|| now_ms.saturating_add(DEFAULT_REFRESHABLE_EXPIRES_IN_S * 1000))
    })
}

/// Truncates and flattens an error string for `last_error` (≤ 512 chars, no newlines).
pub fn sanitize_error(message: &str) -> String {
    let flat: String = message
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let trimmed = flat.trim();
    let mut out: String = trimmed.chars().take(512).collect();
    if trimmed.chars().count() > 512 {
        out.pop();
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_encodes_all_parameters() {
        let url = authorization_url(
            "https://auth.example.test/oauth/authorize",
            "client 1",
            "http://127.0.0.1:8789/oauth/callback",
            "mail.read mail.send",
            "state-1",
            "challenge-1",
            Some("https://mcp.example.test/mcp"),
            &[("prompt".to_string(), "consent".to_string())],
        )
        .expect("url");
        let parsed = Url::parse(&url).expect("parse");
        let query: std::collections::HashMap<String, String> =
            parsed.query_pairs().into_owned().collect();
        assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(query.get("client_id").map(String::as_str), Some("client 1"));
        assert_eq!(
            query.get("redirect_uri").map(String::as_str),
            Some("http://127.0.0.1:8789/oauth/callback")
        );
        assert_eq!(
            query.get("scope").map(String::as_str),
            Some("mail.read mail.send")
        );
        assert_eq!(query.get("state").map(String::as_str), Some("state-1"));
        assert_eq!(
            query.get("code_challenge").map(String::as_str),
            Some("challenge-1")
        );
        assert_eq!(
            query.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            query.get("resource").map(String::as_str),
            Some("https://mcp.example.test/mcp")
        );
        assert_eq!(query.get("prompt").map(String::as_str), Some("consent"));
        assert!(url.contains("resource=https%3A%2F%2Fmcp.example.test%2Fmcp"));
    }

    #[test]
    fn callback_parser_reads_code_state_iss_and_errors() {
        let params = parse_callback(
            "http://127.0.0.1:9/oauth/callback?code=abc%2Fdef&state=s%201&iss=https%3A%2F%2Fauth.example.test",
        );
        assert_eq!(params.code.as_deref(), Some("abc/def"));
        assert_eq!(params.state.as_deref(), Some("s 1"));
        assert_eq!(params.iss.as_deref(), Some("https://auth.example.test"));
        assert!(params.error.is_none());

        let params = parse_callback(
            "?error=access_denied&error_description=The+user+denied+access&state=st",
        );
        assert_eq!(params.error.as_deref(), Some("access_denied"));
        assert_eq!(
            params.error_description.as_deref(),
            Some("The user denied access")
        );
        assert_eq!(params.state.as_deref(), Some("st"));
        assert!(params.invalid_request.is_none());
        let empty = parse_callback("");
        assert!(empty.code.is_none());
        assert!(empty.invalid_request.is_none());

        // D300: duplicate code/state keys are rejected; + stays a space.
        let dup_code = parse_callback("code=a&code=b&state=s");
        assert_eq!(dup_code.invalid_request.as_deref(), Some("code"));
        let dup_state = parse_callback("code=a&state=s1&state=s2");
        assert_eq!(dup_state.invalid_request.as_deref(), Some("state"));
        let dup_iss = parse_callback("code=a&state=s&iss=i1&iss=i2");
        assert!(dup_iss.invalid_request.is_none());
        assert_eq!(
            parse_callback("error_description=a+b")
                .error_description
                .as_deref(),
            Some("a b")
        );
    }

    #[test]
    fn grant_expires_at_defaults_to_one_hour_only_when_refreshable() {
        let now = 1_000_000i64;
        assert_eq!(grant_expires_at(now, None, false), None);
        assert_eq!(grant_expires_at(now, None, true), Some(now + 3_600_000));
        assert_eq!(grant_expires_at(now, Some(60), false), Some(now + 60_000));
        assert_eq!(grant_expires_at(now, Some(0), true), Some(now));
    }

    #[test]
    fn client_auth_applies_post_and_basic() {
        let mut form = vec![("grant_type".to_string(), "authorization_code".to_string())];
        let mut headers = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            "id",
            Some("secret"),
            "client_secret_post",
        );
        assert_eq!(
            form.last(),
            Some(&("client_secret".to_string(), "secret".to_string()))
        );
        assert!(headers.is_empty());

        let mut form = Vec::new();
        apply_client_auth(
            &mut form,
            &mut headers,
            "id",
            Some("secret"),
            "client_secret_basic",
        );
        assert!(form.is_empty());
        let header = &headers[0].1;
        let encoded = header.strip_prefix("Basic ").expect("basic");
        let decoded = STANDARD.decode(encoded).expect("base64");
        assert_eq!(String::from_utf8(decoded).unwrap(), "id:secret");

        let mut form = Vec::new();
        let mut headers = Vec::new();
        apply_client_auth(&mut form, &mut headers, "id", None, "none");
        assert!(form.is_empty() && headers.is_empty());
    }

    #[test]
    fn sanitize_error_is_bounded_and_flat() {
        let long = format!("line one\nline two {}", "x".repeat(600));
        let sanitized = sanitize_error(&long);
        assert!(sanitized.chars().count() <= 512);
        assert!(!sanitized.contains('\n'));
    }
}
