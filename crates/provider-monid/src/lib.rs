//! Monid provider module (`monid`) for atomic-router (D127).
//!
//! A tool gateway ("OpenRouter for agent tools"): eight opaque `tool` entries over
//! `https://api.monid.ai` — `monid_discover`, `monid_inspect`, `monid_run`, `monid_run_get`,
//! `monid_run_stop`, `monid_balance`, `monid_catalog`, `monid_whoami` — plus a bundled
//! `monid` skill. No chat/embedding/decision surfaces. `describe()` returns the static 8
//! entries plus the last `/data/catalog.json` snapshot written by `sync()` (D147): the
//! 5,202-endpoint `GET /public/v1/endpoints` catalog as `monid_<provider>_<endpoint slug>`
//! tool entries over the generic `monid_run` composite input.
//! Prices are the aimlapi opaque pattern (`calls` 0 + `usd` 1.0 per 1.0 → `sort_price` 0);
//! the module reports the run's cost as `measures.usd`. Every call is
//! `atomic-router.opaque.request/v1` → `atomic-router.opaque.response/v1`.

mod catalog;
mod opaque;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://api.monid.ai";
const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";
const DEFAULT_MAX_COST_USD: f64 = 0.5;
const MAX_COST_USD: f64 = 1000.0;
const MAX_TAG_BYTES: usize = 128;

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

fn skill() -> Skill {
    Skill {
        name: "monid".to_string(),
        description: "Use Monid's pay-per-call endpoint gateway through the monid_* tools: discover, inspect, run within a cost cap, follow run status, and handle errors.".to_string(),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            contents: include_str!("../SKILL.md").to_string(),
        }],
    }
}

fn merged_entries() -> Vec<Entry> {
    let mut entries = opaque::entries();
    let mut seen: std::collections::BTreeSet<String> = entries
        .iter()
        .map(|entry| entry.manifest.name.clone())
        .collect();
    for entry in catalog::snapshot_entries() {
        if seen.insert(entry.manifest.name.clone()) {
            entries.push(entry);
        }
    }
    entries
}

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: merged_entries(),
        skills: vec![skill()],
        settings: vec![
            setting(
                "api_key",
                SettingKind::Secret,
                true,
                None,
                "Monid API key (Authorization: Bearer)",
            ),
            setting(
                "base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_BASE_URL),
                "Monid API base URL",
            ),
            setting(
                "max_cost_usd",
                SettingKind::Number,
                false,
                Some("0.5"),
                "Default maxCost in USD sent with monid_run (0-1000; 0 allows only free runs)",
            ),
            setting(
                "tag",
                SettingKind::String,
                false,
                None,
                "Optional default tag for monid_run (1-128 printable ASCII characters, no '#')",
            ),
        ],
        hosts: vec!["api.monid.ai".to_string()],
        dependencies: vec![],
        catalog_ttl_s: catalog::CATALOG_TTL_S,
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

fn valid_max_cost(value: f64) -> bool {
    value.is_finite() && (0.0..=MAX_COST_USD).contains(&value)
}

/// Monid `RunRequest.tag`: 1-128 printable ASCII characters, no `#`, no leading/trailing
/// space.
fn valid_tag(tag: &str) -> bool {
    (1..=MAX_TAG_BYTES).contains(&tag.len())
        && tag.starts_with(|c: char| c.is_ascii_graphic() && c != '#')
        && tag.ends_with(|c: char| c.is_ascii_graphic() && c != '#')
        && tag
            .bytes()
            .all(|byte| (0x20..=0x7e).contains(&byte) && byte != b'#')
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
/// empty `api_key`, a non-http(s) `base_url`, an out-of-range `max_cost_usd`, or an invalid
/// `tag` is `invalid_setting`.
fn validate_settings(
    api_key: Option<&str>,
    base_url: Option<&str>,
    max_cost_usd: Option<&str>,
    tag: Option<&str>,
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
    if let Some(value) = parse_number_setting("max_cost_usd", max_cost_usd)?
        && !valid_max_cost(value)
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "max_cost_usd must be between 0 and 1000",
        ));
    }
    if let Some(tag) = tag {
        let trimmed = tag.trim();
        if !trimmed.is_empty() && !valid_tag(trimmed) {
            return Err(provider_error(
                400,
                "invalid_setting",
                "tag must be 1-128 printable ASCII characters with no '#' and no leading or trailing space",
            ));
        }
    }
    Ok(())
}

