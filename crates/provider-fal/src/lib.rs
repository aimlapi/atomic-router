//! fal.ai provider module (`fal`) for atomic-router (D126).
//!
//! Media entries only (kind `media`), invoked through the opaque envelope
//! (`atomic-router.opaque.request/v1`). Each generate entry submits to the fal Queue API
//! (`POST {base_url}/{endpoint_id}`), keeps the returned `status_url`/`response_url`
//! verbatim, polls `status_url` until HTTP 200 and `status == "COMPLETED"` within the
//! media budget, then fetches `response_url` for the model output (D126). `video_get` is a
//! free read by request id. `describe()` is static (D119): no fal API call at describe,
//! install or request time. Prices are static per-entry estimates from the fal pricing
//! snapshot (`/v1/models/pricing`, 2026-12-24) and the pricing-estimate probe (D126).

mod opaque;
mod schemas;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.2.0";
const DEFAULT_BASE_URL: &str = "https://queue.fal.run";
const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";
const DEFAULT_START_TIMEOUT_S: f64 = 30.0;
const MAX_START_TIMEOUT_S: f64 = 3600.0;
const DEFAULT_POLL_MS: f64 = 1000.0;
const MIN_POLL_MS: f64 = 50.0;
const MAX_POLL_MS: f64 = 10_000.0;

fn price_rules(rules: &[(&str, f64, f64)]) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: rules
            .iter()
            .map(|(measure, rate, per)| PriceRule {
                measure: (*measure).to_string(),
                rate: *rate,
                per: *per,
            })
            .collect(),
    }
}

fn setting(
    name: &str,
    kind: SettingKind,
    required: bool,
    default: Option<&str>,
    description: &str,
) -> Setting {
    Setting {
        name: name.to_string(),
        kind,
        required,
        default: default.map(str::to_string),
        description: Some(description.to_string()),
    }
}

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: opaque::entries(),
        skills: vec![],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "fal.ai API key (Authorization: Key <key>)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "fal queue base URL (POST {base_url}/{endpoint_id})",
            ),
            setting(
                "start_timeout_s",
                SettingKind::Number,
                false,
                Some("30"),
                "X-Fal-Request-Start-Timeout header in seconds (> 0, at most 3600)",
            ),
            setting(
                "poll_ms",
                SettingKind::Number,
                false,
                Some("1000"),
                "Queue status poll interval in milliseconds (50-10000; backs off x1.5 to max(poll_ms, 2000) ms)",
            ),
        ],
        hosts: vec!["queue.fal.run".to_string()],
        dependencies: vec![],
        catalog_ttl_s: 0,
    }
}

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn setting_nonempty(name: &str) -> Option<String> {
    host_api::get_setting(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn valid_http_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.chars().any(char::is_whitespace) {
        return false;
    }
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    if hostport.is_empty() {
        return false;
    }
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((host, _)) => host,
            None => return false,
        }
    } else if let Some((host, port)) = hostport.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        host
    } else {
        hostport
    };
    !host.is_empty()
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// Parses a present numeric setting; absent or blank is `None`.
fn parse_number_setting(name: &str, raw: Option<&str>) -> Result<Option<f64>, ProviderError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: f64 = trimmed
        .parse()
        .map_err(|_| provider_error(400, "invalid_setting", format!("{name} must be a number")))?;
    if !value.is_finite() {
        return Err(provider_error(
            400,
            "invalid_setting",
            format!("{name} must be a finite number"),
        ));
    }
    Ok(Some(value))
}

/// Validates the settings `install()` sees. Absent values are tolerated (D87); a present
/// empty `api_key`, a non-http(s) `base_url`, or an out-of-range `start_timeout_s` /
/// `poll_ms` is `invalid_setting`.
fn validate_settings(
    api_key: Option<&str>,
    base_url: Option<&str>,
    start_timeout_s: Option<&str>,
    poll_ms: Option<&str>,
) -> Result<(), ProviderError> {
    if let Some(api_key) = api_key
        && api_key.trim().is_empty()
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "api_key must not be empty",
        ));
    }
    if let Some(base_url) = base_url {
        let trimmed = base_url.trim();
        if trimmed.is_empty() || !valid_http_url(trimmed) {
            return Err(provider_error(
                400,
                "invalid_setting",
                "base_url must be an http(s) URL",
            ));
        }
    }
    if let Some(value) = parse_number_setting("start_timeout_s", start_timeout_s)?
        && !(value > 0.0 && value <= MAX_START_TIMEOUT_S)
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "start_timeout_s must be greater than 0 and at most 3600",
        ));
    }
    if let Some(value) = parse_number_setting("poll_ms", poll_ms)?
        && !(MIN_POLL_MS..=MAX_POLL_MS).contains(&value)
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "poll_ms must be between 50 and 10000",
        ));
    }
    Ok(())
}

