//! Jobs API provider module (`jobs`) for atomic-router (D128).
//!
//! Our own job-hunt workflow plugin — seven opaque `tool` entries that interview the user
//! into a profile, write a truthful resume, search Monid job listings (`litescrape`
//! `/indeed/search` or `/linkedin/jobs`, $0.00015/call), rank fit, price salary (Monid
//! `indeed /get_salary_info` $0.02 or an LLM estimate marked `estimate: true`), write a
//! cover letter and assemble the application package. LLM steps are one cheap OpenRouter
//! chat call against `https://openrouter.ai/api/v1/chat/completions` (default model
//! `deepseek/deepseek-v4.1-flash-1214`). No submission channel exists in Monid, so
//! `jobs_submit` returns `submitted: false` with a precise `next_step`. A bundled `jobs`
//! skill teaches the flow. No models. `describe()` is static (D119).
//!
//! Prices are the aimlapi opaque pattern (`calls` 0 + `usd` 1.0 per 1.0 → `sort_price` 0);
//! every tool reports its actual spend as `measures.usd`. Every call is
//! `atomic-router.opaque.request/v1` → `atomic-router.opaque.response/v1`.

mod llm;
mod monid;
mod tools;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.1.0";
const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";
const DEFAULT_MONID_BASE_URL: &str = "https://api.monid.ai";
const DEFAULT_LLM_BASE_URL: &str = "https://openrouter.ai/api/v1";
const DEFAULT_MODEL: &str = "deepseek/deepseek-v4.1-flash-1214";
const DEFAULT_MONID_MAX_COST_USD: f64 = 0.05;
const MAX_MONID_COST_USD: f64 = 1000.0;
const DEFAULT_LLM_MAX_TOKENS: i64 = 2048;
const MAX_LLM_MAX_TOKENS: i64 = 32768;

/// Settings resolved once per `invoke` (a hot-swapped settings snapshot, D73).
#[derive(Debug, Clone)]
pub(crate) struct Runtime {
    pub(crate) monid_api_key: Option<String>,
    pub(crate) openrouter_api_key: Option<String>,
    pub(crate) model: String,
    pub(crate) monid_max_cost_usd: f64,
    pub(crate) monid_base_url: String,
    pub(crate) llm_base_url: String,
    pub(crate) llm_max_tokens: u32,
}

impl Runtime {
    pub(crate) fn require_monid_key(&self) -> Result<&str, ProviderError> {
        self.monid_api_key.as_deref().ok_or_else(|| {
            provider_error(
                400,
                "missing_setting",
                "monid_api_key is not set (needed for jobs_search / Monid jobs_salary)",
            )
        })
    }

    pub(crate) fn require_openrouter_key(&self) -> Result<&str, ProviderError> {
        self.openrouter_api_key.as_deref().ok_or_else(|| {
            provider_error(
                400,
                "missing_setting",
                "openrouter_api_key is not set (needed for the LLM jobs_* tools)",
            )
        })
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
        name: "jobs".to_string(),
        description: "Use the jobs_* tools for a full job hunt: interview the user into a profile, write a truthful resume, search Monid job listings, rank fit, check salary, tailor a cover letter, and assemble the application package.".to_string(),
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
                "monid_api_key",
                SettingKind::Secret,
                true,
                None,
                "Monid API key (Authorization: Bearer) for job search and salary data",
            ),
            setting(
                "openrouter_api_key",
                SettingKind::Secret,
                true,
                None,
                "OpenRouter API key (Authorization: Bearer) for the LLM steps",
            ),
            setting(
                "model",
                SettingKind::String,
                false,
                Some(DEFAULT_MODEL),
                "OpenRouter chat model for interview/resume/match/salary/cover",
            ),
            setting(
                "monid_max_cost_usd",
                SettingKind::Number,
                false,
                Some("0.05"),
                "Default maxCost in USD sent to Monid for every run (0-1000)",
            ),
            setting(
                "monid_base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_MONID_BASE_URL),
                "Monid API base URL",
            ),
            setting(
                "llm_base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_LLM_BASE_URL),
                "OpenRouter OpenAI-compatible base URL",
            ),
            setting(
                "llm_max_tokens",
                SettingKind::Number,
                false,
                Some("2048"),
                "Max output tokens per LLM call (integer, 1-32768)",
            ),
        ],
        hosts: vec!["api.monid.ai".to_string(), "openrouter.ai".to_string()],
    }
}