fn invoke_max_cost() -> Result<f64, ProviderError> {
    let raw = host_api::get_setting("max_cost_usd");
    let value =
        parse_number_setting("max_cost_usd", raw.as_deref())?.unwrap_or(DEFAULT_MAX_COST_USD);
    if !valid_max_cost(value) {
        return Err(provider_error(
            400,
            "invalid_setting",
            "max_cost_usd must be between 0 and 1000",
        ));
    }
    Ok(value)
}

fn invoke_tag() -> Result<Option<String>, ProviderError> {
    match setting_nonempty("tag") {
        None => Ok(None),
        Some(tag) if valid_tag(&tag) => Ok(Some(tag)),
        Some(_) => Err(provider_error(
            400,
            "invalid_setting",
            "tag must be 1-128 printable ASCII characters with no '#' and no leading or trailing space",
        )),
    }
}

pub(crate) fn request_headers(api_key: &str, content_type: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("authorization".to_string(), format!("Bearer {api_key}")),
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
    host_api::http_fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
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

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let api_key = host_api::get_setting("api_key");
        let base_url = host_api::get_setting("base_url");
        let max_cost_usd = host_api::get_setting("max_cost_usd");
        let tag = host_api::get_setting("tag");
        validate_settings(
            api_key.as_deref(),
            base_url.as_deref(),
            max_cost_usd.as_deref(),
            tag.as_deref(),
        )?;
        if api_key.is_none() {
            host_api::log(
                host_api::LogLevel::Warn,
                "monid: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        catalog::sync_with_key(setting_nonempty("api_key").as_deref(), catalog::sync)
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        match call.surface {
            Surface::Tool => {}
            _ => {
                return Err(provider_error(
                    400,
                    "unsupported_surface",
                    "monid supports tool entries only",
                ));
            }
        }
        let api_key = setting_nonempty("api_key")
            .ok_or_else(|| provider_error(400, "missing_setting", "api_key"))?;
        let base_url = setting_nonempty("base_url")
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let defaults = opaque::RunDefaults {
            max_cost_usd: invoke_max_cost()?,
            tag: invoke_tag()?,
        };
        opaque::opaque(&call, &api_key, &base_url, &defaults).await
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
    fn descriptor_has_settings_entries_hosts_and_skill() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, CONTRACT);
        assert!(descriptor.models.is_empty());
        assert_eq!(descriptor.hosts, vec!["api.monid.ai".to_string()]);
        assert_eq!(descriptor.entries.len(), 8);
        assert!(
            descriptor
                .entries
                .iter()
                .all(|entry| entry.kind == EntryKind::Tool)
        );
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
        assert_eq!(descriptor.settings[2].name, "max_cost_usd");
        assert_eq!(descriptor.settings[2].kind, SettingKind::Number);
        assert!(!descriptor.settings[2].required);
        assert_eq!(descriptor.settings[2].default.as_deref(), Some("0.5"));
        assert_eq!(descriptor.settings[3].name, "tag");
        assert_eq!(descriptor.settings[3].kind, SettingKind::String);
        assert!(!descriptor.settings[3].required);
        assert_eq!(descriptor.settings[3].default, None);

        assert_eq!(descriptor.skills.len(), 1);
        let skill = &descriptor.skills[0];
        assert_eq!(skill.name, "monid");
        assert!(!skill.description.is_empty());
        assert_eq!(skill.files.len(), 1);
        assert_eq!(skill.files[0].path, "SKILL.md");
        assert!(skill.files[0].contents.starts_with("---\nname: monid\n"));
        assert!(skill.files[0].contents.contains("description:"));
        assert!(skill.files[0].contents.contains("monid_discover"));
        assert!(skill.files[0].contents.contains("monid_inspect"));
        assert!(skill.files[0].contents.contains("monid_run"));
        assert!(skill.files[0].contents.contains("max_cost_usd"));
        assert!(skill.files[0].contents.len() <= 128 * 1024);
        let names: std::collections::BTreeSet<&str> = descriptor
            .entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        let mut rest = skill.files[0].contents.as_str();
        while let Some(start) = rest.find('`') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('`') else { break };
            let token = &after[..end];
            rest = &after[end + 1..];
            if token.starts_with("monid_") && !token.contains('*') {
                assert!(
                    names.contains(token),
                    "monid skill names unknown tool {token}"
                );
            }
        }
    }

    #[test]
    fn settings_validation_accepts_defaults_and_rejects_bad_values() {
        assert!(validate_settings(None, None, None, None).is_ok());
        assert!(
            validate_settings(
                Some("key"),
                Some(DEFAULT_BASE_URL),
                Some("0.5"),
                Some("smoke-test")
            )
            .is_ok()
        );
        assert!(
            validate_settings(
                Some("key"),
                Some("http://127.0.0.1:8080"),
                Some("0"),
                Some("a tag")
            )
            .is_ok()
        );
        assert!(validate_settings(None, None, None, Some("  ")).is_ok());
        assert_eq!(
            validate_settings(Some("  "), None, None, None)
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
        for bad in ["abc", "-1", "1000.5", "inf", "NaN"] {
            assert_eq!(
                validate_settings(None, None, Some(bad), None)
                    .expect_err("bad max cost")
                    .code,
                "invalid_setting",
                "{bad}"
            );
        }
        assert!(validate_settings(None, None, Some("1000"), None).is_ok());
        assert_eq!(
            validate_settings(None, None, None, Some("bad#tag"))
                .expect_err("bad tag")
                .code,
            "invalid_setting"
        );
        assert!(validate_settings(None, None, None, Some(" leading ")).is_ok());
        let long = "a".repeat(129);
        assert_eq!(
            validate_settings(None, None, None, Some(&long))
                .expect_err("long tag")
                .code,
            "invalid_setting"
        );
    }

    #[test]
    fn tag_and_max_cost_helpers() {
        assert!(valid_tag("atomic-router-probe"));
        assert!(valid_tag("customer-42"));
        assert!(valid_tag("a b"));
        assert!(valid_tag("x"));
        assert!(valid_tag(&"a".repeat(128)));
        assert!(!valid_tag(""));
        assert!(!valid_tag("a#b"));
        assert!(!valid_tag(" x"));
        assert!(!valid_tag("x "));
        assert!(!valid_tag("tab\t"));
        assert!(!valid_tag(&"a".repeat(129)));

        assert!(valid_max_cost(0.0));
        assert!(valid_max_cost(0.5));
        assert!(valid_max_cost(1000.0));
        assert!(!valid_max_cost(-0.001));
        assert!(!valid_max_cost(1000.001));
        assert!(!valid_max_cost(f64::NAN));
        assert!(!valid_max_cost(f64::INFINITY));
    }

    #[test]
    fn parse_number_setting_handles_absent_blank_and_invalid() {
        assert_eq!(
            parse_number_setting("max_cost_usd", None).expect("none"),
            None
        );
        assert_eq!(
            parse_number_setting("max_cost_usd", Some("  ")).expect("blank"),
            None
        );
        assert_eq!(
            parse_number_setting("max_cost_usd", Some(" 0.25 ")).expect("number"),
            Some(0.25)
        );
        assert_eq!(
            parse_number_setting("max_cost_usd", Some("nope"))
                .expect_err("invalid")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            parse_number_setting("max_cost_usd", Some("NaN"))
                .expect_err("nan")
                .code,
            "invalid_setting"
        );
    }

    #[test]
    fn request_headers_carry_bearer_and_content_type() {
        let headers = request_headers("secret", Some("application/json"));
        assert!(headers.contains(&("authorization".to_string(), "Bearer secret".to_string())));
        assert!(headers.contains(&("accept".to_string(), "application/json".to_string())));
        assert!(headers.contains(&("content-type".to_string(), "application/json".to_string())));
        let headers = request_headers("secret", None);
        assert!(!headers.iter().any(|(name, _)| name == "content-type"));
    }

    #[test]
    fn truncate_keeps_short_text_and_caps_long_text() {
        assert_eq!(truncate("short", 10), "short");
        let long = "x".repeat(20);
        let truncated = truncate(&long, 5);
        assert_eq!(truncated, "xxxxx…");
    }

    #[test]
    fn http_url_validation() {
        assert!(valid_http_url("https://api.monid.ai"));
        assert!(valid_http_url("http://127.0.0.1:8080/base"));
        assert!(valid_http_url("https://[::1]:8443"));
        assert!(!valid_http_url("ftp://x"));
        assert!(!valid_http_url("https://"));
        assert!(!valid_http_url("https://x:port"));
        assert!(!valid_http_url("not a url"));
    }
}
