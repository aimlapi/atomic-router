//! Dynamic catalog snapshot for `monid` (D147): pages through
//! `GET /public/v1/endpoints` (5,202 endpoints, 50 per page, cursor), maps each endpoint to
//! a `monid_<provider>_<endpoint slug>` `tool` entry (description + price text, generic
//! `monid_run` composite input schema) and writes `/data/catalog.json` atomically.

use std::collections::BTreeSet;
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{percent_encode, provider_error, request_headers, truncate};

pub(super) const CATALOG_TTL_S: u32 = 86_400;
pub(super) const SNAPSHOT_PATH: &str = "/data/catalog.json";
const SNAPSHOT_TMP_PATH: &str = "/data/catalog.json.tmp";
const SNAPSHOT_SCHEMA_VERSION: u64 = 1;
/// Monid caps `/public/v1/endpoints` at 50 items per page.
const PAGE_LIMIT: usize = 50;
/// Defensive bound on cursor pages (5,202 endpoints = 105 pages at 50 per page).
const MAX_PAGES: usize = 500;
const MAX_DESCRIPTION_CHARS: usize = 1200;
const MAX_TAG_CHARS: usize = 64;

/// The generic `monid_run` composite input schema without `provider`/`endpoint` (the entry
/// pins them); `input` mirrors `monid_run`'s composite `{body, queryParams, pathParams}`.
pub(super) const ENDPOINT_INPUT_SCHEMA: &str = r#"{"type":"object","properties":{"input":{"type":"object","properties":{"body":{"type":"object","additionalProperties":true,"description":"Request body fields."},"queryParams":{"type":"object","additionalProperties":true,"description":"URL query string parameters."},"pathParams":{"type":"object","additionalProperties":true,"description":"URL path placeholder substitutions."}},"additionalProperties":false,"description":"Composite endpoint input (body, queryParams, pathParams) matching the schema from monid_inspect."},"max_cost_usd":{"type":"number","minimum":0,"maximum":1000,"description":"Maximum USD for this run's estimated cost; defaults to the plugin max_cost_usd setting. Monid rejects an estimate above it with MAX_COST_EXCEEDED."},"tag":{"type":"string","description":"Optional label for grouping runs (1-128 printable ASCII, no '#')."},"wait_ms":{"type":"integer","minimum":0,"maximum":55000,"description":"How long to poll a 202 run before returning its runId and status (default 55000; 0 returns immediately)."}},"additionalProperties":true}"#;

