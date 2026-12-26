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

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DEFAULT_BASE_URL: &str = "https://queue.fal.run";
const CATALOG_TTL_S: u32 = 86400;
const SNAPSHOT_PATH: &str = "/data/catalog.json";
const SNAPSHOT_SCHEMA_VERSION: u64 = 1;
const MAX_ENTRIES: usize = 8192;
const DEFAULT_API_BASE_URL: &str = "https://api.fal.ai";
const DEFAULT_FAL_BASE_URL: &str = "https://fal.ai";
const FAL_MODELS_PAGE_LIMIT: usize = 100;
const MAX_SYNC_PAGES: usize = 500;
const MAX_PRICING_PAGES: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 2400;
const MAX_DYNAMIC_TAGS: usize = 16;
const GENERIC_MEDIA_INPUT_SCHEMA: &str = r###"{"type":"object","properties":{},"additionalProperties":true,"description":"Generic fal media endpoint input; call fal_schema with endpoint_id to read the endpoint JSON Schema."}"###;
const FAL_SCHEMA_INPUT_SCHEMA: &str = r###"{"type":"object","properties":{"endpoint_id":{"type":"string","description":"fal endpoint id, e.g. testorg/model-one"}},"required":["endpoint_id"],"additionalProperties":true}"###;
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
        entries: describe_entries(),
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
            setting(
                "api_base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_API_BASE_URL),
                "fal model listing API base URL (sync)",
            ),
            setting(
                "fal_base_url",
                SettingKind::Url,
                false,
                Some(DEFAULT_FAL_BASE_URL),
                "fal.ai pricing and OpenAPI base URL (sync, fal_schema)",
            ),
        ],
        hosts: vec![
            "queue.fal.run".to_string(),
            "api.fal.ai".to_string(),
            "fal.ai".to_string(),
        ],
        dependencies: vec![],
        catalog_ttl_s: CATALOG_TTL_S,
        oauth: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DynamicEntry {
    name: String,
    endpoint_id: String,
    description: String,
    tags: Vec<String>,
}

fn slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_underscore = false;
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
            last_underscore = false;
        } else if c == '_' || !last_underscore {
            if !out.is_empty() {
                out.push('_');
            }
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn dynamic_entry_name(endpoint_id: &str) -> String {
    format!("fal_{}", slug(endpoint_id))
}

fn fal_schema_entry() -> Entry {
    Entry {
        kind: EntryKind::Tool,
        manifest: Manifest {
            name: "fal_schema".to_string(),
            description: "Fetch the fal Queue OpenAPI schema (JSON Schema for an endpoint's input and output) for a fal endpoint id such as testorg/model-one; call before invoking a dynamic fal_* media entry.".to_string(),
            input_schema: FAL_SCHEMA_INPUT_SCHEMA.to_string(),
            output_schema: None,
            tags: vec!["fal".to_string(), "schema".to_string(), "openapi".to_string()],
            price: price_rules(&[("calls", 0.0, 1.0)]),
            timeout_ms: None,
        },
    }
}

fn dynamic_entry_to_descriptor(entry: &DynamicEntry) -> Entry {
    Entry {
        kind: EntryKind::Media,
        manifest: Manifest {
            name: entry.name.clone(),
            description: entry.description.clone(),
            input_schema: GENERIC_MEDIA_INPUT_SCHEMA.to_string(),
            output_schema: None,
            tags: entry.tags.clone(),
            price: price_rules(&[]),
            timeout_ms: None,
        },
    }
}

fn entries_with_dynamic(dynamic: Option<Vec<DynamicEntry>>) -> Vec<Entry> {
    let mut entries = opaque::entries();
    entries.push(fal_schema_entry());
    if let Some(dynamic) = dynamic {
        let mut seen: BTreeSet<String> = entries
            .iter()
            .map(|entry| entry.manifest.name.clone())
            .collect();
        for entry in dynamic {
            if seen.insert(entry.name.clone()) {
                entries.push(dynamic_entry_to_descriptor(&entry));
            }
        }
    }
    entries
}

fn describe_entries() -> Vec<Entry> {
    entries_with_dynamic(load_snapshot(Path::new(SNAPSHOT_PATH)))
}

fn snapshot_value(entries: &[DynamicEntry]) -> Value {
    json!({
        "schema_version": SNAPSHOT_SCHEMA_VERSION,
        "entries": entries.iter().map(|entry| json!({
            "name": entry.name,
            "endpoint_id": entry.endpoint_id,
            "description": entry.description,
            "tags": entry.tags,
        })).collect::<Vec<_>>(),
    })
}

fn parse_snapshot(value: &Value) -> Option<Vec<DynamicEntry>> {
    if value.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return None;
    }
    let items = value.get("entries")?.as_array()?;
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && name.chars().count() <= 128)
        else {
            continue;
        };
        let Some(endpoint_id) = item
            .get("endpoint_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or(name);
        let tags = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .take(MAX_DYNAMIC_TAGS)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !seen.insert(name.to_string()) {
            continue;
        }
        entries.push(DynamicEntry {
            name: name.to_string(),
            endpoint_id: endpoint_id.to_string(),
            description: description.to_string(),
            tags,
        });
    }
    Some(entries)
}

