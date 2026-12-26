//! TypeSafe Jev provider module (`jev`) for atomic-router (D150).
//!
//! Exposes TypeSafe's System One decision model on the `decision` surface:
//! `POST https://api.typesafe.ai/v1/systemone`, `GET /v1/models`. The decision envelope
//! is the extended D150 shape — questions carry an optional `type` (`choice` default,
//! `noul`, `score`, `box`) and `criteria`, and the request carries optional top-level
//! `assets` (base64 images); image/box requests send `TypeSafe-Danger-Zone-Images: true`.
//! Model ids are the static baseline (`jev-1.16.0`, `jev-1.14.0`, `jev-1.13.0`) merged
//! with the `/data/catalog.json` snapshot written by `sync()` from `GET /v1/models`
//! (`catalog_ttl_s = 86400`); `describe()` never uses the network.

mod catalog;
mod decision;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://api.typesafe.ai";
const CATALOG_TTL_S: u32 = 86_400;
const FORWARDED_ERROR_MAX_CHARS: usize = 500;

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

/// The descriptor JSON view with the static baseline plus the snapshot's live model
/// names; `None` = no usable `/data/catalog.json` snapshot (static baseline only).
fn descriptor_from_snapshot(snapshot: Option<&str>) -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: catalog::models_with_snapshot(snapshot),
        entries: vec![],
        skills: vec![],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "TypeSafe API key (Authorization: Bearer)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "TypeSafe API base URL",
            ),
        ],
        hosts: vec!["api.typesafe.ai".to_string()],
        dependencies: vec![],
        catalog_ttl_s: CATALOG_TTL_S,
        oauth: None,
    }
}

