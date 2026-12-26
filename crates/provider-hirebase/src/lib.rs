//! Hirebase provider module (`hirebase`) for atomic-router (D130).
//!
//! A job-market data provider at `https://api.hirebase.org` (auth `x-api-key`): sixteen
//! opaque `tool` entries — `hirebase_estimate`, `hirebase_usage`, `hirebase_search_jobs`,
//! `hirebase_neural_search`, `hirebase_get_job`, `hirebase_lookup_jobs`,
//! `hirebase_insights`, `hirebase_salary_benchmark`, `hirebase_task_status`,
//! `hirebase_search_companies`, `hirebase_get_company`, `hirebase_company_jobs`,
//! `hirebase_embed_resume`, `hirebase_job_categories`, `hirebase_industries`,
//! `hirebase_contacts` — plus the bundled `hirebase` skill (the tool reference; the
//! job-hunt workflow lives in the `jobs` combo plugin, D151). No models. `describe()` is
//! static (D119).
//!
//! Prices follow the aimlapi/monid opaque pattern (`calls` 0 + `usd` 1.0 per 1.0 →
//! `sort_price` 0); every tool reports `measures.usd` from Hirebase's published per-unit
//! prices ($0.005 per job, $0.01 per company, $0.01 per insights call, $0.25 per salary
//! benchmark, $0.002 per resume embed, 0 for free endpoints). Every call is
//! `atomic-router.opaque.request/v1` → `atomic-router.opaque.response/v1`.

#![recursion_limit = "256"]

mod tools;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://api.hirebase.org";
const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";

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

fn skill_description() -> String {
    include_str!("../SKILL.md")
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn skill() -> Skill {
    Skill {
        name: "hirebase".to_string(),
        description: skill_description(),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            contents: include_str!("../SKILL.md").to_string(),
        }],
    }
}

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: tools::entries(),
        skills: vec![skill()],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "Hirebase API key (sent as the x-api-key header)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "Hirebase API base URL",
            ),
        ],
        hosts: vec!["api.hirebase.org".to_string()],
        dependencies: vec![],
        catalog_ttl_s: 0,
        oauth: None,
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

/// Validates the settings `install()` sees. Absent values are tolerated (D87); a present
/// empty `api_key` or a non-http(s) `base_url` is `invalid_setting`.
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

pub(crate) fn request_headers(api_key: &str, content_type: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("x-api-key".to_string(), api_key.to_string()),
        ("accept".to_string(), "application/json".to_string()),
    ];
    if let Some(content_type) = content_type {
        headers.push(("content-type".to_string(), content_type.to_string()));
    }
    headers
}

pub(crate) fn http_fetch(
    request: host_api::HttpRequest,
) -> Result<host_api::HttpResponse, ProviderError> {
    host_api::http_fetch(&request).map_err(transport_error)
}

fn transport_error(message: String) -> ProviderError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        provider_error(504, "timeout", message)
    } else {
        provider_error(502, "upstream_error", message)
    }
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

pub(crate) fn parse_json_body(body: &[u8]) -> Result<Value, ProviderError> {
    serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("Hirebase returned invalid JSON: {error}"),
        )
    })
}

pub(crate) fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

/// Percent-encodes a URL query/path segment (unreserved `[A-Za-z0-9-._~]` kept).
pub(crate) fn percent_encode(input: &str) -> String {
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
                "hirebase: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        match call.surface {
            Surface::Tool => {}
            _ => {
                return Err(provider_error(
                    400,
                    "unsupported_surface",
                    "hirebase supports tool entries only",
                ));
            }
        }
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        tools::opaque(&call, &api_key, &base_url).await
    }
}

atomic_router_provider_sdk::export!(Component);