fn invoke_number_setting(
    name: &str,
    default: f64,
    valid: impl Fn(f64) -> bool,
    rule: &str,
) -> Result<f64, ProviderError> {
    let raw = host_api::get_setting(name);
    let value = parse_number_setting(name, raw.as_deref())?.unwrap_or(default);
    if !valid(value) {
        return Err(provider_error(
            400,
            "invalid_setting",
            format!("{name} must be {rule}"),
        ));
    }
    Ok(value)
}

/// Formats a seconds value for `X-Fal-Request-Start-Timeout` (`30`, `1.5`).
pub(crate) fn format_seconds(value: f64) -> String {
    if value.fract() == 0.0 {
        return format!("{}", value as u64);
    }
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(crate) fn request_headers(
    api_key: &str,
    accept: &str,
    content_type: Option<&str>,
    start_timeout_s: Option<f64>,
) -> Vec<(String, String)> {
    let mut headers = vec![
        ("authorization".to_string(), format!("Key {api_key}")),
        ("accept".to_string(), accept.to_string()),
    ];
    if let Some(content_type) = content_type {
        headers.push(("content-type".to_string(), content_type.to_string()));
    }
    if let Some(seconds) = start_timeout_s {
        headers.push((
            "x-fal-request-start-timeout".to_string(),
            format_seconds(seconds),
        ));
    }
    headers
}

fn fetch(request: host_api::HttpRequest) -> Result<host_api::HttpResponse, ProviderError> {
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn http_get_json(url: &str, api_key: &str) -> Result<host_api::HttpResponse, ProviderError> {
    fetch(host_api::HttpRequest {
        method: "GET".to_string(),
        url: url.to_string(),
        headers: request_headers(api_key, "application/json", None, None),
        body: None,
    })
}

fn parse_envelope(
    payload: &[u8],
    schema: &str,
    surface: &str,
) -> Result<Map<String, Value>, ProviderError> {
    let value: Value = serde_json::from_slice(payload).map_err(|error| {
        provider_error(
            400,
            "invalid_request",
            format!("invalid {surface} payload: {error}"),
        )
    })?;
    let request = value.as_object().ok_or_else(|| {
        provider_error(
            400,
            "invalid_request",
            format!("{surface} payload must be a JSON object"),
        )
    })?;
    match request.get("schema").and_then(Value::as_str) {
        Some(found) if found == schema => Ok(request.clone()),
        Some(other) => Err(provider_error(
            400,
            "invalid_request",
            format!("{surface} payload schema is `{other}`"),
        )),
        None => Err(provider_error(
            400,
            "invalid_request",
            format!("{surface} payload has no schema"),
        )),
    }
}

fn parse_json_body(body: &[u8]) -> Result<Value, ProviderError> {
    serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("upstream returned invalid JSON: {error}"),
        )
    })
}

fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

/// Percent-encodes a URL query/path segment (unreserved `[A-Za-z0-9-._~]` kept).
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let c = byte as char;
        if c.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn sleep_ms(ms: u64) {
    atomic_router_provider_sdk::wasi::clocks::monotonic_clock::wait_for(
        ms.saturating_mul(1_000_000),
    )
    .await;
}