fn tool_price() -> Price {
    Price {
        currency: "USD".to_string(),
        rules: vec![
            PriceRule {
                measure: "calls".to_string(),
                rate: 0.0,
                per: 1.0,
            },
            PriceRule {
                measure: "usd".to_string(),
                rate: 1.0,
                per: 1.0,
            },
        ],
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn normalize_part(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_underscore = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

/// `monid_<provider>_<endpoint slug>`, normalized; names over 128 chars become
/// `first 119 chars + "_" + sha256_hex(name)[..8]` (D147).
pub(super) fn endpoint_entry_name(provider: &str, endpoint: &str) -> String {
    let provider_slug = normalize_part(provider);
    let endpoint_slug = normalize_part(endpoint);
    let base = match (provider_slug.is_empty(), endpoint_slug.is_empty()) {
        (false, false) => format!("monid_{provider_slug}_{endpoint_slug}"),
        (false, true) => format!("monid_{provider_slug}"),
        (true, false) => format!("monid_{endpoint_slug}"),
        (true, true) => "monid_endpoint".to_string(),
    };
    if base.chars().count() <= 128 {
        return base;
    }
    let prefix: String = base.chars().take(119).collect();
    format!("{prefix}_{}", &sha256_hex(base.as_bytes())[..8])
}

fn usd_text(value: f64) -> String {
    if value == 0.0 {
        return "$0".to_string();
    }
    let text = format!("{value:.8}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    format!("${trimmed}")
}

fn amount_text(amount: &Value) -> Option<String> {
    amount.get("value").and_then(Value::as_f64).map(usd_text)
}

fn price_text(price: &Value) -> String {
    let kind = price.get("type").and_then(Value::as_str).unwrap_or("");
    let amount = price.get("amount").and_then(amount_text);
    let flat_fee = price.get("flatFee").and_then(amount_text);
    match kind {
        "PER_CALL" => match amount {
            Some(amount) => format!("{amount} per call"),
            None => "per-call pricing".to_string(),
        },
        "PER_RESULT" => {
            let mut text = match amount {
                Some(amount) => format!("{amount} per result"),
                None => "per-result pricing".to_string(),
            };
            if let Some(fee) = flat_fee {
                text.push_str(&format!(" + {fee} flat fee"));
            }
            text
        }
        "PER_UNIT" => {
            let per = price.get("per").and_then(Value::as_u64).unwrap_or(1);
            let unit = price.get("unit").and_then(Value::as_str).unwrap_or("unit");
            match amount {
                Some(amount) => format!("{amount} per {per} {unit}"),
                None => format!("per-{unit} pricing"),
            }
        }
        "TIERED" => match amount {
            Some(amount) => format!("from {amount} (tiered)"),
            None => "tiered pricing".to_string(),
        },
        "PER_UNIT_MATRIX" => match amount {
            Some(amount) => format!("from {amount} per call (varies by options)"),
            None => "per-unit matrix pricing".to_string(),
        },
        other if !other.is_empty() => format!("{other} pricing"),
        _ => "price unavailable".to_string(),
    }
}

pub(super) struct SnapshotEntry {
    pub(super) name: String,
    pub(super) provider: String,
    pub(super) endpoint: String,
    pub(super) description: String,
    pub(super) tags: Vec<String>,
}

fn map_endpoint(item: &Value) -> Option<SnapshotEntry> {
    let provider = item.get("provider")?.as_str()?.trim();
    let endpoint = item.get("endpoint")?.as_str()?.trim();
    if provider.is_empty() || endpoint.is_empty() {
        return None;
    }
    let display_name = item
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let display_description = item
        .get("displayDescription")
        .and_then(Value::as_str)
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let price = item.get("price").cloned().unwrap_or(Value::Null);
    let price = price_text(&price);
    let mut description = String::new();
    if !display_name.is_empty() {
        description.push_str(display_name);
    }
    if !display_description.is_empty() {
        if !description.is_empty() {
            description.push_str(" — ");
        }
        description.push_str(&display_description);
    }
    if !description.is_empty() {
        description.push(' ');
    }
    description.push_str(&format!("(Monid {provider} {endpoint}; {price}.)"));
    let description = truncate(&description, MAX_DESCRIPTION_CHARS);
    let name = endpoint_entry_name(provider, endpoint);
    let mut tags = vec!["monid".to_string(), "tools".to_string()];
    let mut push_tag = |tag: &str| {
        let tag = tag.trim();
        if tag.is_empty()
            || tag.chars().count() > MAX_TAG_CHARS
            || tags.iter().any(|existing| existing == tag)
        {
            return;
        }
        tags.push(tag.to_string());
    };
    push_tag(provider);
    if let Some(categories) = item.get("categories").and_then(Value::as_array) {
        for category in categories.iter().filter_map(Value::as_str).take(6) {
            push_tag(category);
        }
    }
    if let Some(item_tags) = item.get("tags").and_then(Value::as_array) {
        for tag in item_tags.iter().filter_map(Value::as_str).take(6) {
            push_tag(tag);
        }
    }
    Some(SnapshotEntry {
        name,
        provider: provider.to_string(),
        endpoint: endpoint.to_string(),
        description,
        tags,
    })
}

/// Maps one `/public/v1/endpoints` page to `(entries, next_cursor)`.
pub(super) fn page_from_response(
    root: &Value,
) -> Result<(Vec<SnapshotEntry>, Option<String>), ProviderError> {
    let items = root
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| provider_error(502, "upstream_error", "endpoints response has no items"))?;
    let entries = items.iter().filter_map(map_endpoint).collect();
    let cursor = root
        .get("cursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|cursor| !cursor.is_empty())
        .map(str::to_string);
    Ok((entries, cursor))
}

pub(super) fn snapshot_json(entries: &[SnapshotEntry]) -> Value {
    let mut sorted: Vec<&SnapshotEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let items: Vec<Value> = sorted
        .iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "provider": entry.provider,
                "endpoint": entry.endpoint,
                "description": entry.description,
                "tags": entry.tags,
            })
        })
        .collect();
    json!({
        "schema_version": SNAPSHOT_SCHEMA_VERSION,
        "entries": items,
    })
}