pub(crate) fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

pub(crate) fn setting_nonempty(name: &str) -> Option<String> {
    host_api::get_setting(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(crate) fn valid_http_url(value: &str) -> bool {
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

pub(crate) fn valid_max_cost(value: f64) -> bool {
    value.is_finite() && (0.0..=MAX_MONID_COST_USD).contains(&value)
}

pub(crate) fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// Parses a present numeric setting; absent or blank is `None`.
pub(crate) fn parse_number_setting(
    name: &str,
    raw: Option<&str>,
) -> Result<Option<f64>, ProviderError> {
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

fn parse_llm_max_tokens(raw: Option<&str>) -> Result<u32, ProviderError> {
    let Some(value) = parse_number_setting("llm_max_tokens", raw)? else {
        return Ok(DEFAULT_LLM_MAX_TOKENS as u32);
    };
    if value.fract() != 0.0 || value < 1.0 || value > MAX_LLM_MAX_TOKENS as f64 {
        return Err(provider_error(
            400,
            "invalid_setting",
            "llm_max_tokens must be an integer between 1 and 32768",
        ));
    }
    Ok(value as u32)
}

/// Validates the settings `install()` sees. Absent values are tolerated (D87); a present
/// empty secret, non-http(s) URL, out-of-range `monid_max_cost_usd`, empty `model` or
/// non-integer `llm_max_tokens` is `invalid_setting`.
fn validate_settings(
    monid_api_key: Option<&str>,
    openrouter_api_key: Option<&str>,
    model: Option<&str>,
    monid_max_cost_usd: Option<&str>,
    monid_base_url: Option<&str>,
    llm_base_url: Option<&str>,
    llm_max_tokens: Option<&str>,
) -> Result<(), ProviderError> {
    for (name, value) in [
        ("monid_api_key", monid_api_key),
        ("openrouter_api_key", openrouter_api_key),
    ] {
        if let Some(value) = value
            && value.trim().is_empty()
        {
            return Err(provider_error(
                400,
                "invalid_setting",
                format!("{name} must not be empty"),
            ));
        }
    }
    if let Some(model) = model
        && model.trim().is_empty()
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "model must not be empty",
        ));
    }
    if let Some(value) = parse_number_setting("monid_max_cost_usd", monid_max_cost_usd)?
        && !valid_max_cost(value)
    {
        return Err(provider_error(
            400,
            "invalid_setting",
            "monid_max_cost_usd must be between 0 and 1000",
        ));
    }
    for (name, value) in [
        ("monid_base_url", monid_base_url),
        ("llm_base_url", llm_base_url),
    ] {
        if let Some(value) = value {
            let trimmed = value.trim();
            if trimmed.is_empty() || !valid_http_url(trimmed) {
                return Err(provider_error(
                    400,
                    "invalid_setting",
                    format!("{name} must be an http(s) URL"),
                ));
            }
        }
    }
    if llm_max_tokens.is_some() {
        parse_llm_max_tokens(llm_max_tokens)?;
    }
    Ok(())
}

fn runtime() -> Result<Runtime, ProviderError> {
    let monid_max_cost_usd = parse_number_setting(
        "monid_max_cost_usd",
        host_api::get_setting("monid_max_cost_usd").as_deref(),
    )?
    .unwrap_or(DEFAULT_MONID_MAX_COST_USD);
    if !valid_max_cost(monid_max_cost_usd) {
        return Err(provider_error(
            400,
            "invalid_setting",
            "monid_max_cost_usd must be between 0 and 1000",
        ));
    }
    let llm_max_tokens = parse_llm_max_tokens(host_api::get_setting("llm_max_tokens").as_deref())?;
    let model = setting_nonempty("model").unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let monid_base_url = setting_nonempty("monid_base_url")
        .unwrap_or_else(|| DEFAULT_MONID_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    if !valid_http_url(&monid_base_url) {
        return Err(provider_error(
            400,
            "invalid_setting",
            "monid_base_url must be an http(s) URL",
        ));
    }
    let llm_base_url = setting_nonempty("llm_base_url")
        .unwrap_or_else(|| DEFAULT_LLM_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    if !valid_http_url(&llm_base_url) {
        return Err(provider_error(
            400,
            "invalid_setting",
            "llm_base_url must be an http(s) URL",
        ));
    }
    Ok(Runtime {
        monid_api_key: setting_nonempty("monid_api_key"),
        openrouter_api_key: setting_nonempty("openrouter_api_key"),
        model,
        monid_max_cost_usd,
        monid_base_url,
        llm_base_url,
        llm_max_tokens,
    })
}

pub(crate) fn parse_envelope(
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

pub(crate) fn json_bytes(value: &Value) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))
}

/// Percent-encodes a URL path segment (unreserved `[A-Za-z0-9-._~]` kept).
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

/// Maps a host `http-fetch` transport error to a provider error: timeout-shaped messages
/// become `{504, "timeout"}`, everything else `{502, "upstream_error"}`.
pub(crate) fn host_error(error: String) -> ProviderError {
    let lower = error.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") || lower.contains("deadline") {
        provider_error(504, "timeout", error)
    } else {
        provider_error(502, "upstream_error", error)
    }
}