fn descriptor() -> Descriptor {
    descriptor_from_snapshot(catalog::load_snapshot().as_deref())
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

fn base_url_setting() -> String {
    setting_nonempty("base_url")
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string()
}

/// `provider-error{400, missing_setting}` is the module convention; the router maps it
/// to the client-facing `configuration_error` (data-shapes §4).
fn api_key_or_error(api_key: Option<String>) -> Result<String, ProviderError> {
    api_key.ok_or_else(|| provider_error(400, "missing_setting", "api_key"))
}

fn validate_settings(api_key: Option<&str>, base_url: Option<&str>) -> Result<(), ProviderError> {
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
    Ok(())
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

// ---------------------------------------------------------------------------------------
// Upstream HTTP
// ---------------------------------------------------------------------------------------

fn request_headers(
    api_key: &str,
    content_type: Option<&str>,
    danger_zone: bool,
) -> Vec<(String, String)> {
    let mut headers = vec![
        ("authorization".to_string(), format!("Bearer {api_key}")),
        ("accept".to_string(), "application/json".to_string()),
    ];
    if let Some(content_type) = content_type {
        headers.push(("content-type".to_string(), content_type.to_string()));
    }
    if danger_zone {
        headers.push((
            "TypeSafe-Danger-Zone-Images".to_string(),
            "true".to_string(),
        ));
    }
    headers
}

fn transport_error(error: String) -> ProviderError {
    let message = error.trim();
    provider_error(
        502,
        "upstream_error",
        if message.is_empty() {
            "transport failure".to_string()
        } else {
            truncate(message, FORWARDED_ERROR_MAX_CHARS)
        },
    )
}

fn http_request(
    method: &str,
    url: &str,
    api_key: &str,
    body: Option<&[u8]>,
    danger_zone: bool,
) -> Result<host_api::HttpResponse, ProviderError> {
    let request = host_api::HttpRequest {
        method: method.to_string(),
        url: url.to_string(),
        headers: request_headers(api_key, body.map(|_| "application/json"), danger_zone),
        body: body.map(<[u8]>::to_vec),
    };
    host_api::http_fetch(&request).map_err(transport_error)
}

fn http_get_json(url: &str, api_key: &str) -> Result<host_api::HttpResponse, ProviderError> {
    http_request("GET", url, api_key, None, false)
}

fn http_post_json(
    url: &str,
    api_key: &str,
    body: &Value,
    danger_zone: bool,
) -> Result<host_api::HttpResponse, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    http_request("POST", url, api_key, Some(&bytes), danger_zone)
}

// ---------------------------------------------------------------------------------------
// Envelope and error helpers
// ---------------------------------------------------------------------------------------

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

/// Forwards unknown top-level client fields (`normalized.extensions`) to the upstream
/// request body; mapped fields win on collision (D103, D108).
fn apply_extensions(body: &mut Map<String, Value>, request: &Map<String, Value>) {
    if let Some(extensions) = request.get("extensions").and_then(Value::as_object) {
        for (key, value) in extensions {
            if key != "extensions" && !body.contains_key(key) {
                body.insert(key.clone(), value.clone());
            }
        }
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

fn json_error(value: &Value) -> Option<ProviderError> {
    let error = value.get("error").filter(|error| !error.is_null())?;
    let message = match error {
        Value::String(text) => text.clone(),
        other => other
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| other.to_string()),
    };
    Some(provider_error(
        502,
        "upstream_error",
        truncate(message.trim(), FORWARDED_ERROR_MAX_CHARS),
    ))
}

fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

fn bounded_body(body: &[u8], status: u16) -> String {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        format!("upstream returned HTTP {status}")
    } else {
        truncate(trimmed, FORWARDED_ERROR_MAX_CHARS)
    }
}

/// Extracts a human message from an error body: `detail` (string, FastAPI validation
/// array, or object), else `message`, else the bounded body (D150).
fn detail_text(body: &[u8], status: u16) -> String {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        if let Some(detail) = value.get("detail") {
            match detail {
                Value::String(text) if !text.trim().is_empty() => {
                    return truncate(text.trim(), FORWARDED_ERROR_MAX_CHARS);
                }
                Value::Array(items) => {
                    let parts: Vec<String> = items
                        .iter()
                        .filter_map(|item| {
                            let object = item.as_object()?;
                            let message = object.get("msg").and_then(Value::as_str)?.trim();
                            if message.is_empty() {
                                return None;
                            }
                            let loc: Vec<&str> = object
                                .get("loc")
                                .and_then(Value::as_array)
                                .map(|items| items.iter().filter_map(Value::as_str).collect())
                                .unwrap_or_default();
                            if loc.is_empty() {
                                Some(message.to_string())
                            } else {
                                Some(format!("{}: {message}", loc.join(".")))
                            }
                        })
                        .collect();
                    if !parts.is_empty() {
                        return truncate(&parts.join("; "), FORWARDED_ERROR_MAX_CHARS);
                    }
                }
                Value::Object(_) if !detail.is_null() => {
                    return truncate(&detail.to_string(), FORWARDED_ERROR_MAX_CHARS);
                }
                _ => {}
            }
        }
        if let Some(message) = value
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty())
        {
            return truncate(message, FORWARDED_ERROR_MAX_CHARS);
        }
    }
    bounded_body(body, status)
}

/// D150 error mapping: 400/422 → `{400, invalid_request, detail}`; 401/403 →
/// `{401, unauthorized}`; 429 → `{429, rate_limited}`; anything else non-2xx →
/// `{502, upstream_error, bounded body}`.
fn http_error(status: u16, body: &[u8]) -> ProviderError {
    match status {
        400 | 422 => provider_error(400, "invalid_request", detail_text(body, status)),
        401 | 403 => provider_error(401, "unauthorized", detail_text(body, status)),
        429 => provider_error(429, "rate_limited", detail_text(body, status)),
        _ => provider_error(502, "upstream_error", bounded_body(body, status)),
    }
}

// ---------------------------------------------------------------------------------------
// Dynamic catalog sync (D147, D150)
// ---------------------------------------------------------------------------------------