pub(super) fn entries_from_snapshot(contents: &str) -> Vec<SnapshotEntry> {
    let Ok(root) = serde_json::from_str::<Value>(contents) else {
        return Vec::new();
    };
    if root.get("schema_version").and_then(Value::as_u64) != Some(SNAPSHOT_SCHEMA_VERSION) {
        return Vec::new();
    }
    let Some(items) = root.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(provider) = item.get("provider").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(endpoint) = item.get("endpoint").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if name.is_empty()
            || name.chars().count() > 128
            || !name.starts_with("monid_")
            || provider.is_empty()
            || endpoint.is_empty()
            || !seen.insert(name.to_string())
        {
            continue;
        }
        let mut description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if description.is_empty() {
            description = format!("Run Monid endpoint {provider} {endpoint}.");
        }
        let tags = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        entries.push(SnapshotEntry {
            name: name.to_string(),
            provider: provider.to_string(),
            endpoint: endpoint.to_string(),
            description,
            tags,
        });
    }
    entries
}

pub(super) fn entry_from_snapshot(entry: &SnapshotEntry) -> Entry {
    Entry {
        kind: EntryKind::Tool,
        manifest: Manifest {
            name: entry.name.clone(),
            description: entry.description.clone(),
            input_schema: ENDPOINT_INPUT_SCHEMA.to_string(),
            output_schema: None,
            tags: entry.tags.clone(),
            price: tool_price(),
            timeout_ms: None,
        },
    }
}

fn read_snapshot_at(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub(super) fn snapshot_entries() -> Vec<Entry> {
    match read_snapshot_at(Path::new(SNAPSHOT_PATH)) {
        Some(contents) => entries_from_snapshot(&contents)
            .iter()
            .map(entry_from_snapshot)
            .collect(),
        None => Vec::new(),
    }
}

pub(super) fn endpoint_from_snapshot(contents: &str, entry: &str) -> Option<(String, String)> {
    entries_from_snapshot(contents)
        .into_iter()
        .find(|candidate| candidate.name == entry)
        .map(|candidate| (candidate.provider, candidate.endpoint))
}

/// `(provider, endpoint)` behind a `monid_*` snapshot entry.
pub(super) fn endpoint_for_entry(entry: &str) -> Option<(String, String)> {
    let contents = read_snapshot_at(Path::new(SNAPSHOT_PATH))?;
    endpoint_from_snapshot(&contents, entry)
}

fn write_atomic(path: &str, tmp: &str, bytes: &[u8]) -> Result<(), ProviderError> {
    std::fs::write(tmp, bytes)
        .map_err(|error| provider_error(500, "io_error", format!("write {tmp}: {error}")))?;
    std::fs::rename(tmp, path)
        .map_err(|error| provider_error(500, "io_error", format!("rename {tmp}: {error}")))
}

/// The injectable host HTTP seam used by the sync path (production: `host_api::http_fetch`;
/// unit tests: canned responses).
type HostFetch<'a> = &'a dyn Fn(&host_api::HttpRequest) -> Result<host_api::HttpResponse, String>;

fn fetch_page_with(
    fetch: HostFetch<'_>,
    base_url: &str,
    api_key: &str,
    cursor: Option<&str>,
) -> Result<Value, ProviderError> {
    let mut url = format!("{base_url}/public/v1/endpoints?limit={PAGE_LIMIT}");
    if let Some(cursor) = cursor {
        url.push_str("&cursor=");
        url.push_str(&percent_encode(cursor));
    }
    let request = host_api::HttpRequest {
        method: "GET".to_string(),
        url: url.clone(),
        headers: request_headers(api_key, None),
        body: None,
    };
    let response = fetch(&request).map_err(|error| provider_error(502, "upstream_error", error))?;
    if !(200..300).contains(&response.status) {
        let body = String::from_utf8_lossy(&response.body);
        return Err(provider_error(
            response.status,
            "upstream_error",
            format!(
                "GET {url} returned {}: {}",
                response.status,
                truncate(body.trim(), 300)
            ),
        ));
    }
    crate::parse_json_body(&response.body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("GET {url}: {}", error.message),
        )
    })
}