pub(crate) fn http_fetch(
    request: host_api::HttpRequest,
) -> Result<host_api::HttpResponse, ProviderError> {
    host_api::http_fetch(&request).map_err(host_error)
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        let monid_api_key = host_api::get_setting("monid_api_key");
        let openrouter_api_key = host_api::get_setting("openrouter_api_key");
        let model = host_api::get_setting("model");
        let monid_max_cost_usd = host_api::get_setting("monid_max_cost_usd");
        let monid_base_url = host_api::get_setting("monid_base_url");
        let llm_base_url = host_api::get_setting("llm_base_url");
        let llm_max_tokens = host_api::get_setting("llm_max_tokens");
        validate_settings(
            monid_api_key.as_deref(),
            openrouter_api_key.as_deref(),
            model.as_deref(),
            monid_max_cost_usd.as_deref(),
            monid_base_url.as_deref(),
            llm_base_url.as_deref(),
            llm_max_tokens.as_deref(),
        )?;
        for (name, value) in [
            ("monid_api_key", &monid_api_key),
            ("openrouter_api_key", &openrouter_api_key),
        ] {
            if value.is_none() {
                host_api::log(
                    host_api::LogLevel::Warn,
                    &format!("jobs: {name} is not set; set it before invoking"),
                );
            }
        }
        Ok(InstallReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        match call.surface {
            Surface::Tool => {}
            _ => {
                return Err(provider_error(
                    400,
                    "unsupported_surface",
                    "jobs supports tool entries only",
                ));
            }
        }
        let runtime = runtime()?;
        tools::opaque(&call, &runtime).await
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
        assert_eq!(
            descriptor.hosts,
            vec!["api.monid.ai".to_string(), "openrouter.ai".to_string()]
        );
        assert_eq!(descriptor.entries.len(), 7);
        assert!(
            descriptor
                .entries
                .iter()
                .all(|entry| entry.kind == EntryKind::Tool)
        );
        let names: Vec<&str> = descriptor
            .settings
            .iter()
            .map(|setting| setting.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "monid_api_key",
                "openrouter_api_key",
                "model",
                "monid_max_cost_usd",
                "monid_base_url",
                "llm_base_url",
                "llm_max_tokens",
            ]
        );
        assert_eq!(descriptor.settings[0].kind, SettingKind::Secret);
        assert!(descriptor.settings[0].required);
        assert_eq!(descriptor.settings[0].default, None);
        assert_eq!(descriptor.settings[1].kind, SettingKind::Secret);
        assert!(descriptor.settings[1].required);
        assert_eq!(descriptor.settings[2].kind, SettingKind::String);
        assert!(!descriptor.settings[2].required);
        assert_eq!(
            descriptor.settings[2].default.as_deref(),
            Some(DEFAULT_MODEL)
        );
        assert_eq!(descriptor.settings[3].kind, SettingKind::Number);
        assert_eq!(descriptor.settings[3].default.as_deref(), Some("0.05"));
        assert_eq!(descriptor.settings[4].kind, SettingKind::Url);
        assert_eq!(
            descriptor.settings[4].default.as_deref(),
            Some(DEFAULT_MONID_BASE_URL)
        );
        assert_eq!(descriptor.settings[5].kind, SettingKind::Url);
        assert_eq!(
            descriptor.settings[5].default.as_deref(),
            Some(DEFAULT_LLM_BASE_URL)
        );
        assert_eq!(descriptor.settings[6].kind, SettingKind::Number);
        assert_eq!(descriptor.settings[6].default.as_deref(), Some("2048"));

        assert_eq!(descriptor.skills.len(), 1);
        let skill = &descriptor.skills[0];
        assert_eq!(skill.name, "jobs");
        assert!(!skill.description.is_empty());
        assert_eq!(skill.files.len(), 1);
        assert_eq!(skill.files[0].path, "SKILL.md");
        assert!(skill.files[0].contents.starts_with("---\nname: jobs\n"));
        assert!(skill.files[0].contents.contains("description:"));
        for tool in [
            "jobs_interview",
            "jobs_resume",
            "jobs_search",
            "jobs_match",
            "jobs_salary",
            "jobs_cover",
            "jobs_submit",
        ] {
            assert!(
                skill.files[0].contents.contains(tool),
                "{tool} missing from skill"
            );
        }
        assert!(skill.files[0].contents.contains("monid_max_cost_usd"));
        assert!(
            skill.files[0].contents.contains("never invent")
                || skill.files[0].contents.contains("Never invent")
        );
        assert!(skill_frontmatter_valid_mirror(&skill.files[0].contents));
        assert!(skill.files[0].contents.len() <= 128 * 1024);
    }

    #[test]
    fn settings_validation_accepts_defaults_and_rejects_bad_values() {
        assert!(validate_settings(None, None, None, None, None, None, None).is_ok());
        assert!(
            validate_settings(
                Some("monid-key"),
                Some("or-key"),
                Some(DEFAULT_MODEL),
                Some("0.05"),
                Some(DEFAULT_MONID_BASE_URL),
                Some(DEFAULT_LLM_BASE_URL),
                Some("2048"),
            )
            .is_ok()
        );
        assert!(
            validate_settings(
                Some("key"),
                Some("key"),
                Some("deepseek/deepseek-v4.1-flash-1214"),
                Some("0"),
                Some("http://127.0.0.1:8080"),
                Some("http://127.0.0.1:8081/v1"),
                Some("1"),
            )
            .is_ok()
        );
        assert_eq!(
            validate_settings(Some("  "), None, None, None, None, None, None)
                .expect_err("empty monid key")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            validate_settings(None, Some(""), None, None, None, None, None)
                .expect_err("empty openrouter key")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            validate_settings(None, None, Some("  "), None, None, None, None)
                .expect_err("empty model")
                .code,
            "invalid_setting"
        );
        for bad in ["abc", "-1", "1000.5", "inf", "NaN"] {
            assert_eq!(
                validate_settings(None, None, None, Some(bad), None, None, None)
                    .expect_err("bad max cost")
                    .code,
                "invalid_setting",
                "{bad}"
            );
        }
        for bad in ["ftp://x", "https://", "not a url"] {
            assert_eq!(
                validate_settings(None, None, None, None, Some(bad), None, None)
                    .expect_err("bad monid url")
                    .code,
                "invalid_setting"
            );
            assert_eq!(
                validate_settings(None, None, None, None, None, Some(bad), None)
                    .expect_err("bad llm url")
                    .code,
                "invalid_setting"
            );
        }
        for bad in ["0", "-5", "1.5", "40000", "abc", "NaN"] {
            assert_eq!(
                validate_settings(None, None, None, None, None, None, Some(bad))
                    .expect_err("bad llm max tokens")
                    .code,
                "invalid_setting",
                "{bad}"
            );
        }
        assert!(
            validate_settings(None, None, None, Some("1000"), None, None, Some("32768")).is_ok()
        );
    }

    #[test]
    fn parse_number_and_max_tokens_helpers() {
        assert_eq!(parse_number_setting("x", None).expect("none"), None);
        assert_eq!(parse_number_setting("x", Some("  ")).expect("blank"), None);
        assert_eq!(
            parse_number_setting("x", Some(" 0.25 ")).expect("num"),
            Some(0.25)
        );
        assert_eq!(
            parse_number_setting("x", Some("nope"))
                .expect_err("bad")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            parse_number_setting("x", Some("NaN"))
                .expect_err("nan")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            parse_llm_max_tokens(None).expect("default"),
            DEFAULT_LLM_MAX_TOKENS as u32
        );
        assert_eq!(
            parse_llm_max_tokens(Some("  ")).expect("blank"),
            DEFAULT_LLM_MAX_TOKENS as u32
        );
        assert_eq!(parse_llm_max_tokens(Some(" 2048 ")).expect("ok"), 2048);
        assert_eq!(
            parse_llm_max_tokens(Some("1200.0")).expect("integral float"),
            1200
        );
        assert_eq!(
            parse_llm_max_tokens(Some("0")).expect_err("zero").code,
            "invalid_setting"
        );
        assert_eq!(
            parse_llm_max_tokens(Some("12.5"))
                .expect_err("fraction")
                .code,
            "invalid_setting"
        );
        assert_eq!(
            parse_llm_max_tokens(Some("99999"))
                .expect_err("too big")
                .code,
            "invalid_setting"
        );
    }

    #[test]
    fn valid_max_cost_bounds_and_url_validation() {
        assert!(valid_max_cost(0.0));
        assert!(valid_max_cost(0.05));
        assert!(valid_max_cost(1000.0));
        assert!(!valid_max_cost(-0.001));
        assert!(!valid_max_cost(1000.001));
        assert!(!valid_max_cost(f64::NAN));
        assert!(!valid_max_cost(f64::INFINITY));

        assert!(valid_http_url("https://api.monid.ai"));
        assert!(valid_http_url("https://openrouter.ai/api/v1"));
        assert!(valid_http_url("http://127.0.0.1:8080/base"));
        assert!(valid_http_url("https://[::1]:8443"));
        assert!(!valid_http_url("ftp://x"));
        assert!(!valid_http_url("https://"));
        assert!(!valid_http_url("https://x:port"));
        assert!(!valid_http_url("not a url"));
    }

    #[test]
    fn truncate_percent_encode_and_host_error_mapping() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate(&"x".repeat(20), 5), "xxxxx…");
        assert_eq!(percent_encode("a b/c?d"), "a%20b%2Fc%3Fd");
        assert_eq!(percent_encode("run-1.ok_~"), "run-1.ok_~");

        let timeout = host_error("request timed out after 60s".to_string());
        assert_eq!(timeout.status, 504);
        assert_eq!(timeout.code, "timeout");
        let deadline = host_error("deadline exceeded".to_string());
        assert_eq!(deadline.status, 504);
        let other = host_error("connection refused".to_string());
        assert_eq!(other.status, 502);
        assert_eq!(other.code, "upstream_error");
    }
}