/// Keyless sync is an `ok` no-op that leaves the snapshot unchanged (D147).
fn run_sync(api_key: Option<&str>, base_url: &str) -> Result<SyncReport, ProviderError> {
    let Some(api_key) = api_key.map(str::trim).filter(|key| !key.is_empty()) else {
        return Ok(SyncReport { message: None });
    };
    let response = http_get_json(&format!("{base_url}/v1/models"), api_key)?;
    if !(200..300).contains(&response.status) {
        return Err(http_error(response.status, &response.body));
    }
    let live = catalog::parse_models_response(&response.body)?;
    catalog::write_snapshot(&catalog::snapshot_json(&live))?;
    Ok(SyncReport { message: None })
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let api_key = host_api::get_setting("api_key");
        let base_url = host_api::get_setting("base_url");
        validate_settings(api_key.as_deref(), base_url.as_deref())?;
        if api_key.is_none() {
            host_api::log(
                host_api::LogLevel::Warn,
                "jev: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        run_sync(setting_nonempty("api_key").as_deref(), &base_url_setting())
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        let api_key = api_key_or_error(setting_nonempty("api_key"))?;
        let base_url = base_url_setting();
        match call.surface {
            Surface::Decision => decision::decision(&call, &api_key, &base_url),
            other => Err(provider_error(
                400,
                "invalid_request",
                format!("jev supports the decision surface only, not {other:?}"),
            )),
        }
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn descriptor_matches_d150() {
        let descriptor = descriptor_from_snapshot(None);
        assert_eq!(descriptor.contract, "atomic-router:provider@0.4.0");
        assert_eq!(descriptor.catalog_ttl_s, 86_400);
        assert!(descriptor.entries.is_empty());
        assert!(descriptor.skills.is_empty());
        assert!(descriptor.dependencies.is_empty());
        assert_eq!(descriptor.hosts, vec!["api.typesafe.ai".to_string()]);
        let settings: Vec<(&str, SettingKind, bool, Option<&str>)> = descriptor
            .settings
            .iter()
            .map(|setting| {
                (
                    setting.name.as_str(),
                    setting.kind,
                    setting.required,
                    setting.default.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            settings,
            vec![
                ("api_key", SettingKind::Secret, true, None),
                (
                    "base_url",
                    SettingKind::Url,
                    false,
                    Some("https://api.typesafe.ai")
                )
            ]
        );
        let names: Vec<&str> = descriptor
            .models
            .iter()
            .map(|model| model.declared_name.as_str())
            .collect();
        assert_eq!(names, vec!["jev-1.16.0", "jev-1.14.0", "jev-1.13.0"]);
    }

    #[test]
    fn descriptor_validates_against_contract_limits() {
        let live = catalog::parse_models_response(
            br#"{"models":[{"name":"jev-latest","description":"latest","release_date":"2026-10-22"},{"name":"jev-preview","description":"preview","release_date":"2026-10-14"}]}"#,
        )
        .expect("models");
        let snapshot = catalog::snapshot_json(&live).to_string();
        let descriptor = descriptor_from_snapshot(Some(&snapshot));
        assert_eq!(descriptor.models.len(), 5);
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.catalog_ttl_s <= 2_592_000);

        let capabilities = [
            "streaming",
            "tools",
            "vision",
            "reasoning",
            "audio_in",
            "audio_out",
        ];
        let mut model_keys = std::collections::BTreeSet::new();
        for model in &descriptor.models {
            assert!(!model.declared_name.is_empty());
            assert!(model.declared_name.chars().count() <= 128);
            assert_eq!(model.surface, Surface::Decision);
            assert!(model_keys.insert(model.declared_name.clone()));
            for capability in &model.capabilities {
                assert!(capabilities.contains(&capability.as_str()));
            }
            assert_eq!(model.price.currency, "USD");
            assert_eq!(model.price.rules.len(), 3);
            for rule in &model.price.rules {
                assert!(!rule.measure.is_empty());
                assert!(rule.rate.is_finite() && rule.rate >= 0.0);
                assert!(rule.per.is_finite() && rule.per > 0.0);
            }
        }
        for host in &descriptor.hosts {
            assert!(!host.is_empty());
            assert!(
                host.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
            );
        }
        let mut names = std::collections::BTreeSet::new();
        for setting in &descriptor.settings {
            assert!(names.insert(setting.name.clone()));
            if let Some(default) = &setting.default
                && setting.kind == SettingKind::Url
            {
                assert!(valid_http_url(default));
            }
        }
    }

    #[test]
    fn maps_upstream_errors_per_d150() {
        let error = http_error(400, br#"{"detail":"model must be a vision model"}"#);
        assert_eq!(
            (error.status, error.code.as_str(), error.message.as_str()),
            (400, "invalid_request", "model must be a vision model")
        );

        let error = http_error(
            422,
            br#"{"detail":[{"loc":["body","state"],"msg":"Field required","type":"missing"}]}"#,
        );
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_request")
        );
        assert!(error.message.contains("body.state"));
        assert!(error.message.contains("Field required"));

        let error = http_error(400, br#"{"detail":{"message":"bad criteria"}}"#);
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_request")
        );
        assert!(error.message.contains("bad criteria"));

        for status in [401, 403] {
            let error = http_error(status, br#"{"detail":"invalid token"}"#);
            assert_eq!((error.status, error.code.as_str()), (401, "unauthorized"));
            assert_eq!(error.message, "invalid token");
        }

        let error = http_error(429, br#"{"detail":"slow down"}"#);
        assert_eq!((error.status, error.code.as_str()), (429, "rate_limited"));

        let long = "x".repeat(1000);
        let error = http_error(500, long.as_bytes());
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        assert!(error.message.chars().count() <= FORWARDED_ERROR_MAX_CHARS + 1);
        assert!(error.message.starts_with("xxx"));

        let error = http_error(503, b"");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        assert_eq!(error.message, "upstream returned HTTP 503");

        let error = transport_error("connection refused".to_string());
        assert_eq!(
            (error.status, error.code.as_str(), error.message.as_str()),
            (502, "upstream_error", "connection refused")
        );
    }

    #[test]
    fn missing_key_is_missing_setting_and_install_validates_settings() {
        let error = api_key_or_error(None).expect_err("missing key");
        assert_eq!(
            (error.status, error.code.as_str(), error.message.as_str()),
            (400, "missing_setting", "api_key")
        );
        assert_eq!(
            api_key_or_error(Some("key".to_string())).expect("key"),
            "key"
        );

        assert!(validate_settings(None, None).is_ok());
        assert!(validate_settings(Some("key"), Some("https://api.typesafe.ai")).is_ok());
        let error = validate_settings(Some("  "), None).expect_err("empty key");
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_setting")
        );
        let error = validate_settings(None, Some("ftp://api.typesafe.ai")).expect_err("url");
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_setting")
        );
    }

    #[test]
    fn sync_without_key_is_an_ok_noop() {
        assert!(run_sync(None, DEFAULT_BASE_URL).is_ok());
        assert!(run_sync(Some("   "), DEFAULT_BASE_URL).is_ok());
    }

    #[test]
    fn headers_carry_bearer_and_optional_danger_zone() {
        let headers = request_headers("secret", Some("application/json"), false);
        assert!(headers.contains(&("authorization".to_string(), "Bearer secret".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
        assert!(
            !headers
                .iter()
                .any(|(name, _)| name == "TypeSafe-Danger-Zone-Images")
        );
        let headers = request_headers("secret", Some("application/json"), true);
        assert!(headers.contains(&(
            "TypeSafe-Danger-Zone-Images".to_string(),
            "true".to_string()
        )));
    }

    #[test]
    fn envelope_checks_schema_and_shape() {
        assert!(parse_envelope(br#"{"schema":"a/v1","x":1}"#, "a/v1", "test").is_ok());
        assert_eq!(
            parse_envelope(br#"{"schema":"a/v2"}"#, "a/v1", "test")
                .expect_err("schema")
                .code,
            "invalid_request"
        );
        assert_eq!(
            parse_envelope(br#"{}"#, "a/v1", "test")
                .expect_err("missing")
                .code,
            "invalid_request"
        );
        assert_eq!(
            parse_envelope(b"[]", "a/v1", "test")
                .expect_err("shape")
                .code,
            "invalid_request"
        );
        assert_eq!(
            parse_envelope(b"not json", "a/v1", "test")
                .expect_err("json")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn extensions_are_forwarded_without_overriding_mapped_fields() {
        let request = json!({
            "schema": decision::DECISION_REQUEST_SCHEMA,
            "state": "x",
            "questions": [{"id": "q", "prompt": "p", "options": [{"value": "a"}]}],
            "extensions": {"temperature": 0.1, "state": "should-not-win", "model": "should-not-win"}
        });
        let built =
            decision::build_systemone_body(request.as_object().expect("object"), "jev-latest")
                .expect("builds");
        assert_eq!(built.body["temperature"], 0.1);
        assert_eq!(built.body["state"], "x");
        assert_eq!(built.body["model"], "jev-latest");
    }
}