fn load_snapshot(path: &Path) -> Option<Vec<DynamicEntry>> {
    let contents = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&contents).ok()?;
    parse_snapshot(&value)
}

fn save_snapshot(path: &Path, entries: &[DynamicEntry]) -> Result<(), ProviderError> {
    let bytes = serde_json::to_vec(&snapshot_value(entries))
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    let tmp = format!("{}.tmp", path.display());
    std::fs::write(&tmp, &bytes)
        .map_err(|error| provider_error(500, "io_error", format!("write {tmp}: {error}")))?;
    std::fs::rename(&tmp, path)
        .map_err(|error| provider_error(500, "io_error", format!("rename {tmp}: {error}")))?;
    Ok(())
}

/// Maps one `api.fal.ai/v1/models` endpoint to a dynamic media entry (generic schema,
/// empty price rules) with the optional pricing prose appended to the description.
fn map_endpoint(endpoint: &Value, pricing: Option<&str>) -> Option<DynamicEntry> {
    let endpoint_id = endpoint
        .get("endpoint_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    let slug = slug(endpoint_id);
    if slug.is_empty() {
        return None;
    }
    let metadata = endpoint.get("metadata").and_then(Value::as_object);
    let display_name = metadata
        .and_then(|metadata| metadata.get("display_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let description = metadata
        .and_then(|metadata| metadata.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let model_url = metadata
        .and_then(|metadata| metadata.get("model_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty());
    let mut text = String::new();
    if let Some(display_name) = display_name {
        text.push_str(display_name);
        if description.is_some() {
            text.push_str(" — ");
        }
    }
    if let Some(description) = description {
        text.push_str(description);
    }
    if text.is_empty() {
        text.push_str(endpoint_id);
    }
    if let Some(model_url) = model_url {
        text.push_str(&format!(
            " (fal endpoint {endpoint_id}; model_url: {model_url})"
        ));
    } else {
        text.push_str(&format!(" (fal endpoint {endpoint_id})"));
    }
    if let Some(pricing) = pricing.map(str::trim).filter(|text| !text.is_empty()) {
        text.push_str(" Pricing: ");
        text.push_str(&pricing.replace(['\n', '\r', '\t'], " "));
    }
    let description = truncate(&text, MAX_DESCRIPTION_CHARS);

    let mut tags = vec!["fal".to_string(), "media".to_string()];
    let mut push_tag = |tag: &str| {
        let tag = tag.trim();
        if !tag.is_empty() && tags.len() < MAX_DYNAMIC_TAGS && !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    };
    if let Some(category) = metadata
        .and_then(|metadata| metadata.get("category"))
        .and_then(Value::as_str)
    {
        push_tag(category);
    }
    if let Some(metadata_tags) = metadata
        .and_then(|metadata| metadata.get("tags"))
        .and_then(Value::as_array)
    {
        for tag in metadata_tags.iter().filter_map(Value::as_str) {
            push_tag(tag);
        }
    }
    Some(DynamicEntry {
        name: dynamic_entry_name(endpoint_id),
        endpoint_id: endpoint_id.to_string(),
        description,
        tags,
    })
}

pub(crate) fn dynamic_endpoint_for_entry(name: &str) -> Option<String> {
    load_snapshot(Path::new(SNAPSHOT_PATH))?
        .into_iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.endpoint_id)
}

fn should_sync_with(api_key: Option<&str>) -> Option<String> {
    api_key
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

/// The injectable host HTTP seam used by the sync path (production: `host_api::http_fetch`;
/// unit tests: canned responses).
type HostFetch<'a> = &'a dyn Fn(&host_api::HttpRequest) -> Result<host_api::HttpResponse, String>;

fn fetch_via(
    fetch: HostFetch<'_>,
    request: host_api::HttpRequest,
) -> Result<host_api::HttpResponse, ProviderError> {
    fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))
}

fn fetch_models_page_with(
    fetch: HostFetch<'_>,
    cursor: Option<&str>,
    api_key: &str,
    api_base: &str,
) -> Result<Value, ProviderError> {
    let mut url = format!("{api_base}/v1/models?limit={FAL_MODELS_PAGE_LIMIT}");
    if let Some(cursor) = cursor {
        url.push_str("&cursor=");
        url.push_str(&percent_encode(cursor));
    }
    let request = host_api::HttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![
            ("authorization".to_string(), format!("Key {api_key}")),
            ("accept".to_string(), "application/json".to_string()),
        ],
        body: None,
    };
    let response = fetch_via(fetch, request)?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    parse_json_body(&response.body)
}

fn fetch_all_endpoints_with(
    fetch: HostFetch<'_>,
    api_key: &str,
    api_base: &str,
) -> Result<Vec<Value>, ProviderError> {
    let mut endpoints = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen_cursors = BTreeSet::new();
    for _ in 0..MAX_SYNC_PAGES {
        let value = fetch_models_page_with(fetch, cursor.as_deref(), api_key, api_base)?;
        let Some(models) = value.get("models").and_then(Value::as_array) else {
            return Err(provider_error(
                502,
                "upstream_error",
                "fal models response has no models array",
            ));
        };
        endpoints.extend(models.iter().cloned());
        let has_more = value
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !has_more {
            return Ok(endpoints);
        }
        let next = value
            .get("next_cursor")
            .and_then(|cursor| match cursor {
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .filter(|cursor| !cursor.is_empty())
            .ok_or_else(|| {
                provider_error(
                    502,
                    "upstream_error",
                    "fal models response has has_more but no next_cursor",
                )
            })?;
        if !seen_cursors.insert(next.clone()) {
            return Err(provider_error(
                502,
                "upstream_error",
                "fal models pagination cursor repeated",
            ));
        }
        cursor = Some(next);
    }
    Err(provider_error(
        502,
        "upstream_error",
        "fal models pagination exceeded page limit",
    ))
}

/// Best-effort fetch of `fal.ai/api/models` pricing prose (37 pages of 40) keyed by
/// endpoint id; failures are logged and leave the affected entries without prose.
fn fetch_pricing_prose_with(
    fetch: HostFetch<'_>,
    needed: &BTreeSet<String>,
    fal_base: &str,
) -> BTreeMap<String, String> {
    let mut pricing = BTreeMap::new();
    let mut page = 1u64;
    while page <= MAX_PRICING_PAGES as u64 {
        let url = format!("{fal_base}/api/models?page={page}");
        let request = host_api::HttpRequest {
            method: "GET".to_string(),
            url,
            headers: vec![("accept".to_string(), "application/json".to_string())],
            body: None,
        };
        let response = match fetch_via(fetch, request) {
            Ok(response) => response,
            Err(error) => {
                host_api::log(
                    host_api::LogLevel::Warn,
                    &format!("fal: pricing prose fetch failed: {}", error.message),
                );
                break;
            }
        };
        if response.status != 200 {
            host_api::log(
                host_api::LogLevel::Warn,
                &format!(
                    "fal: pricing prose page {page} returned HTTP {}",
                    response.status
                ),
            );
            break;
        }
        let value = match parse_json_body(&response.body) {
            Ok(value) => value,
            Err(error) => {
                host_api::log(
                    host_api::LogLevel::Warn,
                    &format!(
                        "fal: pricing prose page {page} invalid JSON: {}",
                        error.message
                    ),
                );
                break;
            }
        };
        let Some(items) = value.get("items").and_then(Value::as_array) else {
            break;
        };
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if !needed.contains(id) {
                continue;
            }
            let prose = item
                .get("pricingInfoOverride")
                .and_then(Value::as_str)
                .or_else(|| item.get("billingMessage").and_then(Value::as_str))
                .map(str::trim)
                .filter(|text| !text.is_empty());
            if let Some(prose) = prose {
                pricing.insert(id.to_string(), prose.to_string());
            }
        }
        let pages = value.get("pages").and_then(Value::as_u64).unwrap_or(page);
        if page >= pages || items.is_empty() {
            break;
        }
        page += 1;
    }
    pricing
}

fn select_dynamic_endpoints(endpoints: &[Value], max_dynamic: usize) -> Vec<&Value> {
    let curated: BTreeSet<&str> = opaque::endpoint_ids().collect();
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    for endpoint in endpoints {
        let Some(id) = endpoint
            .get("endpoint_id")
            .and_then(Value::as_str)
            .map(str::trim)
        else {
            continue;
        };
        if id.is_empty() || curated.contains(id) {
            continue;
        }
        if seen.insert(id.to_string()) {
            selected.push(endpoint);
        }
        if selected.len() >= max_dynamic {
            break;
        }
    }
    selected
}

/// `sync()`: fetch all `api.fal.ai/v1/models` cursor pages, merge `fal.ai/api/models`
/// pricing prose when available, skip the curated endpoint ids, and write the snapshot
/// atomically. A missing required `api_key` is a no-op (D147); authenticated listing
/// avoids the provider's unauthenticated rate limit.
/// Fetches and maps every dynamic endpoint (cursor pages, pricing-prose merge, curated
/// skip, `MAX_ENTRIES` cap); returns the entries plus the count with pricing prose.
fn catalog_entries_with(
    fetch: HostFetch<'_>,
    api_key: &str,
    api_base: &str,
    fal_base: &str,
) -> Result<(Vec<DynamicEntry>, usize), ProviderError> {
    let endpoints = fetch_all_endpoints_with(fetch, api_key, api_base)?;
    let static_entries = opaque::entries().len() + 1;
    let max_dynamic = MAX_ENTRIES.saturating_sub(static_entries);
    let selected = select_dynamic_endpoints(&endpoints, max_dynamic);
    let needed: BTreeSet<String> = selected
        .iter()
        .filter_map(|endpoint| {
            endpoint
                .get("endpoint_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        })
        .collect();
    if selected.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "fal returned no endpoints",
        ));
    }
    let pricing = fetch_pricing_prose_with(fetch, &needed, fal_base);
    let mut seen_names = BTreeSet::new();
    let mut entries = Vec::with_capacity(selected.len());
    for endpoint in &selected {
        let Some(id) = endpoint.get("endpoint_id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(entry) = map_endpoint(endpoint, pricing.get(id).map(String::as_str))
            && seen_names.insert(entry.name.clone())
        {
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "fal returned no valid endpoints",
        ));
    }
    Ok((entries, pricing.len()))
}

fn sync_catalog() -> Result<SyncReport, ProviderError> {
    let Some(api_key) = should_sync_with(setting_nonempty("api_key").as_deref()) else {
        return Ok(SyncReport { message: None });
    };
    let api_base = setting_base_url("api_base_url", DEFAULT_API_BASE_URL);
    let fal_base = setting_base_url("fal_base_url", DEFAULT_FAL_BASE_URL);
    let fetch = |request: &host_api::HttpRequest| host_api::http_fetch(request);
    let (entries, pricing) = catalog_entries_with(&fetch, &api_key, &api_base, &fal_base)?;
    save_snapshot(Path::new(SNAPSHOT_PATH), &entries)?;
    Ok(SyncReport {
        message: Some(format!(
            "synced {} endpoints ({} with pricing prose)",
            entries.len(),
            pricing
        )),
    })
}

fn fal_schema_call(call: &Invocation) -> Result<CallResult, ProviderError> {
    let entry = call.entry.as_deref().unwrap_or("");
    if entry != "fal_schema" {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("unknown tool entry `{entry}`"),
        ));
    }
    let request = parse_envelope(&call.payload, OPAQUE_REQUEST_SCHEMA, "tool")?;
    let args = match request.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(object)) => object.clone(),
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                "opaque payload arguments must be a JSON object",
            ));
        }
    };
    let endpoint_id = args
        .get("endpoint_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            provider_error(400, "invalid_request", "fal_schema requires `endpoint_id`")
        })?;
    let fal_base = setting_base_url("fal_base_url", DEFAULT_FAL_BASE_URL);
    let url = format!(
        "{fal_base}/api/openapi/queue/openapi.json?endpoint_id={}",
        percent_encode(endpoint_id)
    );
    let response = fetch(host_api::HttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![("accept".to_string(), "application/json".to_string())],
        body: None,
    })?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let _: Value = parse_json_body(&response.body)?;
    let text = String::from_utf8_lossy(&response.body).to_string();
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": [{"type": "text", "text": text}],
        "is_error": false,
        "usage": {"measures": {"calls": 1}},
    });
    let bytes = serde_json::to_vec(&out)
        .map_err(|error| provider_error(500, "internal", format!("serialize response: {error}")))?;
    Ok(CallResult::Complete(bytes))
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