/// Mirrors `shared::validate::skill_frontmatter_valid` (the guest crate depends only on
/// the provider SDK): `---` fenced `name` and `description`, non-empty.
#[cfg(test)]
pub(crate) fn skill_frontmatter_valid_mirror(contents: &str) -> bool {
    let mut lines = contents.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return false;
    }
    let mut has_name = false;
    let mut has_description = false;
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            return has_name && has_description;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "name" => has_name = true,
                "description" => has_description = true,
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_is_a_keyless_noop_and_catalog_is_static() {
        use atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest;
        let descriptor = descriptor();
        assert_eq!(descriptor.catalog_ttl_s, 0);
        assert_eq!(descriptor.entries.len(), 16);
        let report = crate::Component::sync().expect("hirebase sync is a no-op ok");
        assert!(report.message.is_none());
    }

    #[test]
    fn descriptor_has_settings_entries_hosts_and_skill() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert!(descriptor.models.is_empty());
        assert_eq!(descriptor.hosts, vec!["api.hirebase.org".to_string()]);
        assert_eq!(descriptor.entries.len(), 16);
        assert!(
            descriptor
                .entries
                .iter()
                .all(|entry| entry.kind == EntryKind::Tool)
        );
        assert_eq!(descriptor.settings.len(), 2);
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

        assert_eq!(descriptor.skills.len(), 1);
        let skill = &descriptor.skills[0];
        assert_eq!(skill.name, "hirebase");
        assert!(!skill.description.is_empty());
        assert_eq!(skill.files.len(), 1);
        assert_eq!(skill.files[0].path, "SKILL.md");
        assert_eq!(
            skill.description,
            skill.files[0]
                .contents
                .lines()
                .find_map(|line| line.strip_prefix("description:"))
                .map(|value| value.trim().to_string())
                .expect("frontmatter description")
        );
        assert!(skill_frontmatter_valid_mirror(&skill.files[0].contents));
        assert!(skill.files[0].contents.starts_with("---\nname: hirebase\n"));
        assert!(skill.files[0].contents.contains("hirebase_estimate"));
        assert!(skill.files[0].contents.contains("hirebase_search_jobs"));
        assert!(skill.files[0].contents.contains("hirebase_neural_search"));
        assert!(
            skill.files[0]
                .contents
                .contains("hirebase_salary_benchmark")
        );
        assert!(skill.files[0].contents.contains("hirebase_contacts"));
        assert!(skill.files[0].contents.len() <= 128 * 1024);
    }

    #[test]
    fn settings_validation_accepts_defaults_and_rejects_bad_values() {
        assert!(validate_settings(None, None).is_ok());
        assert!(validate_settings(Some("key"), Some(DEFAULT_BASE_URL)).is_ok());
        assert!(validate_settings(Some("key"), Some("http://127.0.0.1:8080")).is_ok());
        assert_eq!(
            validate_settings(Some("  "), None)
                .expect_err("empty key")
                .code,
            "invalid_setting"
        );
        for bad in ["", "ftp://x", "https://", "not a url"] {
            assert_eq!(
                validate_settings(None, Some(bad))
                    .expect_err("bad base")
                    .code,
                "invalid_setting"
            );
        }
    }

    #[test]
    fn request_headers_carry_api_key_and_content_type() {
        let headers = request_headers("secret", Some("application/json"));
        assert!(headers.contains(&("x-api-key".to_string(), "secret".to_string())));
        assert!(headers.contains(&("accept".to_string(), "application/json".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
        assert!(!headers.iter().any(|(name, _)| name == "authorization"));
        let headers = request_headers("secret", None);
        assert!(!headers.iter().any(|(name, _)| name == "content-type"));
    }

    #[test]
    fn http_url_validation() {
        assert!(valid_http_url("https://api.hirebase.org"));
        assert!(valid_http_url("http://127.0.0.1:8080/base"));
        assert!(valid_http_url("https://[::1]:8443"));
        assert!(!valid_http_url("ftp://x"));
        assert!(!valid_http_url("https://"));
        assert!(!valid_http_url("https://x:port"));
        assert!(!valid_http_url("not a url"));
    }

    #[test]
    fn truncate_keeps_short_text_and_caps_long_text() {
        assert_eq!(truncate("short", 10), "short");
        let long = "x".repeat(20);
        assert_eq!(truncate(&long, 5), "xxxxx…");
    }

    fn collect_schema_keys(value: &Value, keys: &mut std::collections::BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    keys.insert(key.clone());
                    if key == "properties"
                        && let Value::Object(properties) = child
                    {
                        keys.extend(properties.keys().cloned());
                    }
                    if key == "enum"
                        && let Value::Array(values) = child
                    {
                        keys.extend(values.iter().filter_map(Value::as_str).map(str::to_string));
                    }
                    collect_schema_keys(child, keys);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_schema_keys(item, keys);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn hirebase_skill_names_and_fields_match_the_provider_schemas() {
        let descriptor = descriptor();
        let entries = &descriptor.entries;
        let names: std::collections::BTreeSet<&str> = entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        let mut keys = std::collections::BTreeSet::new();
        for entry in entries {
            let input: Value =
                serde_json::from_str(&entry.manifest.input_schema).expect("input JSON");
            let output: Value = serde_json::from_str(
                entry
                    .manifest
                    .output_schema
                    .as_deref()
                    .expect("output schema"),
            )
            .expect("output JSON");
            collect_schema_keys(&input, &mut keys);
            collect_schema_keys(&output, &mut keys);
        }
        // Billing/error codes and a few English words that appear backticked in the skill.
        let allowed = [
            "free_estimate_limit",
            "limit_exceeded",
            "insufficient_balance",
            "spend_limit_reached",
            "overage_cap_reached",
            "auth_required",
            "feature_missing",
            "validation_error",
            "not_found",
            "upstream_error",
            "rate_limited",
            "bad_request",
            "payment_required",
            "forbidden",
            "internal",
            "profile",
            "resume",
            "out",
            "null",
            "true",
            "false",
            "count",
            "grade",
            "name",
            "email",
            "phone",
            "location",
            "detail",
            "code",
            "status",
            "message",
            "salary_benchmark",
            "contacts_extraction",
            "enrich_contact",
            "export_job_data",
            "export_expired_jobs",
            "hm_runs_used_up",
            "hm_addon_required",
            "payment_failed",
            "unauthorized",
        ];
        let skill = &descriptor.skills[0].files[0].contents;
        let mut rest = skill.as_str();
        let mut checked_tools = 0usize;
        while let Some(start) = rest.find('`') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('`') else {
                break;
            };
            let token = &after[..end];
            rest = &after[end + 1..];
            if token.starts_with("hirebase_") && !token.contains('*') {
                assert!(names.contains(token), "skill names unknown tool {token}");
                checked_tools += 1;
                continue;
            }
            let identifier = !token.is_empty()
                && token
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && token.chars().next().is_some_and(|c| c.is_ascii_lowercase());
            if identifier {
                assert!(
                    keys.contains(token) || allowed.contains(&token),
                    "skill backticked `{token}` is not a provider schema key"
                );
            }
        }
        assert!(
            checked_tools >= 12,
            "expected many tool references, got {checked_tools}"
        );
        for needle in [
            "job_title",
            "company_name",
            "location_raw",
            "salary_range",
            "geo_locations",
            "country",
            "location_types",
            "hirebase_usage",
            "would_bill",
            "matching_jobs",
            "ask",
            "privacy",
            "Privacy",
            "save",
            "docs/keys-needed.md",
        ] {
            assert!(skill.contains(needle), "hirebase skill missing {needle}");
        }
        // Stale short field names from the old skill are gone from backticked output fields.
        for stale in ["`title`", "`company`"] {
            assert!(
                !skill.contains(stale),
                "hirebase skill still backticks stale {stale}"
            );
        }
    }
}