fn extract_error(value: &Value) -> (String, String) {
    let mut code = "upstream_error".to_string();
    let mut message = String::new();
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        match error {
            Value::Object(object) => {
                if let Some(found) = object
                    .get("code")
                    .and_then(Value::as_str)
                    .filter(|code| !code.is_empty())
                {
                    code = found.to_string();
                } else if let Some(found) = object
                    .get("type")
                    .and_then(Value::as_str)
                    .filter(|kind| !kind.is_empty())
                {
                    code = found.to_string();
                }
                if let Some(found) = object
                    .get("message")
                    .and_then(Value::as_str)
                    .filter(|message| !message.is_empty())
                {
                    message = found.to_string();
                } else if let Some(found) = object
                    .get("detail")
                    .and_then(Value::as_str)
                    .filter(|detail| !detail.is_empty())
                {
                    message = found.to_string();
                }
            }
            Value::String(text) if !text.is_empty() => message = text.clone(),
            _ => {}
        }
    }
    if let Some(found) = value
        .get("error_type")
        .and_then(Value::as_str)
        .filter(|kind| !kind.is_empty())
    {
        code = found.to_string();
    }
    if message.is_empty() {
        match value.get("detail") {
            Some(Value::String(text)) if !text.is_empty() => message = text.clone(),
            Some(Value::Array(items)) => {
                let parts: Vec<String> = items
                    .iter()
                    .filter_map(|item| {
                        item.get("msg")
                            .and_then(Value::as_str)
                            .or_else(|| item.get("detail").and_then(Value::as_str))
                            .or_else(|| item.as_str())
                    })
                    .map(str::to_string)
                    .collect();
                if !parts.is_empty() {
                    message = parts.join("; ");
                }
                if code == "upstream_error"
                    && let Some(found) = items
                        .first()
                        .and_then(|item| item.get("type"))
                        .and_then(Value::as_str)
                        .filter(|kind| !kind.is_empty())
                {
                    code = found.to_string();
                }
            }
            _ => {}
        }
    }
    if message.is_empty()
        && let Some(found) = value
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
    {
        message = found.to_string();
    }
    if value.get("status").and_then(Value::as_str) == Some("NOT_FOUND") {
        if code == "upstream_error" {
            code = "not_found".to_string();
        }
        if message.is_empty() {
            message = "fal request not found".to_string();
        }
    }
    if message.is_empty() {
        message = "upstream error".to_string();
    }
    (code, truncate(&message, 500))
}