fn setting_base_url(name: &str, default: &str) -> String {
    setting_nonempty(name)
        .unwrap_or_else(|| default.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn validate_optional_url(name: &str, value: Option<&str>) -> Result<(), ProviderError> {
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
        let api_base_url = host_api::get_setting("api_base_url");
        let fal_base_url = host_api::get_setting("fal_base_url");
        validate_settings(
            api_key.as_deref(),
            base_url.as_deref(),
            start_timeout_s.as_deref(),
            poll_ms.as_deref(),
        )?;
        validate_optional_url("api_base_url", api_base_url.as_deref())?;
        validate_optional_url("fal_base_url", fal_base_url.as_deref())?;
        if api_key.is_none() {
            host_api::log(
                host_api::LogLevel::Warn,
                "fal: api_key is not set; set it before invoking",
            );
        }
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        sync_catalog()
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        match call.surface {
            Surface::Tool => return fal_schema_call(&call),
            Surface::Media => {}
            _ => {
                return Err(provider_error(
                    400,
                    "unsupported_surface",
                    "fal supports media entries and the fal_schema tool",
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
        assert_eq!(
            descriptor.hosts,
            vec![
                "queue.fal.run".to_string(),
                "api.fal.ai".to_string(),
                "fal.ai".to_string()
            ]
        );
        assert!(descriptor.dependencies.is_empty());
        assert_eq!(descriptor.catalog_ttl_s, CATALOG_TTL_S);
        assert_eq!(CATALOG_TTL_S, 86400);
        assert_eq!(descriptor.entries.len(), 9);
        let schema_entry = descriptor
            .entries
            .iter()
            .find(|entry| entry.manifest.name == "fal_schema")
            .expect("fal_schema entry");
        assert_eq!(schema_entry.kind, EntryKind::Tool);
        assert_eq!(descriptor.settings.len(), 6);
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
        assert_eq!(descriptor.settings[4].name, "api_base_url");
        assert_eq!(descriptor.settings[4].kind, SettingKind::Url);
        assert!(!descriptor.settings[4].required);
        assert_eq!(
            descriptor.settings[4].default.as_deref(),
            Some(DEFAULT_API_BASE_URL)
        );
        assert_eq!(descriptor.settings[5].name, "fal_base_url");
        assert_eq!(descriptor.settings[5].kind, SettingKind::Url);
        assert!(!descriptor.settings[5].required);
        assert_eq!(
            descriptor.settings[5].default.as_deref(),
            Some(DEFAULT_FAL_BASE_URL)
        );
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
    fn temp_snapshot(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "atomic-router-fal-test-{}-{name}.json",
            std::process::id()
        ))
    }

    fn sample_endpoint(endpoint_id: &str) -> Value {
        json!({
            "endpoint_id": endpoint_id,
            "metadata": {
                "display_name": "Nano Banana 3 Edit",
                "category": "image-to-image",
                "description": "Edit images with text instructions.",
                "tags": ["image editing", "image to image"],
                "model_url": format!("https://fal.run/{endpoint_id}")
            }
        })
    }

    #[test]
    fn snapshot_round_trips_dynamic_entries() {
        let path = temp_snapshot("round-trip");
        let _ = std::fs::remove_file(&path);
        assert!(load_snapshot(&path).is_none(), "absent snapshot");

        let entries = vec![DynamicEntry {
            name: "fal_google_nano-banana-3_edit".to_string(),
            endpoint_id: "google/nano-banana-3/edit".to_string(),
            description: "Nano Banana 3 Edit — Edit images. Pricing: $0.15".to_string(),
            tags: vec![
                "fal".to_string(),
                "media".to_string(),
                "image-to-image".to_string(),
            ],
        }];
        save_snapshot(&path, &entries).expect("save");
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(raw["schema_version"], 1);
        assert_eq!(raw["entries"].as_array().expect("entries").len(), 1);
        assert_eq!(
            raw["entries"][0]["endpoint_id"],
            "google/nano-banana-3/edit"
        );
        let loaded = load_snapshot(&path).expect("valid snapshot");
        assert_eq!(loaded, entries);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn maps_endpoint_with_generic_schema_empty_price_and_pricing_prose() {
        let endpoint = sample_endpoint("google/nano-banana-3/edit");
        let entry = map_endpoint(
            &endpoint,
            Some("Pricing per output image is **$0.15**.\nExtra line"),
        )
        .expect("entry");
        assert_eq!(entry.name, "fal_google_nano-banana-3_edit");
        assert_eq!(entry.endpoint_id, "google/nano-banana-3/edit");
        assert!(entry.description.contains("Nano Banana 3 Edit"));
        assert!(
            entry
                .description
                .contains("Edit images with text instructions.")
        );
        assert!(
            entry
                .description
                .contains("model_url: https://fal.run/google/nano-banana-3/edit")
        );
        assert!(
            entry
                .description
                .contains("Pricing: Pricing per output image is **$0.15**.")
        );
        assert!(!entry.description.contains('\n'));
        assert_eq!(entry.tags[0], "fal");
        assert_eq!(entry.tags[1], "media");
        assert!(entry.tags.contains(&"image-to-image".to_string()));
        assert!(entry.tags.contains(&"image editing".to_string()));

        let descriptor_entry = dynamic_entry_to_descriptor(&entry);
        assert_eq!(descriptor_entry.kind, EntryKind::Media);
        assert_eq!(
            descriptor_entry.manifest.input_schema,
            GENERIC_MEDIA_INPUT_SCHEMA
        );
        assert!(descriptor_entry.manifest.output_schema.is_none());
        assert_eq!(descriptor_entry.manifest.price.currency, "USD");
        assert!(descriptor_entry.manifest.price.rules.is_empty());

        // Long descriptions are bounded; empty metadata still yields a description.
        let minimal = json!({"endpoint_id": "acme/model", "metadata": {}});
        let entry = map_endpoint(&minimal, None).expect("minimal");
        assert_eq!(entry.name, "fal_acme_model");
        assert!(entry.description.contains("acme/model"));
        let long = json!({
            "endpoint_id": "acme/long",
            "metadata": {"description": "x".repeat(5000)}
        });
        let entry = map_endpoint(&long, None).expect("long");
        assert!(entry.description.chars().count() <= MAX_DESCRIPTION_CHARS + 1);
    }

    #[test]
    fn skips_curated_endpoint_ids_and_dedupes() {
        let endpoints = vec![
            sample_endpoint("fal-ai/flux/schnell"),
            sample_endpoint("google/nano-banana-3/edit"),
            sample_endpoint("google/nano-banana-3/edit"),
            sample_endpoint("fal-ai/pixverse/v6/text-to-video"),
            sample_endpoint("acme/other"),
        ];
        let selected = select_dynamic_endpoints(&endpoints, 100);
        let ids: Vec<&str> = selected
            .iter()
            .filter_map(|endpoint| endpoint["endpoint_id"].as_str())
            .collect();
        assert_eq!(ids, vec!["google/nano-banana-3/edit", "acme/other"]);
        let capped = select_dynamic_endpoints(&endpoints, 1);
        assert_eq!(capped.len(), 1);
        for curated in opaque::endpoint_ids() {
            assert!(
                selected
                    .iter()
                    .all(|endpoint| endpoint["endpoint_id"] != curated)
            );
        }
    }

    #[test]
    fn missing_or_malformed_snapshot_falls_back_to_static_entries() {
        let path = temp_snapshot("fallback");
        let _ = std::fs::remove_file(&path);
        assert!(load_snapshot(&path).is_none());
        let static_entries = entries_with_dynamic(None);
        assert_eq!(static_entries.len(), 9);
        let curated_names: Vec<&str> = opaque::ENTRY_NAMES.to_vec();
        for name in curated_names {
            assert!(
                static_entries
                    .iter()
                    .any(|entry| entry.manifest.name == name)
            );
        }
        assert!(
            static_entries
                .iter()
                .any(|entry| entry.manifest.name == "fal_schema")
        );

        for (name, contents) in [
            ("bad-json", "not json"),
            ("wrong-version", r#"{"schema_version":2,"entries":[]}"#),
            ("missing-entries", r#"{"schema_version":1}"#),
            ("bad-entries", r#"{"schema_version":1,"entries":{}}"#),
        ] {
            let bad = temp_snapshot(name);
            std::fs::write(&bad, contents).expect("write");
            assert!(load_snapshot(&bad).is_none(), "{name}");
            let _ = std::fs::remove_file(&bad);
        }
        let bad_entry = temp_snapshot("bad-entry");
        std::fs::write(
            &bad_entry,
            r#"{"schema_version":1,"entries":[{"name":"","endpoint_id":"x"},{"name":"fal_x","endpoint_id":"x","description":"d","tags":["fal"]}]}"#,
        )
        .expect("write");
        let loaded = load_snapshot(&bad_entry).expect("valid with skipped entry");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "fal_x");
        let _ = std::fs::remove_file(&bad_entry);

        // A valid snapshot extends the static entries with dynamic media entries.
        let dynamic = vec![DynamicEntry {
            name: "fal_acme_only".to_string(),
            endpoint_id: "acme/only".to_string(),
            description: "Only".to_string(),
            tags: vec!["fal".to_string(), "media".to_string()],
        }];
        let entries = entries_with_dynamic(Some(dynamic));
        assert_eq!(entries.len(), 10);
        let dynamic_entry = entries
            .iter()
            .find(|entry| entry.manifest.name == "fal_acme_only")
            .expect("dynamic entry");
        assert_eq!(dynamic_entry.kind, EntryKind::Media);
        assert!(dynamic_entry.manifest.price.rules.is_empty());
        assert_eq!(
            dynamic_entry.manifest.input_schema,
            GENERIC_MEDIA_INPUT_SCHEMA
        );
    }

    #[test]
    fn catalog_entries_stay_within_caps() {
        let endpoints: Vec<Value> = (0..1500)
            .map(|index| sample_endpoint(&format!("acme/model-{index}")))
            .collect();
        let max_dynamic = MAX_ENTRIES - (opaque::entries().len() + 1);
        let selected = select_dynamic_endpoints(&endpoints, max_dynamic);
        assert_eq!(selected.len(), 1500);
        let dynamic: Vec<DynamicEntry> = selected
            .iter()
            .filter_map(|endpoint| map_endpoint(endpoint, None))
            .collect();
        let descriptor_entries = entries_with_dynamic(Some(dynamic));
        assert_eq!(descriptor_entries.len(), 1509);
        assert!(descriptor_entries.len() <= 8192);

        let many: Vec<Value> = (0..9000)
            .map(|index| sample_endpoint(&format!("acme/many-{index}")))
            .collect();
        let selected = select_dynamic_endpoints(&many, max_dynamic);
        assert_eq!(selected.len(), max_dynamic);
        let dynamic: Vec<DynamicEntry> = selected
            .iter()
            .filter_map(|endpoint| map_endpoint(endpoint, None))
            .collect();
        let descriptor_entries = entries_with_dynamic(Some(dynamic));
        assert_eq!(descriptor_entries.len(), 8192);
        assert!(descriptor_entries.len() <= 8192);

        let descriptor = descriptor();
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.entries.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.skills.len() <= 16);
        assert!(descriptor.dependencies.len() <= 16);
        assert!(descriptor.catalog_ttl_s <= 2_592_000);
    }

    #[test]
    fn validates_optional_catalog_base_urls() {
        assert!(validate_optional_url("api_base_url", None).is_ok());
        assert!(validate_optional_url("api_base_url", Some("https://api.fal.ai")).is_ok());
        assert!(validate_optional_url("fal_base_url", Some("http://127.0.0.1:8080")).is_ok());
        for bad in ["", "  ", "ftp://x", "https://", "not a url"] {
            assert_eq!(
                validate_optional_url("fal_base_url", Some(bad))
                    .expect_err("bad url")
                    .code,
                "invalid_setting"
            );
        }
    }

    #[test]
    fn sync_noop_without_key() {
        assert_eq!(should_sync_with(None), None);
        assert_eq!(should_sync_with(Some("  ")), None);
        assert_eq!(should_sync_with(Some(" key ")), Some("key".to_string()));
    }
}

#[cfg(test)]
mod catalog_sync_tests {
    use super::*;

    /// Installs the native `host-api.log` import stub (the host import has no backend on
    /// the host target; the sync failure branches log a warning).
    fn install_log_stub() {
        use std::ptr::NonNull;
        use std::sync::Once;
        static INIT: Once = Once::new();
        unsafe extern "C" fn log(_level: i32, _ptr: *mut u8, _len: usize) {}
        INIT.call_once(|| unsafe {
            atomic_router_provider_sdk::wit_bindgen::rt::register_import_resolver(
                |module, name| {
                    if module == "atomic-router:provider/host-api@0.4.0" && name == "log" {
                        NonNull::new(log as *mut ())
                    } else {
                        None
                    }
                },
            );
        });
    }

    fn response(status: u16, body: Value) -> Result<host_api::HttpResponse, String> {
        Ok(host_api::HttpResponse {
            status,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(&body).expect("json"),
        })
    }

    fn endpoint(id: &str, display_name: &str) -> Value {
        json!({
            "endpoint_id": id,
            "metadata": {"display_name": display_name, "description": "desc", "category": "image"}
        })
    }

    #[test]
    fn sync_follows_cursor_pages_merges_pricing_and_writes_snapshot() {
        install_log_stub();
        let pages = std::cell::RefCell::new(vec![
            response(
                200,
                json!({
                    "models": [endpoint("testorg/model-one", "Flux Schnell")],
                    "has_more": true,
                    "next_cursor": "page 2"
                }),
            ),
            response(
                200,
                json!({
                    "models": [
                        endpoint("testorg/model-one", "Flux Schnell duplicate"),
                        endpoint("testorg/model-two", "Kling")
                    ],
                    "has_more": false
                }),
            ),
            // Pricing prose page 1 (only the needed ids are kept).
            response(
                200,
                json!({
                    "items": [
                        {"id": "testorg/model-one", "pricingInfoOverride": " $0.003 / image "},
                        {"id": "testorg/model-two", "billingMessage": "per second"},
                        {"id": "unrelated/endpoint", "pricingInfoOverride": "ignored"}
                    ],
                    "pages": 2
                }),
            ),
            response(
                200,
                json!({"items": [{"id": "testorg/model-two", "pricingInfoOverride": "override wins"}], "pages": 2}),
            ),
        ]);
        let requests = std::cell::RefCell::new(Vec::new());
        let fetch = |request: &host_api::HttpRequest| {
            requests.borrow_mut().push(request.url.clone());
            pages.borrow_mut().remove(0)
        };
        let (entries, pricing) =
            catalog_entries_with(&fetch, "key-123", "https://api.fal.ai", "https://fal.ai")
                .expect("sync catalogs");
        // "testorg/model-one" and "testorg/model-two" map to distinct names; the
        // curated ids (none match) are kept; duplicates keep the first.
        let ids: Vec<&str> = entries
            .iter()
            .map(|entry| entry.endpoint_id.as_str())
            .collect();
        assert_eq!(ids, vec!["testorg/model-one", "testorg/model-two"]);
        assert_eq!(entries[0].name, "fal_testorg_model-one");
        assert_eq!(pricing, 2);
        assert!(
            entries
                .iter()
                .find(|entry| entry.endpoint_id == "testorg/model-one")
                .unwrap()
                .description
                .contains("Pricing: $0.003 / image")
        );
        // Cursor encoded in the second models request and authorization header sent.
        let urls = requests.borrow();
        assert_eq!(urls.len(), 4, "{urls:?}");
        assert!(urls[0].starts_with("https://api.fal.ai/v1/models?limit=100"));
        assert_eq!(
            urls[1],
            "https://api.fal.ai/v1/models?limit=100&cursor=page%202"
        );
        assert_eq!(urls[2], "https://fal.ai/api/models?page=1");
        assert_eq!(urls[3], "https://fal.ai/api/models?page=2");

        // Snapshot round-trip through a temp file.
        let dir = std::env::temp_dir().join(format!("fal-sync-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("catalog.json");
        save_snapshot(&path, &entries).expect("save snapshot");
        let loaded = load_snapshot(&path).expect("load snapshot");
        assert_eq!(loaded.len(), entries.len());
        assert_eq!(loaded[0].endpoint_id, entries[0].endpoint_id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_rejects_repeated_cursor_and_missing_cursor_and_bad_pages() {
        // Repeated cursor → error.
        let pages = std::cell::RefCell::new(vec![
            response(
                200,
                json!({"models": [], "has_more": true, "next_cursor": "loop"}),
            ),
            response(
                200,
                json!({"models": [], "has_more": true, "next_cursor": "loop"}),
            ),
        ]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert_eq!(error.status, 502);
        assert!(
            error.message.contains("cursor repeated"),
            "{}",
            error.message
        );

        // has_more without next_cursor → error.
        let pages =
            std::cell::RefCell::new(vec![response(200, json!({"models": [], "has_more": true}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert!(
            error.message.contains("no next_cursor"),
            "{}",
            error.message
        );

        // Missing models array → error.
        let pages = std::cell::RefCell::new(vec![response(200, json!({"data": []}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert!(
            error.message.contains("no models array"),
            "{}",
            error.message
        );

        // Non-2xx status → upstream error with status.
        let pages = std::cell::RefCell::new(vec![response(429, json!({"error": "slow down"}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert_eq!(error.status, 429);

        // Transport error → 502 upstream_error.
        let fetch = |_: &host_api::HttpRequest| Err("network down".to_string());
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert_eq!(error.status, 502);
        assert!(error.message.contains("network down"), "{}", error.message);
    }

    #[test]
    fn sync_page_limit_and_empty_listing_and_pricing_failures() {
        install_log_stub();
        // Cursor never repeats but keeps chaining: hits MAX_SYNC_PAGES.
        let counter = std::cell::Cell::new(0u64);
        let fetch = |_: &host_api::HttpRequest| {
            let next = counter.get() + 1;
            counter.set(next);
            response(
                200,
                json!({"models": [], "has_more": true, "next_cursor": format!("c{next}")}),
            )
        };
        let error = fetch_all_endpoints_with(&fetch, "key", "https://api.fal.ai").unwrap_err();
        assert!(error.message.contains("page limit"), "{}", error.message);

        // Empty listing → sync error.
        let pages = std::cell::RefCell::new(vec![response(200, json!({"models": []}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = catalog_entries_with(&fetch, "key", "https://api.fal.ai", "https://fal.ai")
            .unwrap_err();
        assert!(error.message.contains("no endpoints"), "{}", error.message);

        // Endpoints that all fail to map → "no valid endpoints".
        let pages = std::cell::RefCell::new(vec![
            response(200, json!({"models": [{"endpoint_id": "!!!"}]})),
            response(200, json!({"items": []})),
        ]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = catalog_entries_with(&fetch, "key", "https://api.fal.ai", "https://fal.ai")
            .unwrap_err();
        assert!(
            error.message.contains("no valid endpoints"),
            "{}",
            error.message
        );

        // Pricing failures are logged and leave entries without prose.
        let needed: BTreeSet<String> = ["fal-ai/x"].into_iter().map(str::to_string).collect();
        for bad in [
            Err("pricing down".to_string()),
            response(503, json!({})),
            Ok(host_api::HttpResponse {
                status: 200,
                headers: vec![],
                body: b"not json".to_vec(),
            }),
            response(200, json!({"items": [{"id": "fal-ai/x"}], "pages": 1})),
        ] {
            let fetch = |_: &host_api::HttpRequest| bad.clone();
            let pricing = fetch_pricing_prose_with(&fetch, &needed, "https://fal.ai");
            assert!(pricing.is_empty(), "{pricing:?}");
        }

        // Pricing stops after the page count advertised by upstream.
        let pages = std::cell::RefCell::new(vec![
            response(
                200,
                json!({"items": [{"id": "fal-ai/x", "pricingInfoOverride": "p1"}], "pages": 2}),
            ),
            response(
                200,
                json!({"items": [{"id": "fal-ai/x", "pricingInfoOverride": "p2"}], "pages": 2}),
            ),
        ]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let pricing = fetch_pricing_prose_with(&fetch, &needed, "https://fal.ai");
        assert_eq!(pricing.get("fal-ai/x").map(String::as_str), Some("p2"));
    }

    #[test]
    fn select_dynamic_endpoints_skips_curated_and_dedups_and_caps() {
        let endpoints = vec![
            json!({"endpoint_id": ""}),
            json!({"endpoint_id": "fal-ai/a"}),
            json!({"endpoint_id": "fal-ai/a"}),
            json!({"endpoint_id": "fal-ai/b"}),
        ];
        let selected = select_dynamic_endpoints(&endpoints, 2);
        let ids: Vec<&str> = selected
            .iter()
            .filter_map(|endpoint| endpoint["endpoint_id"].as_str())
            .collect();
        assert_eq!(ids, vec!["fal-ai/a", "fal-ai/b"]);
        assert_eq!(select_dynamic_endpoints(&endpoints, 1).len(), 1);
    }
}