/// Pages through the public catalog with the injected fetch, dedup by entry name.
fn collect_entries_with(
    fetch: HostFetch<'_>,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<SnapshotEntry>, ProviderError> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page = fetch_page_with(fetch, base_url, api_key, cursor.as_deref())?;
        let (page_entries, next_cursor) = page_from_response(&page)?;
        for entry in page_entries {
            if seen.insert(entry.name.clone()) {
                entries.push(entry);
            }
        }
        match next_cursor {
            Some(next) if Some(next.as_str()) != cursor.as_deref() => cursor = Some(next),
            _ => break,
        }
    }
    Ok(entries)
}

/// Writes the snapshot of the collected entries to `path` atomically.
fn sync_into(
    fetch: HostFetch<'_>,
    base_url: &str,
    api_key: &str,
    path: &str,
    tmp: &str,
) -> Result<usize, ProviderError> {
    let entries = collect_entries_with(fetch, base_url, api_key)?;
    let count = entries.len();
    let snapshot = snapshot_json(&entries);
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    write_atomic(path, tmp, &bytes)?;
    Ok(count)
}

/// `sync()`: pages through the public catalog and writes `/data/catalog.json` atomically.
/// Without an `api_key` it is a no-op `ok` leaving the snapshot unchanged (D147).
pub(super) fn sync(api_key: &str) -> Result<(), ProviderError> {
    let base_url = crate::setting_nonempty("base_url")
        .unwrap_or_else(|| crate::DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();
    let fetch = |request: &host_api::HttpRequest| host_api::http_fetch(request);
    sync_into(&fetch, &base_url, api_key, SNAPSHOT_PATH, SNAPSHOT_TMP_PATH).map(|_| ())
}

/// Runs `run` only when a non-blank key exists; otherwise a keyless no-op `ok` without
/// network and the snapshot is left unchanged (D147).
pub(super) fn sync_with_key(
    api_key: Option<&str>,
    run: impl FnOnce(&str) -> Result<(), ProviderError>,
) -> Result<SyncReport, ProviderError> {
    match api_key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(api_key) => {
            run(api_key)?;
            Ok(SyncReport { message: None })
        }
        None => Ok(SyncReport { message: None }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(provider: &str, path: &str, name: &str, desc: &str, price: Value) -> Value {
        json!({
            "provider": provider,
            "providerDisplayName": provider,
            "endpoint": path,
            "displayName": name,
            "displayDescription": desc,
            "price": price,
            "tags": ["no-markup"],
            "categories": ["maps", provider],
        })
    }

    #[test]
    fn maps_endpoint_names_and_prices() {
        assert_eq!(
            endpoint_entry_name("serpapi", "/duckduckgo/maps"),
            "monid_serpapi_duckduckgo_maps"
        );
        assert_eq!(
            endpoint_entry_name("DataForSEO", "/labs/keyword-ideas"),
            "monid_dataforseo_labs_keyword_ideas"
        );
        let long_endpoint = format!("/pm/polymarket/candlesticks/{}", "9".repeat(128));
        let long_name = endpoint_entry_name("blockrun_ai", &long_endpoint);
        assert_eq!(long_name.chars().count(), 128);
        assert!(long_name.starts_with("monid_blockrun_ai_pm_polymarket"));
        assert!(long_name.ends_with(&format!(
            "_{}",
            &sha256_hex(format!("monid_blockrun_ai_{}", normalize_part(&long_endpoint)).as_bytes())
                [..8]
        )));

        let per_call = endpoint(
            "serpapi",
            "/duckduckgo/maps",
            "Search Private Maps",
            "Search maps.",
            json!({"type": "PER_CALL", "amount": {"value": 0.015, "currency": "USD"}}),
        );
        let entry = map_endpoint(&per_call).expect("maps");
        assert_eq!(entry.name, "monid_serpapi_duckduckgo_maps");
        assert_eq!(entry.provider, "serpapi");
        assert_eq!(entry.endpoint, "/duckduckgo/maps");
        assert!(entry.description.contains("Search Private Maps"));
        assert!(entry.description.contains("Search maps."));
        assert!(entry.description.contains("$0.015 per call"));
        assert!(entry.tags.contains(&"serpapi".to_string()));
        assert!(entry.tags.contains(&"maps".to_string()));

        let per_result = endpoint(
            "dataforseo",
            "/labs/keyword-ideas",
            "Keyword ideas",
            "Keywords.",
            json!({
                "type": "PER_RESULT",
                "amount": {"value": 0.00012, "currency": "USD"},
                "flatFee": {"value": 0.012, "currency": "USD"}
            }),
        );
        let entry = map_endpoint(&per_result).expect("maps");
        assert!(
            entry
                .description
                .contains("$0.00012 per result + $0.012 flat fee")
        );

        let result: Value = serde_json::from_str(ENDPOINT_INPUT_SCHEMA).expect("schema");
        let run: Value = serde_json::from_str(crate::opaque::RUN_INPUT).expect("run schema");
        assert_eq!(result["properties"]["input"], run["properties"]["input"]);
        assert!(result["properties"].get("provider").is_none());
        assert!(result["properties"].get("endpoint").is_none());
        assert!(
            serde_json::from_str::<Value>(&crate::descriptor().entries[0].manifest.input_schema)
                .is_ok()
        );
    }

    #[test]
    fn pages_and_snapshot_round_trip() {
        let page = json!({
            "items": [
                endpoint(
                    "serpapi",
                    "/duckduckgo/maps",
                    "Search Private Maps",
                    "Search maps.",
                    json!({"type": "PER_CALL", "amount": {"value": 0.015, "currency": "USD"}}),
                ),
                endpoint(
                    "serpapi",
                    "/duckduckgo/maps",
                    "Duplicate",
                    "Dup.",
                    json!({"type": "PER_CALL", "amount": {"value": 0.015, "currency": "USD"}}),
                )
            ],
            "cursor": "next-cursor",
            "total": 2
        });
        let (entries, cursor) = page_from_response(&page).expect("page");
        assert_eq!(entries.len(), 2);
        assert_eq!(cursor.as_deref(), Some("next-cursor"));

        let snapshot = snapshot_json(&entries);
        let encoded = serde_json::to_string(&snapshot).expect("serialize");
        let decoded = entries_from_snapshot(&encoded);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].name, "monid_serpapi_duckduckgo_maps");
        assert_eq!(decoded[0].provider, "serpapi");
        assert_eq!(decoded[0].endpoint, "/duckduckgo/maps");
        assert_eq!(
            endpoint_from_snapshot(&encoded, "monid_serpapi_duckduckgo_maps"),
            Some(("serpapi".to_string(), "/duckduckgo/maps".to_string()))
        );
        assert!(endpoint_from_snapshot(&encoded, "monid_serpapi_missing").is_none());
        let entry = entry_from_snapshot(&decoded[0]);
        assert_eq!(entry.kind, EntryKind::Tool);
        assert_eq!(entry.manifest.input_schema, ENDPOINT_INPUT_SCHEMA);
        assert_eq!(entry.manifest.price.rules[0].measure, "calls");
        assert_eq!(entry.manifest.price.rules[0].rate, 0.0);

        assert!(entries_from_snapshot("not json").is_empty());
        assert!(entries_from_snapshot(r#"{"schema_version":9,"entries":[]}"#).is_empty());
        assert!(
            entries_from_snapshot(r#"{"schema_version":1,"entries":[{"name":"bad"}]}"#).is_empty()
        );

        let dir = std::env::temp_dir().join(format!("monid-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        write_atomic(
            path.to_str().expect("path"),
            tmp.to_str().expect("tmp"),
            encoded.as_bytes(),
        )
        .expect("write");
        let read = read_snapshot_at(&path).expect("read");
        assert_eq!(entries_from_snapshot(&read).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_without_key_is_a_noop_ok() {
        let report = sync_with_key(None, |_| panic!("keyless sync must not hit the network"))
            .expect("keyless sync is ok");
        assert!(report.message.is_none());
        let report =
            sync_with_key(Some("  "), |_| panic!("blank key is keyless")).expect("blank key is ok");
        assert!(report.message.is_none());
        let report = sync_with_key(Some(" key "), |key| {
            assert_eq!(key, "key");
            Ok(())
        })
        .expect("keyed sync");
        assert!(report.message.is_none());
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    fn response(status: u16, body: Value) -> Result<host_api::HttpResponse, String> {
        Ok(host_api::HttpResponse {
            status,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(&body).expect("json"),
        })
    }

    fn item(provider: &str, endpoint: &str) -> Value {
        json!({
            "provider": provider,
            "endpoint": endpoint,
            "displayName": "N",
            "displayDescription": "D",
            "price": {"type": "PER_CALL", "amount": {"value": 0.01, "currency": "USD"}}
        })
    }

    #[test]
    fn sync_pages_follows_cursors_dedups_and_writes_snapshot() {
        let pages = std::cell::RefCell::new(vec![
            response(
                200,
                json!({"items": [item("serpapi", "/a"), item("serpapi", "/a")], "cursor": "page 2"}),
            ),
            response(
                200,
                json!({"items": [item("serpapi", "/a"), item("dataforseo", "/b")], "cursor": ""}),
            ),
        ]);
        let requests = std::cell::RefCell::new(Vec::new());
        let fetch = |request: &host_api::HttpRequest| {
            requests.borrow_mut().push(request.clone());
            pages.borrow_mut().remove(0)
        };
        let dir = std::env::temp_dir().join(format!("monid-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("catalog.json");
        let tmp = dir.join("catalog.json.tmp");
        let count = sync_into(
            &fetch,
            "https://api.monid.ai",
            "secret",
            path.to_str().unwrap(),
            tmp.to_str().unwrap(),
        )
        .expect("sync");
        assert_eq!(count, 2);
        let requests = requests.borrow();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].url,
            "https://api.monid.ai/public/v1/endpoints?limit=50"
        );
        assert_eq!(
            requests[1].url,
            "https://api.monid.ai/public/v1/endpoints?limit=50&cursor=page%202"
        );
        assert!(
            requests[0]
                .headers
                .contains(&("authorization".to_string(), "Bearer secret".to_string()))
        );
        let saved = read_snapshot_at(&path).expect("snapshot written");
        let entries = entries_from_snapshot(&saved);
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["monid_dataforseo_b", "monid_serpapi_a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_stops_on_repeated_cursor_and_caps_pages() {
        // A cursor repeating the previous one ends pagination (no infinite loop).
        let pages = std::cell::RefCell::new(vec![
            response(200, json!({"items": [item("p", "/1")], "cursor": "same"})),
            response(200, json!({"items": [item("p", "/2")], "cursor": "same"})),
        ]);
        let calls = std::cell::Cell::new(0);
        let fetch = |_: &host_api::HttpRequest| {
            calls.set(calls.get() + 1);
            pages.borrow_mut().remove(0)
        };
        let entries = collect_entries_with(&fetch, "https://x", "k").expect("collect");
        assert_eq!(calls.get(), 2);
        assert_eq!(entries.len(), 2);

        // A cursor stream that never ends stops at MAX_PAGES.
        let calls = std::cell::Cell::new(0u64);
        let fetch = |_: &host_api::HttpRequest| {
            let next = calls.get() + 1;
            calls.set(next);
            response(
                200,
                json!({"items": [item("p", "/1")], "cursor": format!("c{next}")}),
            )
        };
        let entries = collect_entries_with(&fetch, "https://x", "k").expect("collect");
        assert_eq!(calls.get(), MAX_PAGES as u64);
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn sync_error_paths() {
        // Missing items array.
        let error = page_from_response(&json!({"data": []}))
            .err()
            .expect("missing items error");
        assert_eq!(error.status, 502);
        assert!(error.message.contains("no items"), "{}", error.message);

        let pages = std::cell::RefCell::new(vec![response(429, json!({"error": "slow"}))]);
        let fetch = |_: &host_api::HttpRequest| pages.borrow_mut().remove(0);
        let error = fetch_page_with(&fetch, "https://x", "k", Some("c")).unwrap_err();
        assert_eq!(error.status, 429);
        assert!(
            error.message.contains("GET https://x/public/v1/endpoints"),
            "{}",
            error.message
        );
        assert!(error.message.contains("slow"), "{}", error.message);

        // Invalid JSON body.
        let fetch = |_: &host_api::HttpRequest| {
            Ok(host_api::HttpResponse {
                status: 200,
                headers: vec![],
                body: b"not json".to_vec(),
            })
        };
        let error = fetch_page_with(&fetch, "https://x", "k", None).unwrap_err();
        assert_eq!(error.status, 502);
        assert!(
            error.message.contains("GET https://x/public/v1/endpoints"),
            "{}",
            error.message
        );

        // Transport error maps to 502 upstream_error.
        let fetch = |_: &host_api::HttpRequest| Err("dns failed".to_string());
        let error = fetch_page_with(&fetch, "https://x", "k", None).unwrap_err();
        assert_eq!(error.status, 502);
        assert!(error.message.contains("dns failed"), "{}", error.message);
    }
}