fn upstream_http_error(status: u16, body: &[u8]) -> ProviderError {
    let mut code = "upstream_error".to_string();
    let mut message = String::new();
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        let (found_code, found_message) = extract_error(&value);
        if found_code != "upstream_error" {
            code = found_code;
        }
        if found_message != "upstream error" {
            message = found_message;
        }
    }
    if message.is_empty() {
        let text = String::from_utf8_lossy(body).trim().to_string();
        message = if text.is_empty() {
            format!("upstream returned HTTP {status}")
        } else {
            truncate(&text, 500)
        };
    }
    ProviderError {
        status,
        code,
        message,
    }
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let api_key = host_api::get_setting("api_key");
        let base_url = host_api::get_setting("base_url");
        let start_timeout_s = host_api::get_setting("start_timeout_s");
        let poll_ms = host_api::get_setting("poll_ms");
        validate_settings(
            api_key.as_deref(),
            base_url.as_deref(),
            start_timeout_s.as_deref(),
            poll_ms.as_deref(),
        )?;
        if api_key.is_none() {
            host_api::log(
                host_api::LogLevel::Warn,
                "fal: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        match call.surface {
            Surface::Media => {}
            _ => {
                return Err(provider_error(
                    400,
                    "unsupported_surface",
                    "fal supports media entries only",
                ));
            }
        }
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let start_timeout_s = invoke_number_setting(
            "start_timeout_s",
            DEFAULT_START_TIMEOUT_S,
            |value| value > 0.0 && value <= MAX_START_TIMEOUT_S,
            "greater than 0 and at most 3600",
        )?;
        let poll_ms = invoke_number_setting(
            "poll_ms",
            DEFAULT_POLL_MS,
            |value| (MIN_POLL_MS..=MAX_POLL_MS).contains(&value),
            "between 50 and 10000",
        )?
        .round() as u64;
        let settings = opaque::QueueSettings {
            start_timeout_s,
            poll_ms,
        };
        opaque::opaque(&call, &api_key, &base_url, &settings).await
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_has_settings_entries_and_hosts() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert!(descriptor.models.is_empty());
        assert!(descriptor.skills.is_empty());
        assert_eq!(descriptor.hosts, vec!["queue.fal.run".to_string()]);
        assert_eq!(descriptor.settings.len(), 4);
        assert_eq!(descriptor.settings[0].name, "api_key");
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert_eq!(descriptor.settings[0].default, None);
        assert_eq!(descriptor.settings[1].name, "base_url");
        assert_eq!(descriptor.settings[1].kind, SettingKind::Url);
        assert!(!descriptor.settings[1].required);
        assert_eq!(
            descriptor.settings[1].default.as_deref(),
            Some(DEFAULT_BASE_URL)
        );
        assert_eq!(descriptor.settings[2].name, "start_timeout_s");
        assert_eq!(descriptor.settings[2].kind, SettingKind::Number);
        assert!(!descriptor.settings[2].required);
        assert_eq!(descriptor.settings[2].default.as_deref(), Some("30"));
        assert_eq!(descriptor.settings[3].name, "poll_ms");
        assert_eq!(descriptor.settings[3].kind, SettingKind::Number);
        assert!(!descriptor.settings[3].required);
        assert_eq!(descriptor.settings[3].default.as_deref(), Some("1000"));
    }

    #[test]
    fn settings_validation_accepts_defaults_and_rejects_bad_values() {
        assert!(validate_settings(None, None, None, None).is_ok());
        assert!(
            validate_settings(
                Some("key"),
                Some(DEFAULT_BASE_URL),
                Some("30"),
                Some("1000")
            )
            .is_ok()
        );
        assert!(
            validate_settings(
                Some("key"),
                Some("http://127.0.0.1:8080"),
                Some("1.5"),
                Some("50")
            )
            .is_ok()
        );
        assert!(validate_settings(Some("  "), None, None, None).is_err());
        assert_eq!(
            validate_settings(Some(""), None, None, None)
                .expect_err("empty key")
                .code,
            "invalid_setting"
        );
        for bad in ["", "ftp://x", "https://", "not a url"] {
            assert_eq!(
                validate_settings(None, Some(bad), None, None)
                    .expect_err("bad base")
                    .code,
                "invalid_setting"
            );
        }
        for bad in ["abc", "0", "-1", "3601", "inf"] {
            assert_eq!(
                validate_settings(None, None, Some(bad), None)
                    .expect_err("bad start timeout")
                    .code,
                "invalid_setting",
                "{bad}"
            );
        }
        for bad in ["abc", "49", "10001", "-5"] {
            assert_eq!(
                validate_settings(None, None, None, Some(bad))
                    .expect_err("bad poll")
                    .code,
                "invalid_setting",
                "{bad}"
            );
        }
    }

    #[test]
    fn request_headers_carry_key_and_start_timeout() {
        let headers = request_headers(
            "secret",
            "application/json",
            Some("application/json"),
            Some(30.0),
        );
        assert!(headers.contains(&("authorization".to_string(), "Key secret".to_string())));
        assert!(headers.contains(&("accept".to_string(), "application/json".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
        assert!(headers.contains(&("x-fal-request-start-timeout".to_string(), "30".to_string())));
        let headers = request_headers("secret", "application/json", None, None);
        assert!(!headers.iter().any(|(name, _)| name == "content-type"));
        assert!(
            !headers
                .iter()
                .any(|(name, _)| name == "x-fal-request-start-timeout")
        );
        assert_eq!(format_seconds(30.0), "30");
        assert_eq!(format_seconds(1.5), "1.5");
        assert_eq!(format_seconds(0.25), "0.25");
    }

    #[test]
    fn http_error_mapping_understands_fal_shapes() {
        let error = upstream_http_error(
            422,
            br#"{"detail":[{"loc":["body","prompt"],"msg":"Field required","type":"missing"}]}"#,
        );
        assert_eq!(error.status, 422);
        assert_eq!(error.code, "missing");
        assert_eq!(error.message, "Field required");

        let error = upstream_http_error(
            500,
            br#"{"detail":"runner failed","error_type":"runner_server_error"}"#,
        );
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "runner_server_error");
        assert_eq!(error.message, "runner failed");

        let error = upstream_http_error(404, br#"{"status":"NOT_FOUND"}"#);
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "not_found");

        let error = upstream_http_error(401, br#"{"detail":"Invalid API key"}"#);
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "Invalid API key");

        let error = upstream_http_error(503, b"");
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("503"));
    }

    #[test]
    fn parse_number_setting_handles_absent_blank_and_invalid() {
        assert_eq!(parse_number_setting("poll_ms", None).expect("none"), None);
        assert_eq!(
            parse_number_setting("poll_ms", Some("  ")).expect("blank"),
            None
        );
        assert_eq!(
            parse_number_setting("poll_ms", Some(" 750 ")).expect("number"),
            Some(750.0)
        );
        assert_eq!(
            parse_number_setting("poll_ms", Some("nope"))
                .expect_err("invalid")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            parse_number_setting("poll_ms", Some("NaN"))
                .expect_err("nan")
                .code,
            "invalid_setting"
        );
    }
}
