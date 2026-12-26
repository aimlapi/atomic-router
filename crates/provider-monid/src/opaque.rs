//! Opaque `tool` entries on the Monid API (D127).
//!
//! Eight entries, kind `tool`: `monid_discover` (POST /v1/discover/endpoints),
//! `monid_inspect` (POST /v1/inspect), `monid_run` (POST /v1/run; polls a 202 run until
//! terminal within the tool budget, else returns the pending run), `monid_run_get`
//! (GET /v1/runs/{runId}), `monid_run_stop` (POST /v1/runs/{runId}/stop), `monid_balance`
//! (GET /v1/wallet/balance), `monid_catalog` (GET /public/v1/endpoints) and `monid_whoami`
//! (GET /v1/auth/whoami). Request `atomic-router.opaque.request/v1` `{arguments}`;
//! response `atomic-router.opaque.response/v1` with the upstream JSON as text content,
//! `measures.calls = 1` and `measures.usd` from the run's `cost.value` or
//! `billing.reportedCost` (MICRO_DOLLAR / 1e6). Monid errors `{code, message, errorCode}`
//! map to `provider-error {status: code, code: errorCode, message}`; a `BLOCKED` run is
//! `provider-error {402, "blocked", reason}`.

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

use crate::{
    CallResult, Invocation, OPAQUE_REQUEST_SCHEMA, OPAQUE_RESPONSE_SCHEMA, ProviderError,
    http_fetch, parse_json_body, percent_encode, price_rules, provider_error, truncate,
};

/// Poll budget stays inside the host `tool_run_ms` deadline (60 s default).
const TOOL_POLL_BUDGET_MS: u64 = 55_000;
const POLL_START_MS: u64 = 1_000;
const POLL_MAX_MS: u64 = 2_000;
const MAX_DISCOVER_LIMIT: i64 = 200;
const MAX_CATALOG_LIMIT: i64 = 200;

const DISCOVER_INPUT: &str = r###"{"type":"object","properties":{"q":{"type":"string","minLength":1,"maxLength":1000,"description":"Natural-language description of the data or action you need, e.g. \"company job postings on Greenhouse\"."},"limit":{"type":"integer","minimum":1,"maximum":200,"default":5,"description":"Max ranked cards (Monid default 5)."},"category":{"type":"string","maxLength":60,"description":"Category node id to narrow results (e.g. jobs, twitter)."},"min_score":{"type":"number","minimum":0,"maximum":2,"description":"Minimum relevance score."},"readonly":{"type":"boolean","description":"When true, only endpoints with no side effects."},"tags":{"type":"array","items":{"type":"string","enum":["free","promotion","no-markup"]},"description":"Only endpoints carrying any of these tags."},"exclude_tags":{"type":"array","items":{"type":"string","enum":["free","promotion","no-markup"]},"description":"Drop endpoints carrying any of these tags."},"include_unavailable":{"type":"boolean","default":false,"description":"Include endpoints currently in outage."},"supports_x402":{"type":"boolean","description":"Filter by static x402 payment eligibility."},"flatten":{"type":"boolean","default":false,"description":"List every matched version as its own card."}},"required":["q"],"additionalProperties":true}"###;

const INSPECT_INPUT: &str = r###"{"type":"object","properties":{"provider":{"type":"string","minLength":1,"description":"Provider slug from monid_discover, e.g. litescrape."},"endpoint":{"type":"string","minLength":1,"description":"Endpoint path from monid_discover, e.g. /greenhouse/jobs."}},"required":["provider","endpoint"],"additionalProperties":true}"###;

pub(super) const RUN_INPUT: &str = r###"{"type":"object","properties":{"provider":{"type":"string","minLength":1,"description":"Provider slug from monid_discover/monid_inspect."},"endpoint":{"type":"string","minLength":1,"description":"Endpoint path from monid_discover/monid_inspect."},"input":{"type":"object","properties":{"body":{"type":"object","additionalProperties":true,"description":"Request body fields."},"queryParams":{"type":"object","additionalProperties":true,"description":"URL query string parameters."},"pathParams":{"type":"object","additionalProperties":true,"description":"URL path placeholder substitutions."}},"additionalProperties":false,"description":"Composite endpoint input (body, queryParams, pathParams) matching the schema from monid_inspect."},"max_cost_usd":{"type":"number","minimum":0,"maximum":1000,"description":"Maximum USD for this run's estimated cost; defaults to the plugin max_cost_usd setting. Monid rejects an estimate above it with MAX_COST_EXCEEDED."},"tag":{"type":"string","description":"Optional label for grouping runs (1-128 printable ASCII, no '#')."},"wait_ms":{"type":"integer","minimum":0,"maximum":55000,"description":"How long to poll a 202 run before returning its runId and status (default 55000; 0 returns immediately)."}},"required":["provider","endpoint"],"additionalProperties":true}"###;

const RUN_GET_INPUT: &str = r###"{"type":"object","properties":{"run_id":{"type":"string","minLength":1,"description":"Run id returned by monid_run."},"output":{"type":"string","enum":["inline","omit","slice","link"],"description":"How the output is returned (default inline). Use slice for large outputs."},"output_offset":{"type":"integer","minimum":0,"description":"Byte offset for output=slice (pass nextOutputOffset to read the next slice)."},"output_max_bytes":{"type":"integer","minimum":1,"description":"Slice size in bytes for output=slice."}},"required":["run_id"],"additionalProperties":true}"###;

const RUN_STOP_INPUT: &str = r###"{"type":"object","properties":{"run_id":{"type":"string","minLength":1,"description":"Run id to stop; only stoppable runs can be stopped."}},"required":["run_id"],"additionalProperties":true}"###;

const CATALOG_INPUT: &str = r###"{"type":"object","properties":{"q":{"type":"string","description":"Free-text keyword search over the public catalog."},"category":{"type":"string","description":"Category node id (e.g. jobs)."},"provider":{"type":"string","description":"Provider slug."},"limit":{"type":"integer","minimum":1,"maximum":200,"description":"Max items per page."},"cursor":{"type":"string","description":"Cursor from the previous page."},"readonly":{"type":"boolean","description":"When true, only endpoints with no side effects."},"supports_x402":{"type":"boolean","description":"Filter by static x402 payment eligibility."},"x402_network":{"type":"string","description":"CAIP-2 x402 network id, e.g. eip155:8453."},"effects":{"type":"string","description":"Comma-separated resource effects: creates, updates, deletes."},"tags":{"type":"string","description":"Comma-separated tags: free, promotion, no-markup."},"exclude_tags":{"type":"string","description":"Comma-separated tags to drop: free, promotion, no-markup."}},"additionalProperties":true}"###;

const EMPTY_INPUT: &str = r###"{"type":"object","properties":{},"additionalProperties":true}"###;

pub(super) const ENTRY_NAMES: &[&str] = &[
    "monid_discover",
    "monid_inspect",
    "monid_run",
    "monid_run_get",
    "monid_run_stop",
    "monid_balance",
    "monid_catalog",
    "monid_whoami",
];

struct EntrySpec {
    name: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    input_schema: &'static str,
}

const ENTRY_SPECS: &[EntrySpec] = &[
    EntrySpec {
        name: "monid_discover",
        description: "Search Monid's endpoint catalog by meaning (POST /v1/discover/endpoints; free). Returns ranked endpoint cards with provider, endpoint, price, tags, categories and metrics; call monid_inspect on a result before running it.",
        tags: &["monid", "discovery", "tools"],
        input_schema: DISCOVER_INPUT,
    },
    EntrySpec {
        name: "monid_inspect",
        description: "Get one Monid endpoint's input schema, price, notes and health (POST /v1/inspect; free). Call it before monid_run so the input matches the schema.",
        tags: &["monid", "discovery", "tools"],
        input_schema: INSPECT_INPUT,
    },
    EntrySpec {
        name: "monid_run",
        description: "Run a Monid endpoint (POST /v1/run). Sends provider, endpoint and the composite input from monid_inspect, with maxCost from max_cost_usd. A synchronous run returns COMPLETED with output inline; a BLOCKED run is an error (402 blocked). A 202 run is polled until terminal within wait_ms; if still pending returns the run's {runId, status} — call monid_run_get later. Reports measures.usd from the run's cost.",
        tags: &["monid", "run", "tools"],
        input_schema: RUN_INPUT,
    },
    EntrySpec {
        name: "monid_run_get",
        description: "Get a Monid run by id (GET /v1/runs/{runId}), including output and cost when terminal. Poll an async run started by monid_run; use output=slice with output_offset for large outputs. Free read: measures.calls = 1, no measures.usd (the run's cost is in the returned JSON).",
        tags: &["monid", "run", "tools"],
        input_schema: RUN_GET_INPUT,
    },
    EntrySpec {
        name: "monid_run_stop",
        description: "Ask Monid to stop a running run (POST /v1/runs/{runId}/stop; 202 STOPPING; 409 when terminal or not stoppable). Poll monid_run_get until it ends.",
        tags: &["monid", "run", "tools"],
        input_schema: RUN_STOP_INPUT,
    },
    EntrySpec {
        name: "monid_balance",
        description: "Read the Monid wallet balance and held amount (GET /v1/wallet/balance; free).",
        tags: &["monid", "wallet", "tools"],
        input_schema: EMPTY_INPUT,
    },
    EntrySpec {
        name: "monid_catalog",
        description: "Browse the public Monid endpoint catalog by category, provider or keyword with cursor pagination (GET /public/v1/endpoints; free). Use monid_discover when you have a natural-language need.",
        tags: &["monid", "catalog", "tools"],
        input_schema: CATALOG_INPUT,
    },
    EntrySpec {
        name: "monid_whoami",
        description: "Show the Monid user, workspace and API-key scopes behind the configured key (GET /v1/auth/whoami; free).",
        tags: &["monid", "auth", "tools"],
        input_schema: EMPTY_INPUT,
    },
];

#[cfg(test)]
fn entry_spec(name: &str) -> Option<&'static EntrySpec> {
    ENTRY_SPECS.iter().find(|spec| spec.name == name)
}

pub(super) fn entries() -> Vec<Entry> {
    ENTRY_SPECS
        .iter()
        .map(|spec| Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: spec.name.to_string(),
                description: spec.description.to_string(),
                input_schema: spec.input_schema.to_string(),
                output_schema: None,
                tags: spec.tags.iter().map(|tag| (*tag).to_string()).collect(),
                // Actual cost is reported as `measures.usd`; a zero `calls` rule gives a
                // finite `sort_price` of 0 for tool entries (aimlapi pattern, D121/D127).
                price: price_rules(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]),
                timeout_ms: None,
            },
        })
        .collect()
}

/// Per-run defaults from the plugin settings (`max_cost_usd`, `tag`).
#[derive(Debug, Clone)]
pub(super) struct RunDefaults {
    pub(super) max_cost_usd: f64,
    pub(super) tag: Option<String>,
}

#[derive(Debug)]
struct Outcome {
    content: Vec<Value>,
    is_error: bool,
    usd: Option<f64>,
}

#[derive(Debug)]
enum RunReply {
    Terminal(Value),
    Pending(Value),
}

pub(super) async fn opaque(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
    defaults: &RunDefaults,
) -> Result<CallResult, ProviderError> {
    let (args, entry) = opaque_call(call)?;
    let outcome = match entry.as_str() {
        "monid_discover" => {
            simple_response(&http_fetch(discover_request(base_url, api_key, &args)?)?)?
        }
        "monid_inspect" => {
            simple_response(&http_fetch(inspect_request(base_url, api_key, &args)?)?)?
        }
        "monid_run" => monid_run(&args, api_key, base_url, defaults).await?,
        "monid_run_get" => {
            let response = http_fetch(run_get_request(base_url, api_key, &args)?)?;
            read_outcome(parse_run_or_error(&response)?)
        }
        "monid_run_stop" => simple_response(&http_fetch(stop_request(base_url, api_key, &args)?)?)?,
        "monid_balance" => simple_response(&http_fetch(balance_request(base_url, api_key))?)?,
        "monid_catalog" => {
            simple_response(&http_fetch(catalog_request(base_url, api_key, &args)?)?)?
        }
        "monid_whoami" => simple_response(&http_fetch(whoami_request(base_url, api_key))?)?,
        other if other.starts_with("monid_") => {
            let Some((provider, endpoint)) = crate::catalog::endpoint_for_entry(other) else {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("unknown opaque entry `{other}`"),
                ));
            };
            let mut run_args = args.clone();
            run_args.insert("provider".to_string(), json!(provider));
            run_args.insert("endpoint".to_string(), json!(endpoint));
            monid_run(&run_args, api_key, base_url, defaults).await?
        }
        other => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("unknown opaque entry `{other}`"),
            ));
        }
    };
    Ok(CallResult::Complete(opaque_bytes(&outcome)?))
}

fn opaque_call(call: &Invocation) -> Result<(Map<String, Value>, String), ProviderError> {
    let request = crate::parse_envelope(&call.payload, OPAQUE_REQUEST_SCHEMA, "opaque")?;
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
    let entry = call
        .entry
        .as_deref()
        .filter(|entry| !entry.is_empty())
        .ok_or_else(|| provider_error(400, "invalid_request", "opaque invocation has no entry"))?;
    if !ENTRY_NAMES.contains(&entry) && !entry.starts_with("monid_") {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("unknown opaque entry `{entry}`"),
        ));
    }
    Ok((args, entry.to_string()))
}

fn opaque_bytes(outcome: &Outcome) -> Result<Vec<u8>, ProviderError> {
    let mut measures = Map::new();
    measures.insert("calls".to_string(), json!(1));
    if let Some(usd) = outcome.usd.filter(|usd| usd.is_finite() && *usd >= 0.0) {
        measures.insert("usd".to_string(), json!(usd));
    }
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": outcome.content,
        "is_error": outcome.is_error,
        "usage": {"measures": Value::Object(measures)},
    });
    crate::json_bytes(&out)
}

fn text_block(value: &Value) -> Value {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    json!({"type": "text", "text": text})
}

// ---------------------------------------------------------------------------------------
// Argument validation and request building
// ---------------------------------------------------------------------------------------

fn string_arg<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<&'a str>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must not be empty"),
        )),
        Some(Value::String(text)) => Ok(Some(text.trim())),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be a string"),
        )),
    }
}

fn required_string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<&'a str, ProviderError> {
    string_arg(args, key, entry)?
        .ok_or_else(|| provider_error(400, "invalid_request", format!("{entry} requires `{key}`")))
}

fn optional_integer(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
    min: i64,
    max: Option<i64>,
) -> Result<Option<i64>, ProviderError> {
    let value = match args.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(number)) => {
            if let Some(value) = number.as_i64() {
                value
            } else if let Some(value) = number.as_f64()
                && value.fract() == 0.0
                && value >= i64::MIN as f64
                && value <= i64::MAX as f64
            {
                value as i64
            } else {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `{key}` must be an integer"),
                ));
            }
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `{key}` must be an integer"),
            ));
        }
    };
    if value < min || max.is_some_and(|max| value > max) {
        let range = match max {
            Some(max) => format!("between {min} and {max}"),
            None => format!("at least {min}"),
        };
        return Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be {range}"),
        ));
    }
    Ok(Some(value))
}

fn optional_number(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<f64>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if value.is_finite() => Ok(Some(value)),
            _ => Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `{key}` must be a finite number"),
            )),
        },
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be a number"),
        )),
    }
}

fn optional_bool(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<bool>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be a boolean"),
        )),
    }
}

fn optional_string_array(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<Vec<String>>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let text = item
                    .as_str()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| {
                        provider_error(
                            400,
                            "invalid_request",
                            format!("{entry} `{key}` must be an array of non-empty strings"),
                        )
                    })?;
                out.push(text.to_string());
            }
            Ok(Some(out))
        }
        Some(Value::Array(_)) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must not be empty"),
        )),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be an array of strings"),
        )),
    }
}

fn valid_discover_tag(tag: &str) -> bool {
    matches!(tag, "free" | "promotion" | "no-markup")
}

fn api_base(base_url: &str) -> &str {
    base_url.trim_end_matches('/')
}

fn json_post_request(
    url: String,
    api_key: &str,
    body: &Value,
) -> Result<host_api::HttpRequest, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    Ok(host_api::HttpRequest {
        method: "POST".to_string(),
        url,
        headers: crate::request_headers(api_key, Some("application/json")),
        body: Some(bytes),
    })
}

fn get_request(url: String, api_key: &str) -> host_api::HttpRequest {
    host_api::HttpRequest {
        method: "GET".to_string(),
        url,
        headers: crate::request_headers(api_key, None),
        body: None,
    }
}

pub(crate) fn build_discover_body(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    let q = required_string(args, "q", "monid_discover")?;
    let mut body = Map::new();
    body.insert("q".to_string(), json!(q));
    if let Some(limit) =
        optional_integer(args, "limit", "monid_discover", 1, Some(MAX_DISCOVER_LIMIT))?
    {
        body.insert("limit".to_string(), json!(limit));
    }
    if let Some(category) = string_arg(args, "category", "monid_discover")? {
        body.insert("category".to_string(), json!(category));
    }
    if let Some(score) = optional_number(args, "min_score", "monid_discover")? {
        if !(0.0..=2.0).contains(&score) {
            return Err(provider_error(
                400,
                "invalid_request",
                "monid_discover `min_score` must be between 0 and 2",
            ));
        }
        body.insert("minScore".to_string(), json!(score));
    }
    for (key, upstream) in [
        ("readonly", "readonly"),
        ("include_unavailable", "includeUnavailable"),
        ("supports_x402", "supportsX402"),
        ("flatten", "flatten"),
    ] {
        if let Some(value) = optional_bool(args, key, "monid_discover")? {
            body.insert(upstream.to_string(), json!(value));
        }
    }
    for (key, upstream) in [("tags", "tags"), ("exclude_tags", "excludeTags")] {
        if let Some(tags) = optional_string_array(args, key, "monid_discover")? {
            for tag in &tags {
                if !valid_discover_tag(tag) {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!(
                            "monid_discover `{key}` values must be free, promotion or no-markup"
                        ),
                    ));
                }
            }
            body.insert(upstream.to_string(), json!(tags));
        }
    }
    Ok(Value::Object(body))
}

pub(crate) fn build_inspect_body(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    let provider = required_string(args, "provider", "monid_inspect")?;
    let endpoint = required_string(args, "endpoint", "monid_inspect")?;
    Ok(json!({"provider": provider, "endpoint": endpoint}))
}

fn run_input(args: &Map<String, Value>) -> Result<Option<Value>, ProviderError> {
    match args.get("input") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(object)) => {
            let mut filtered = Map::new();
            for (key, value) in object {
                if value.is_null() {
                    continue;
                }
                match key.as_str() {
                    "body" | "queryParams" | "pathParams" => {
                        if !value.is_object() {
                            return Err(provider_error(
                                400,
                                "invalid_request",
                                format!("monid_run `input.{key}` must be a JSON object"),
                            ));
                        }
                        filtered.insert(key.clone(), value.clone());
                    }
                    other => {
                        return Err(provider_error(
                            400,
                            "invalid_request",
                            format!(
                                "monid_run `input` has unknown key `{other}`; use body, queryParams or pathParams"
                            ),
                        ));
                    }
                }
            }
            Ok(Some(Value::Object(filtered)))
        }
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            "monid_run `input` must be a JSON object",
        )),
    }
}

/// Rounds to Monid's at-most-6-decimals `maxCost` limit.
pub(crate) fn round_cost(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

pub(crate) fn build_run_body(
    args: &Map<String, Value>,
    defaults: &RunDefaults,
) -> Result<Value, ProviderError> {
    let provider = required_string(args, "provider", "monid_run")?;
    let endpoint = required_string(args, "endpoint", "monid_run")?;
    let mut body = Map::new();
    body.insert("provider".to_string(), json!(provider));
    body.insert("endpoint".to_string(), json!(endpoint));
    if let Some(input) = run_input(args)? {
        body.insert("input".to_string(), input);
    }
    let max_cost = match optional_number(args, "max_cost_usd", "monid_run")? {
        Some(value) => {
            if !crate::valid_max_cost(value) {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "monid_run `max_cost_usd` must be between 0 and 1000",
                ));
            }
            value
        }
        None => defaults.max_cost_usd,
    };
    if !crate::valid_max_cost(max_cost) {
        return Err(provider_error(
            400,
            "invalid_request",
            "monid_run `max_cost_usd` must be between 0 and 1000",
        ));
    }
    body.insert("maxCost".to_string(), json!(round_cost(max_cost)));
    let tag = match string_arg(args, "tag", "monid_run")? {
        Some(tag) => {
            if !crate::valid_tag(tag) {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "monid_run `tag` must be 1-128 printable ASCII characters with no '#' and no leading or trailing space",
                ));
            }
            Some(tag.to_string())
        }
        None => defaults.tag.clone(),
    };
    if let Some(tag) = tag {
        body.insert("tag".to_string(), json!(tag));
    }
    Ok(Value::Object(body))
}

pub(crate) fn run_wait_ms(args: &Map<String, Value>) -> Result<u64, ProviderError> {
    let wait = optional_integer(
        args,
        "wait_ms",
        "monid_run",
        0,
        Some(TOOL_POLL_BUDGET_MS as i64),
    )?;
    Ok(wait
        .map(|value| value as u64)
        .unwrap_or(TOOL_POLL_BUDGET_MS))
}

fn build_run_get_url(base_url: &str, args: &Map<String, Value>) -> Result<String, ProviderError> {
    let run_id = required_string(args, "run_id", "monid_run_get")?;
    let output = string_arg(args, "output", "monid_run_get")?;
    if let Some(output) = output
        && !matches!(output, "inline" | "omit" | "slice" | "link")
    {
        return Err(provider_error(
            400,
            "invalid_request",
            "monid_run_get `output` must be inline, omit, slice or link",
        ));
    }
    let offset = optional_integer(args, "output_offset", "monid_run_get", 0, None)?;
    let max_bytes = optional_integer(args, "output_max_bytes", "monid_run_get", 1, None)?;
    if (offset.is_some() || max_bytes.is_some()) && output != Some("slice") {
        return Err(provider_error(
            400,
            "invalid_request",
            "monid_run_get `output_offset`/`output_max_bytes` require `output: \"slice\"`",
        ));
    }
    let mut query: Vec<String> = Vec::new();
    if let Some(output) = output {
        query.push(format!("output={}", percent_encode(output)));
    }
    if let Some(offset) = offset {
        query.push(format!("outputOffset={offset}"));
    }
    if let Some(max_bytes) = max_bytes {
        query.push(format!("outputMaxBytes={max_bytes}"));
    }
    let mut url = format!("{}/v1/runs/{}", api_base(base_url), percent_encode(run_id));
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query.join("&"));
    }
    Ok(url)
}

fn build_stop_url(base_url: &str, args: &Map<String, Value>) -> Result<String, ProviderError> {
    let run_id = required_string(args, "run_id", "monid_run_stop")?;
    Ok(format!(
        "{}/v1/runs/{}/stop",
        api_base(base_url),
        percent_encode(run_id)
    ))
}

fn build_catalog_url(base_url: &str, args: &Map<String, Value>) -> Result<String, ProviderError> {
    let mut query: Vec<String> = Vec::new();
    for (key, upstream) in [
        ("q", "q"),
        ("category", "category"),
        ("provider", "provider"),
        ("cursor", "cursor"),
        ("x402_network", "x402Network"),
        ("effects", "effects"),
        ("tags", "tags"),
        ("exclude_tags", "excludeTags"),
    ] {
        if let Some(value) = string_arg(args, key, "monid_catalog")? {
            query.push(format!("{upstream}={}", percent_encode(value)));
        }
    }
    if let Some(limit) =
        optional_integer(args, "limit", "monid_catalog", 1, Some(MAX_CATALOG_LIMIT))?
    {
        query.push(format!("limit={limit}"));
    }
    for (key, upstream) in [("readonly", "readonly"), ("supports_x402", "supportsX402")] {
        if let Some(value) = optional_bool(args, key, "monid_catalog")? {
            query.push(format!("{upstream}={value}"));
        }
    }
    let mut url = format!("{}/public/v1/endpoints", api_base(base_url));
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query.join("&"));
    }
    Ok(url)
}

pub(crate) fn discover_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_discover_body(args)?;
    json_post_request(
        format!("{}/v1/discover/endpoints", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn inspect_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_inspect_body(args)?;
    json_post_request(format!("{}/v1/inspect", api_base(base_url)), api_key, &body)
}

pub(crate) fn run_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
    defaults: &RunDefaults,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_run_body(args, defaults)?;
    json_post_request(format!("{}/v1/run", api_base(base_url)), api_key, &body)
}

pub(crate) fn run_get_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    Ok(get_request(build_run_get_url(base_url, args)?, api_key))
}

pub(crate) fn stop_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let url = build_stop_url(base_url, args)?;
    json_post_request(url, api_key, &json!({}))
}

pub(crate) fn balance_request(base_url: &str, api_key: &str) -> host_api::HttpRequest {
    get_request(format!("{}/v1/wallet/balance", api_base(base_url)), api_key)
}

pub(crate) fn catalog_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    Ok(get_request(build_catalog_url(base_url, args)?, api_key))
}

pub(crate) fn whoami_request(base_url: &str, api_key: &str) -> host_api::HttpRequest {
    get_request(format!("{}/v1/auth/whoami", api_base(base_url)), api_key)
}

fn run_poll_url(base_url: &str, run_id: &str) -> String {
    format!("{}/v1/runs/{}", api_base(base_url), percent_encode(run_id))
}

// ---------------------------------------------------------------------------------------
// Response handling
// ---------------------------------------------------------------------------------------

fn is_run_object(value: &Value) -> bool {
    value
        .get("runId")
        .and_then(Value::as_str)
        .is_some_and(|run_id| !run_id.is_empty())
        && value
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| !status.is_empty())
}

fn is_error_envelope(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object
        .get("errorCode")
        .and_then(Value::as_str)
        .is_some_and(|code| !code.is_empty())
        || (object.get("code").is_some_and(Value::is_number)
            && object.get("message").and_then(Value::as_str).is_some())
}

fn monid_error(http_status: u16, value: &Value) -> ProviderError {
    let object = value.as_object();
    let body_status = object
        .and_then(|object| object.get("code"))
        .and_then(Value::as_u64)
        .filter(|code| (100..=599).contains(code))
        .map(|code| code as u16);
    let status = body_status.unwrap_or(http_status);
    let code = object
        .and_then(|object| object.get("errorCode"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .unwrap_or("upstream_error")
        .to_string();
    let message = object
        .and_then(|object| object.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(|message| truncate(message, 500))
        .unwrap_or_else(|| format!("Monid returned HTTP {http_status}"));
    ProviderError {
        status,
        code,
        message,
    }
}

fn upstream_http_error(status: u16, body: &[u8]) -> ProviderError {
    if let Ok(value) = serde_json::from_slice::<Value>(body)
        && is_error_envelope(&value)
    {
        return monid_error(status, &value);
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    let message = if text.is_empty() {
        format!("Monid returned HTTP {status}")
    } else {
        truncate(&text, 500)
    };
    provider_error(status, "upstream_error", message)
}

fn simple_response(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    if (200..300).contains(&response.status) {
        let value = parse_json_body(&response.body)?;
        return Ok(Outcome {
            content: vec![text_block(&value)],
            is_error: false,
            usd: None,
        });
    }
    Err(upstream_http_error(response.status, &response.body))
}

/// Parse a `/v1/run` or `/v1/runs/{id}` response: a run body wins on any HTTP status (a
/// synchronous run's HTTP status mirrors the provider's own status, so a completed run can
/// arrive with 4xx/5xx); Monid error envelopes `{code, message, errorCode}` map to
/// `provider-error`.
fn parse_run_or_error(response: &host_api::HttpResponse) -> Result<Value, ProviderError> {
    let parsed = match serde_json::from_slice::<Value>(&response.body) {
        Ok(value) => Some(value),
        Err(_) if (200..300).contains(&response.status) => {
            return Err(provider_error(
                502,
                "upstream_error",
                "Monid returned invalid JSON",
            ));
        }
        Err(_) => None,
    };
    if let Some(value) = &parsed {
        if is_run_object(value) {
            return Ok(value.clone());
        }
        if is_error_envelope(value) {
            return Err(monid_error(response.status, value));
        }
    }
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    Err(provider_error(
        502,
        "upstream_error",
        "Monid run response has no runId/status",
    ))
}

/// A poll response (`GET /v1/runs/{runId}`): a run body wins over error-shaped fields
/// (same order as `parse_run_or_error`); an error envelope maps to `provider-error`.
fn parse_poll_response(response: &host_api::HttpResponse) -> Result<Value, ProviderError> {
    if !(200..=299).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    let value = parse_json_body(&response.body)?;
    if is_run_object(&value) {
        return Ok(value);
    }
    if is_error_envelope(&value) {
        return Err(monid_error(502, &value));
    }
    Err(provider_error(
        502,
        "upstream_error",
        "Monid run response has no runId/status",
    ))
}

fn blocked_error(value: &Value) -> ProviderError {
    let reason = value
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(|reason| truncate(reason, 500));
    provider_error(
        402,
        "blocked",
        reason.unwrap_or_else(|| "Monid blocked the run".to_string()),
    )
}

fn classify_run_value(value: &Value) -> Result<RunReply, ProviderError> {
    match value.get("status").and_then(Value::as_str) {
        Some("READY" | "RUNNING" | "STOPPING") => Ok(RunReply::Pending(value.clone())),
        Some("BLOCKED") => Err(blocked_error(value)),
        Some("COMPLETED" | "FAILED" | "STOPPED" | "TIMED_OUT") => {
            Ok(RunReply::Terminal(value.clone()))
        }
        Some(other) => Err(provider_error(
            502,
            "upstream_error",
            format!("unexpected Monid run status `{other}`"),
        )),
        None => Err(provider_error(
            502,
            "upstream_error",
            "Monid run has no status",
        )),
    }
}

fn money_value(object: &Map<String, Value>) -> Option<f64> {
    if let Some(currency) = object.get("currency").and_then(Value::as_str)
        && currency != "USD"
    {
        return None;
    }
    object
        .get("value")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// The run's USD cost: `cost.value`, else `billing.reportedCost` (`MICRO_DOLLAR` / 1e6 or
/// `USD`), else `0` when the declared `price.amount.value` is 0.
pub(crate) fn run_cost_usd(value: &Value) -> Option<f64> {
    if let Some(cost) = value.get("cost").and_then(Value::as_object)
        && let Some(usd) = money_value(cost)
    {
        return Some(usd);
    }
    if let Some(reported) = value
        .pointer("/billing/reportedCost")
        .and_then(Value::as_object)
        && let Some(usd) = money_value(reported)
    {
        match reported.get("unit").and_then(Value::as_str) {
            Some("MICRO_DOLLAR") => return Some(usd / 1_000_000.0),
            Some("USD") => return Some(usd),
            _ => {}
        }
    }
    if let Some(price) = value.pointer("/price/amount").and_then(Value::as_object)
        && money_value(price) == Some(0.0)
    {
        return Some(0.0);
    }
    None
}

fn run_is_error(value: &Value) -> bool {
    match value.get("status").and_then(Value::as_str) {
        Some("COMPLETED") => value
            .pointer("/providerResponse/httpStatus")
            .and_then(Value::as_u64)
            .is_some_and(|status| !(200..=299).contains(&status)),
        Some("BLOCKED" | "FAILED" | "TIMED_OUT" | "STOPPED") => true,
        _ => false,
    }
}

fn run_outcome(value: Value) -> Outcome {
    let usd = run_cost_usd(&value);
    let is_error = run_is_error(&value);
    Outcome {
        content: vec![text_block(&value)],
        is_error,
        usd,
    }
}

/// A free read of an existing run (`monid_run_get`, the aimlapi `video_get` pattern, D122):
/// reports `measures.calls = 1` only — the run's cost is in the returned JSON and is
/// reported once by `monid_run`, not re-reported on every read.
fn read_outcome(value: Value) -> Outcome {
    let is_error = run_is_error(&value);
    Outcome {
        content: vec![text_block(&value)],
        is_error,
        usd: None,
    }
}

fn pending_outcome(value: Value) -> Outcome {
    Outcome {
        content: vec![text_block(&value)],
        is_error: false,
        usd: None,
    }
}

fn next_delay(delay: u64, cap: u64) -> u64 {
    (delay.saturating_mul(3) / 2).min(cap)
}

async fn sleep_ms(ms: u64) {
    atomic_router_provider_sdk::wasi::clocks::monotonic_clock::wait_for(
        ms.saturating_mul(1_000_000),
    )
    .await;
}

async fn monid_run(
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
    defaults: &RunDefaults,
) -> Result<Outcome, ProviderError> {
    let wait_ms = run_wait_ms(args)?;
    // The poll budget covers the POST too: the host `tool_run_ms` deadline starts at invoke
    // entry, so the clock starts before `/v1/run` is sent (aimlapi `tools_run` pattern).
    let started = host_api::now_ms();
    let request = run_request(base_url, api_key, args, defaults)?;
    let response = http_fetch(request)?;
    let mut last = parse_run_or_error(&response)?;
    match classify_run_value(&last)? {
        RunReply::Terminal(value) => return Ok(run_outcome(value)),
        RunReply::Pending(value) => last = value,
    }
    let run_id = last
        .get("runId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if run_id.is_empty() {
        return Err(provider_error(
            502,
            "upstream_error",
            "Monid run response has no runId",
        ));
    }
    let mut delay = POLL_START_MS;
    loop {
        let elapsed = host_api::now_ms().saturating_sub(started);
        if elapsed >= wait_ms {
            return Ok(pending_outcome(last));
        }
        let remaining = wait_ms - elapsed;
        sleep_ms(delay.min(remaining)).await;
        let poll = http_fetch(get_request(run_poll_url(base_url, &run_id), api_key))?;
        last = parse_poll_response(&poll)?;
        match classify_run_value(&last)? {
            RunReply::Terminal(value) => return Ok(run_outcome(value)),
            RunReply::Pending(value) => {
                last = value;
                delay = next_delay(delay, POLL_MAX_MS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_provider_sdk::atomic_router::provider::types::{Invocation, Surface};
    use serde_json::json;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    fn defaults() -> RunDefaults {
        RunDefaults {
            max_cost_usd: 0.5,
            tag: None,
        }
    }

    fn http_response(status: u16, body: Value) -> host_api::HttpResponse {
        host_api::HttpResponse {
            status,
            headers: vec![],
            body: serde_json::to_vec(&body).expect("json"),
        }
    }

    fn invocation(entry: Option<&str>, payload: &[u8]) -> Invocation {
        Invocation {
            surface: Surface::Tool,
            model: None,
            entry: entry.map(str::to_string),
            payload: payload.to_vec(),
            inbound: None,
        }
    }

    fn envelope(outcome: &Outcome) -> Value {
        serde_json::from_slice(&opaque_bytes(outcome).expect("bytes")).expect("JSON")
    }

    fn valid_price(price: &crate::Price) {
        assert_eq!(price.currency, "USD");
        assert!(!price.rules.is_empty());
        assert!(price.rules.len() <= 64);
        for rule in &price.rules {
            assert!(!rule.measure.is_empty());
            assert!(rule.rate.is_finite() && rule.rate >= 0.0);
            assert!(rule.per.is_finite() && rule.per > 0.0);
        }
    }

    #[test]
    fn entries_expose_all_tools_with_zero_sort_price_rules() {
        let entries = entries();
        assert_eq!(entries.len(), 8);
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(names, ENTRY_NAMES);
        for entry in &entries {
            assert_eq!(entry.kind, EntryKind::Tool);
            let manifest = &entry.manifest;
            assert!(!manifest.description.is_empty());
            assert!(manifest.description.len() <= 1024);
            assert!(manifest.tags.iter().any(|tag| tag == "monid"));
            assert!(manifest.output_schema.is_none());
            let price = &manifest.price;
            valid_price(price);
            assert_eq!(price.rules.len(), 2);
            assert_eq!(price.rules[0].measure, "calls");
            assert_eq!(price.rules[0].rate, 0.0);
            assert_eq!(price.rules[0].per, 1.0);
            assert_eq!(price.rules[1].measure, "usd");
            assert_eq!(price.rules[1].rate, 1.0);
            assert_eq!(price.rules[1].per, 1.0);
            // sort_price for a tool entry is the `calls` canonical usage: 1 * 0 / 1 = 0.
            assert_eq!(1.0 * price.rules[0].rate / price.rules[0].per, 0.0);
            let schema: Value =
                serde_json::from_str(&manifest.input_schema).expect("input_schema JSON");
            assert_eq!(schema["type"], "object");
            assert!(schema["properties"].is_object());
        }
        for name in ENTRY_NAMES {
            assert!(entry_spec(name).is_some(), "missing spec {name}");
        }
        assert!(entry_spec("nope").is_none());
    }

    #[test]
    fn schemas_declare_required_fields_and_run_envelope() {
        let schema = |name: &str| -> Value {
            let spec = entry_spec(name).expect("spec");
            serde_json::from_str(spec.input_schema).expect("schema")
        };
        assert_eq!(schema("monid_discover")["required"], json!(["q"]));
        assert_eq!(
            schema("monid_inspect")["required"],
            json!(["provider", "endpoint"])
        );
        assert_eq!(
            schema("monid_run")["required"],
            json!(["provider", "endpoint"])
        );
        let run = schema("monid_run");
        assert_eq!(
            run["properties"]["input"]["properties"]
                .as_object()
                .expect("input props")
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>(),
            ["body", "pathParams", "queryParams"]
                .into_iter()
                .map(str::to_string)
                .collect()
        );
        assert_eq!(
            run["properties"]["wait_ms"]["maximum"],
            json!(TOOL_POLL_BUDGET_MS)
        );
        assert_eq!(schema("monid_run_get")["required"], json!(["run_id"]));
        assert_eq!(
            schema("monid_run_get")["properties"]["output"]["enum"],
            json!(["inline", "omit", "slice", "link"])
        );
        assert_eq!(schema("monid_run_stop")["required"], json!(["run_id"]));
        assert!(schema("monid_balance")["properties"].is_object());
        assert!(schema("monid_catalog")["properties"]["q"].is_object());
        assert!(schema("monid_whoami")["properties"].is_object());
    }

    #[test]
    fn descriptor_validates_against_contract_limits() {
        let descriptor = crate::descriptor();
        assert_eq!(descriptor.contract, "atomic-router:provider@0.2.0");
        assert!(descriptor.models.len() <= 8192);
        assert!(descriptor.entries.len() <= 8192);
        assert!(descriptor.settings.len() <= 64);
        assert!(descriptor.hosts.len() <= 64);
        assert!(descriptor.skills.len() <= 16);

        let mut entry_keys = std::collections::BTreeSet::new();
        let mut mcp_names = std::collections::BTreeSet::new();
        for entry in &descriptor.entries {
            assert_eq!(entry.kind, EntryKind::Tool);
            let manifest = &entry.manifest;
            assert!(!manifest.name.is_empty());
            assert!(manifest.name.chars().count() <= 128);
            assert!(entry_keys.insert(manifest.name.clone()));
            let raw_mcp = format!("local_atomic_router_provider_monid__{}", manifest.name);
            let mcp: String = raw_mcp
                .chars()
                .map(|c| {
                    let c = c.to_ascii_lowercase();
                    if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            assert!(mcp.len() <= 64, "mcp_name {mcp} is longer than 64");
            assert!(mcp_names.insert(mcp));
            let schema: Value = serde_json::from_str(&manifest.input_schema)
                .unwrap_or_else(|error| panic!("{} input_schema: {error}", manifest.name));
            assert!(schema.is_object());
            assert_eq!(schema["type"], "object");
            valid_price(&manifest.price);
        }

        let mut setting_names = std::collections::BTreeSet::new();
        for setting in &descriptor.settings {
            assert!(!setting.name.is_empty());
            assert!(setting_names.insert(setting.name.clone()));
            if let Some(default) = &setting.default
                && setting.kind == SettingKind::Url
            {
                assert!(crate::valid_http_url(default));
            }
        }
        assert!(crate::valid_http_url(crate::DEFAULT_BASE_URL));
        assert_eq!(crate::DEFAULT_BASE_URL, "https://api.monid.ai");
        for host in &descriptor.hosts {
            assert!(
                !host.is_empty()
                    && host.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == '.'
                        || c == '-')
            );
        }
        assert_eq!(descriptor.hosts, vec!["api.monid.ai".to_string()]);

        for skill in &descriptor.skills {
            assert!(!skill.name.is_empty());
            assert!(!skill.description.is_empty());
            assert!(skill.files.len() <= 32);
            let total: usize = skill.files.iter().map(|file| file.contents.len()).sum();
            assert!(total <= 128 * 1024);
            let skill_md = skill
                .files
                .iter()
                .find(|file| file.path == "SKILL.md")
                .expect("SKILL.md present");
            assert!(crate::skill_frontmatter_valid_mirror(&skill_md.contents));
            assert!(skill_md.contents.contains("name: monid"));
        }
    }

    #[test]
    fn build_discover_body_maps_arguments_and_validates() {
        let body = build_discover_body(&args(json!({
            "q": "job postings by company",
            "limit": 3,
            "category": "jobs",
            "min_score": 0.2,
            "readonly": true,
            "tags": ["free", "no-markup"],
            "exclude_tags": ["promotion"],
            "include_unavailable": false,
            "supports_x402": true,
            "flatten": false
        })))
        .expect("body");
        assert_eq!(
            body,
            json!({
                "q": "job postings by company",
                "limit": 3,
                "category": "jobs",
                "minScore": 0.2,
                "readonly": true,
                "tags": ["free", "no-markup"],
                "excludeTags": ["promotion"],
                "includeUnavailable": false,
                "supportsX402": true,
                "flatten": false
            })
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x"}))).expect("min"),
            json!({"q": "x"})
        );
        assert_eq!(
            build_discover_body(&args(json!({})))
                .expect_err("missing q")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "   "})))
                .expect_err("blank q")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": 7})))
                .expect_err("bad q")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "limit": 0})))
                .expect_err("limit")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "limit": 201})))
                .expect_err("limit max")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "limit": 1.5})))
                .expect_err("limit int")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "min_score": 2.1})))
                .expect_err("score")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "tags": []})))
                .expect_err("empty tags")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "tags": ["bogus"]})))
                .expect_err("bad tag")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_discover_body(&args(json!({"q": "x", "readonly": "yes"})))
                .expect_err("bad bool")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn build_inspect_body_requires_provider_and_endpoint() {
        assert_eq!(
            build_inspect_body(&args(json!({
                "provider": "litescrape", "endpoint": "/greenhouse/jobs"
            })))
            .expect("body"),
            json!({"provider": "litescrape", "endpoint": "/greenhouse/jobs"})
        );
        for missing in [
            json!({"endpoint": "/x"}),
            json!({"provider": "p"}),
            json!({}),
        ] {
            assert_eq!(
                build_inspect_body(&args(missing))
                    .expect_err("missing")
                    .code,
                "invalid_request"
            );
        }
        assert_eq!(
            build_inspect_body(&args(json!({"provider": "", "endpoint": "/x"})))
                .expect_err("empty")
                .code,
            "invalid_request"
        );
        assert_eq!(
            build_inspect_body(&args(json!({"provider": 1, "endpoint": "/x"})))
                .expect_err("type")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn build_run_body_uses_defaults_and_validates() {
        let body = build_run_body(
            &args(json!({
                "provider": "litescrape",
                "endpoint": "/greenhouse/jobs",
                "input": {"queryParams": {"board": "cloudflare", "limit": 3}}
            })),
            &defaults(),
        )
        .expect("body");
        assert_eq!(
            body,
            json!({
                "provider": "litescrape",
                "endpoint": "/greenhouse/jobs",
                "input": {"queryParams": {"board": "cloudflare", "limit": 3}},
                "maxCost": 0.5
            })
        );

        let mut with_tag = defaults();
        with_tag.tag = Some("default-tag".to_string());
        let body = build_run_body(
            &args(json!({
                "provider": "p",
                "endpoint": "/e",
                "max_cost_usd": 0.00015,
                "tag": "atomic-router-probe"
            })),
            &with_tag,
        )
        .expect("override");
        assert_eq!(
            body,
            json!({
                "provider": "p",
                "endpoint": "/e",
                "maxCost": 0.00015,
                "tag": "atomic-router-probe"
            })
        );

        let body = build_run_body(&args(json!({"provider": "p", "endpoint": "/e"})), &with_tag)
            .expect("default tag");
        assert_eq!(body["tag"], "default-tag");

        let body = build_run_body(
            &args(json!({"provider": "p", "endpoint": "/e", "max_cost_usd": 0.1234567})),
            &defaults(),
        )
        .expect("rounding");
        assert_eq!(body["maxCost"], 0.123457);
        let body = build_run_body(
            &args(json!({"provider": "p", "endpoint": "/e", "max_cost_usd": 0})),
            &defaults(),
        )
        .expect("zero");
        assert_eq!(body["maxCost"], 0.0);

        let body = build_run_body(
            &args(json!({
                "provider": "p",
                "endpoint": "/e",
                "input": {"body": {"a": 1}, "pathParams": {"id": "x"}, "queryParams": null}
            })),
            &defaults(),
        )
        .expect("input envelope");
        assert_eq!(
            body["input"],
            json!({"body": {"a": 1}, "pathParams": {"id": "x"}})
        );

        for (value, label) in [
            (json!({"endpoint": "/e"}), "missing provider"),
            (json!({"provider": "p"}), "missing endpoint"),
            (
                json!({"provider": "p", "endpoint": "/e", "max_cost_usd": -1}),
                "negative cost",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "max_cost_usd": 1001}),
                "large cost",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "max_cost_usd": "0.1"}),
                "string cost",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "tag": "bad#tag"}),
                "bad tag",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "tag": 5}),
                "tag type",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "input": []}),
                "input array",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "input": {"bogus": {}}}),
                "input key",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "input": {"body": 1}}),
                "input body",
            ),
            (
                json!({"provider": "p", "endpoint": "/e", "input": {"queryParams": []}}),
                "input query",
            ),
        ] {
            assert_eq!(
                build_run_body(&args(value), &defaults())
                    .expect_err(label)
                    .code,
                "invalid_request",
                "{label}"
            );
        }

        let bad_defaults = RunDefaults {
            max_cost_usd: 2000.0,
            tag: None,
        };
        assert_eq!(
            build_run_body(
                &args(json!({"provider": "p", "endpoint": "/e"})),
                &bad_defaults
            )
            .expect_err("bad default cost")
            .code,
            "invalid_request"
        );
    }

    #[test]
    fn wait_ms_is_bounded() {
        assert_eq!(run_wait_ms(&args(json!({}))).expect("default"), 55_000);
        assert_eq!(run_wait_ms(&args(json!({"wait_ms": 0}))).expect("zero"), 0);
        assert_eq!(
            run_wait_ms(&args(json!({"wait_ms": 1500}))).expect("value"),
            1500
        );
        assert_eq!(
            run_wait_ms(&args(json!({"wait_ms": 55_000}))).expect("max"),
            55_000
        );
        assert_eq!(
            run_wait_ms(&args(json!({"wait_ms": 55_001})))
                .expect_err("too large")
                .code,
            "invalid_request"
        );
        assert_eq!(
            run_wait_ms(&args(json!({"wait_ms": -1})))
                .expect_err("negative")
                .code,
            "invalid_request"
        );
        assert_eq!(
            run_wait_ms(&args(json!({"wait_ms": 1.5})))
                .expect_err("fraction")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn run_get_url_builds_query_and_validates() {
        assert_eq!(
            build_run_get_url("https://api.monid.ai/", &args(json!({"run_id": "01MAJC"})))
                .expect("url"),
            "https://api.monid.ai/v1/runs/01MAJC"
        );
        assert_eq!(
            build_run_get_url(
                "https://api.monid.ai",
                &args(json!({
                    "run_id": "a/b",
                    "output": "slice",
                    "output_offset": 65536,
                    "output_max_bytes": 4096
                }))
            )
            .expect("url"),
            "https://api.monid.ai/v1/runs/a%2Fb?output=slice&outputOffset=65536&outputMaxBytes=4096"
        );
        assert_eq!(
            build_run_get_url(
                "https://api.monid.ai",
                &args(json!({"run_id": "r", "output": "link"}))
            )
            .expect("url"),
            "https://api.monid.ai/v1/runs/r?output=link"
        );
        for (value, label) in [
            (json!({}), "missing run_id"),
            (json!({"run_id": ""}), "empty run_id"),
            (json!({"run_id": 5}), "bad run_id"),
            (json!({"run_id": "r", "output": "raw"}), "bad output"),
            (
                json!({"run_id": "r", "output_offset": 10}),
                "offset without slice",
            ),
            (
                json!({"run_id": "r", "output_max_bytes": 10}),
                "max bytes without slice",
            ),
            (
                json!({"run_id": "r", "output": "slice", "output_offset": -1}),
                "negative offset",
            ),
            (
                json!({"run_id": "r", "output": "slice", "output_max_bytes": 0}),
                "zero max bytes",
            ),
        ] {
            assert_eq!(
                build_run_get_url("https://api.monid.ai", &args(value))
                    .expect_err(label)
                    .code,
                "invalid_request",
                "{label}"
            );
        }
    }

    #[test]
    fn stop_catalog_balance_whoami_request_shapes() {
        let stop = stop_request(
            "https://api.monid.ai/",
            "secret",
            &args(json!({"run_id": "a/b"})),
        )
        .expect("stop");
        assert_eq!(stop.method, "POST");
        assert_eq!(stop.url, "https://api.monid.ai/v1/runs/a%2Fb/stop");
        assert_eq!(
            serde_json::from_slice::<Value>(stop.body.as_deref().expect("body")).expect("json"),
            json!({})
        );
        assert!(
            stop.headers
                .contains(&("authorization".to_string(), "Bearer secret".to_string()))
        );
        assert!(
            stop.headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        assert_eq!(
            stop_request("https://api.monid.ai", "k", &args(json!({})))
                .expect_err("missing run_id")
                .code,
            "invalid_request"
        );

        assert_eq!(
            build_catalog_url("https://api.monid.ai", &args(json!({}))).expect("url"),
            "https://api.monid.ai/public/v1/endpoints"
        );
        let catalog = catalog_request(
            "https://api.monid.ai/",
            "secret",
            &args(json!({
                "q": "job boards",
                "category": "jobs",
                "provider": "litescrape",
                "limit": 5,
                "cursor": "c/1",
                "readonly": true,
                "supports_x402": false,
                "x402_network": "eip155:8453",
                "effects": "creates,deletes",
                "tags": "free,no-markup",
                "exclude_tags": "promotion"
            })),
        )
        .expect("catalog");
        assert_eq!(catalog.method, "GET");
        assert_eq!(
            catalog.url,
            "https://api.monid.ai/public/v1/endpoints?q=job%20boards&category=jobs&provider=litescrape&cursor=c%2F1&x402Network=eip155%3A8453&effects=creates%2Cdeletes&tags=free%2Cno-markup&excludeTags=promotion&limit=5&readonly=true&supportsX402=false"
        );
        assert!(
            catalog
                .headers
                .contains(&("authorization".to_string(), "Bearer secret".to_string()))
        );
        assert!(
            !catalog
                .headers
                .iter()
                .any(|(name, _)| name == "content-type")
        );
        assert!(catalog.body.is_none());
        assert_eq!(
            build_catalog_url("https://api.monid.ai", &args(json!({"limit": 0})))
                .expect_err("limit")
                .code,
            "invalid_request"
        );

        let balance = balance_request("https://api.monid.ai/", "secret");
        assert_eq!(balance.method, "GET");
        assert_eq!(balance.url, "https://api.monid.ai/v1/wallet/balance");
        assert!(balance.body.is_none());
        let whoami = whoami_request("https://api.monid.ai/", "secret");
        assert_eq!(whoami.method, "GET");
        assert_eq!(whoami.url, "https://api.monid.ai/v1/auth/whoami");
    }

    #[test]
    fn discover_inspect_and_run_requests_carry_json_and_auth() {
        let discover = discover_request(
            "https://api.monid.ai/",
            "secret",
            &args(json!({"q": "jobs", "limit": 3})),
        )
        .expect("discover");
        assert_eq!(discover.method, "POST");
        assert_eq!(discover.url, "https://api.monid.ai/v1/discover/endpoints");
        assert!(
            discover
                .headers
                .contains(&("authorization".to_string(), "Bearer secret".to_string()))
        );
        assert!(
            discover
                .headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(discover.body.as_deref().expect("body")).expect("json"),
            json!({"q": "jobs", "limit": 3})
        );

        let inspect = inspect_request(
            "https://api.monid.ai",
            "secret",
            &args(json!({"provider": "litescrape", "endpoint": "/greenhouse/jobs"})),
        )
        .expect("inspect");
        assert_eq!(inspect.method, "POST");
        assert_eq!(inspect.url, "https://api.monid.ai/v1/inspect");
        assert_eq!(
            serde_json::from_slice::<Value>(inspect.body.as_deref().expect("body")).expect("json"),
            json!({"provider": "litescrape", "endpoint": "/greenhouse/jobs"})
        );

        let mut with_tag = defaults();
        with_tag.tag = Some("tag".to_string());
        let run = run_request(
            "https://api.monid.ai/",
            "secret",
            &args(json!({
                "provider": "litescrape",
                "endpoint": "/greenhouse/jobs",
                "input": {"queryParams": {"board": "cloudflare", "limit": 3}},
                "max_cost_usd": 0.00015
            })),
            &with_tag,
        )
        .expect("run");
        assert_eq!(run.method, "POST");
        assert_eq!(run.url, "https://api.monid.ai/v1/run");
        assert_eq!(
            serde_json::from_slice::<Value>(run.body.as_deref().expect("body")).expect("json"),
            json!({
                "provider": "litescrape",
                "endpoint": "/greenhouse/jobs",
                "input": {"queryParams": {"board": "cloudflare", "limit": 3}},
                "maxCost": 0.00015,
                "tag": "tag"
            })
        );
        let run_get = run_get_request(
            "https://api.monid.ai",
            "secret",
            &args(json!({"run_id": "01MAJC"})),
        )
        .expect("run_get");
        assert_eq!(run_get.method, "GET");
        assert_eq!(run_get.url, "https://api.monid.ai/v1/runs/01MAJC");
    }

    #[test]
    fn cost_parsing_prefers_cost_then_billing_then_free_price() {
        assert_eq!(
            run_cost_usd(
                &json!({"status": "COMPLETED", "cost": {"value": 0.00015, "currency": "USD"}})
            ),
            Some(0.00015)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "billing": {"reportedCost": {"currency": "USD", "value": 150, "unit": "MICRO_DOLLAR"}}
            })),
            Some(0.00015)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "billing": {"reportedCost": {"currency": "USD", "value": 0.25, "unit": "USD"}}
            })),
            Some(0.25)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "cost": {"value": 0.01, "currency": "USD"},
                "billing": {"reportedCost": {"currency": "USD", "value": 150, "unit": "MICRO_DOLLAR"}}
            })),
            Some(0.01)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "price": {"type": "PER_CALL", "amount": {"value": 0.0, "currency": "USD"}}
            })),
            Some(0.0)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "price": {"type": "PER_CALL", "amount": {"value": 0.00015, "currency": "USD"}}
            })),
            None
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "cost": {"value": 0.5, "currency": "EUR"},
                "billing": {"reportedCost": {"currency": "USD", "value": 100, "unit": "MICRO_DOLLAR"}}
            })),
            Some(0.0001)
        );
        assert_eq!(
            run_cost_usd(&json!({
                "status": "COMPLETED",
                "billing": {"reportedCost": {"currency": "USD", "value": 12, "unit": "UNKNOWN"}}
            })),
            None
        );
        assert_eq!(run_cost_usd(&json!({"status": "RUNNING"})), None);
        assert_eq!(
            run_cost_usd(&json!({"status": "COMPLETED", "cost": {"value": -1, "currency": "USD"}})),
            None
        );
        assert_eq!(
            run_cost_usd(
                &json!({"status": "COMPLETED", "cost": {"value": "x", "currency": "USD"}})
            ),
            None
        );
    }

    #[test]
    fn run_outcome_marks_errors_and_reports_usd() {
        let completed = run_outcome(json!({
            "runId": "r1",
            "status": "COMPLETED",
            "providerResponse": {"httpStatus": 200},
            "output": {"jobs": []},
            "cost": {"value": 0.00015, "currency": "USD"}
        }));
        assert!(!completed.is_error);
        assert_eq!(completed.usd, Some(0.00015));
        let out = envelope(&completed);
        assert_eq!(out["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(out["is_error"], false);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert_eq!(out["usage"]["measures"]["usd"], 0.00015);
        let text: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().expect("text")).expect("JSON");
        assert_eq!(text["output"], json!({"jobs": []}));
        assert_eq!(text["runId"], "r1");

        let provider_failed = run_outcome(json!({
            "runId": "r2",
            "status": "COMPLETED",
            "providerResponse": {"httpStatus": 422},
            "output": {"error": "bad input"},
            "cost": {"value": 0.0, "currency": "USD"}
        }));
        assert!(provider_failed.is_error);
        assert_eq!(provider_failed.usd, Some(0.0));

        for status in ["FAILED", "TIMED_OUT", "STOPPED", "BLOCKED"] {
            let outcome = run_outcome(json!({"runId": "r", "status": status}));
            assert!(outcome.is_error, "{status}");
            assert_eq!(outcome.usd, None, "{status}");
        }
        let running = run_outcome(json!({"runId": "r", "status": "RUNNING"}));
        assert!(!running.is_error);
        assert_eq!(running.usd, None);
    }

    #[test]
    fn run_get_read_does_not_rereport_the_run_cost() {
        let run = json!({
            "runId": "r1",
            "status": "COMPLETED",
            "providerResponse": {"httpStatus": 200},
            "output": {"jobs": []},
            "cost": {"value": 0.00015, "currency": "USD"},
            "billing": {"reportedCost": {"currency": "USD", "value": 150, "unit": "MICRO_DOLLAR"}}
        });
        let read = read_outcome(run.clone());
        assert!(!read.is_error);
        assert_eq!(read.usd, None);
        let out = envelope(&read);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
        let text: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().expect("text")).expect("JSON");
        assert_eq!(text["cost"]["value"], 0.00015);

        // The run entry itself reports the cost once.
        let charged = run_outcome(run);
        assert_eq!(charged.usd, Some(0.00015));

        let failed = read_outcome(json!({"runId": "r2", "status": "FAILED"}));
        assert!(failed.is_error);
        assert_eq!(failed.usd, None);
    }

    #[test]
    fn blocked_run_is_402_blocked_with_reason() {
        let error = blocked_error(&json!({
            "runId": "r",
            "status": "BLOCKED",
            "reason": "Workspace monthly budget exceeded: $10.00 of $10.00"
        }));
        assert_eq!(error.status, 402);
        assert_eq!(error.code, "blocked");
        assert!(error.message.contains("monthly budget"));
        let fallback = blocked_error(&json!({"runId": "r", "status": "BLOCKED"}));
        assert_eq!(fallback.status, 402);
        assert_eq!(fallback.code, "blocked");
        assert!(!fallback.message.is_empty());
    }

    #[test]
    fn classify_run_value_handles_all_statuses() {
        for status in ["READY", "RUNNING", "STOPPING"] {
            assert!(matches!(
                classify_run_value(&json!({"runId": "r", "status": status})).expect("pending"),
                RunReply::Pending(_)
            ));
        }
        for status in ["COMPLETED", "FAILED", "STOPPED", "TIMED_OUT"] {
            assert!(matches!(
                classify_run_value(&json!({"runId": "r", "status": status})).expect("terminal"),
                RunReply::Terminal(_)
            ));
        }
        let blocked =
            classify_run_value(&json!({"runId": "r", "status": "BLOCKED", "reason": "cap"}))
                .expect_err("blocked");
        assert_eq!(blocked.status, 402);
        assert_eq!(blocked.code, "blocked");
        assert_eq!(blocked.message, "cap");
        assert_eq!(
            classify_run_value(&json!({"runId": "r", "status": "WEIRD"}))
                .expect_err("odd")
                .code,
            "upstream_error"
        );
        assert_eq!(
            classify_run_value(&json!({"runId": "r"}))
                .expect_err("no status")
                .code,
            "upstream_error"
        );
    }

    #[test]
    fn run_responses_map_completed_blocked_202_and_errors() {
        let completed = parse_run_or_error(&http_response(
            200,
            json!({
                "runId": "01MAJC",
                "status": "COMPLETED",
                "output": {"jobs": []},
                "cost": {"value": 0.00015, "currency": "USD"},
                "providerResponse": {"httpStatus": 200}
            }),
        ))
        .expect("200 run");
        assert!(matches!(
            classify_run_value(&completed).expect("terminal"),
            RunReply::Terminal(_)
        ));

        let blocked = parse_run_or_error(&http_response(
            200,
            json!({"runId": "01MAJC", "status": "BLOCKED", "reason": "run cap"}),
        ))
        .expect("200 blocked body");
        let error = classify_run_value(&blocked).expect_err("blocked");
        assert_eq!(error.status, 402);
        assert_eq!(error.code, "blocked");
        assert_eq!(error.message, "run cap");

        let accepted = parse_run_or_error(&http_response(
            202,
            json!({"runId": "01MAJC", "status": "READY"}),
        ))
        .expect("202");
        assert!(matches!(
            classify_run_value(&accepted).expect("pending"),
            RunReply::Pending(_)
        ));

        let provider_422 = parse_run_or_error(&http_response(
            422,
            json!({
                "runId": "r",
                "status": "COMPLETED",
                "providerResponse": {"httpStatus": 422},
                "cost": {"value": 0.0, "currency": "USD"}
            }),
        ))
        .expect("provider status run body");
        let outcome = run_outcome(provider_422);
        assert!(outcome.is_error);
        assert_eq!(outcome.usd, Some(0.0));

        let error = parse_run_or_error(&http_response(
            400,
            json!({
                "code": 400,
                "message": "estimated cost $0.20 is above maxCost $0.05",
                "errorCode": "MAX_COST_EXCEEDED"
            }),
        ))
        .expect_err("max cost");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "MAX_COST_EXCEEDED");
        assert!(error.message.contains("maxCost"));

        let error = parse_run_or_error(&http_response(
            404,
            json!({"code": 404, "message": "Run not found", "errorCode": "NOT_FOUND"}),
        ))
        .expect_err("404");
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "NOT_FOUND");

        let error = parse_run_or_error(&http_response(
            429,
            json!({"code": 429, "message": "Rate limited", "errorCode": "RATE_LIMITED"}),
        ))
        .expect_err("429");
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "RATE_LIMITED");

        let error = parse_run_or_error(&http_response(
            410,
            json!({
                "code": 410,
                "message": "Endpoint was retired",
                "errorCode": "ENDPOINT_RETIRED",
                "deprecation": {"reason": "gone"}
            }),
        ))
        .expect_err("410");
        assert_eq!(error.status, 410);
        assert_eq!(error.code, "ENDPOINT_RETIRED");

        let error = parse_run_or_error(&host_api::HttpResponse {
            status: 500,
            headers: vec![],
            body: b"gateway exploded".to_vec(),
        })
        .expect_err("raw 500");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("gateway exploded"));

        let error = parse_run_or_error(&host_api::HttpResponse {
            status: 200,
            headers: vec![],
            body: b"not json".to_vec(),
        })
        .expect_err("bad json");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");

        let error = parse_run_or_error(&http_response(200, json!({"ok": true})))
            .expect_err("no run fields");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");
    }

    #[test]
    fn poll_response_prefers_run_body_and_maps_errors() {
        let run_with_error_fields = json!({
            "runId": "r1",
            "status": "COMPLETED",
            "providerResponse": {"httpStatus": 429},
            "code": 429,
            "message": "provider rate limited",
            "errorCode": "RATE_LIMITED",
            "output": {"error": "rate limited"},
            "cost": {"value": 0.0, "currency": "USD"}
        });
        let parsed =
            parse_poll_response(&http_response(200, run_with_error_fields.clone())).expect("run");
        assert_eq!(parsed, run_with_error_fields);

        let error = parse_poll_response(&http_response(
            200,
            json!({"code": 400, "message": "bad", "errorCode": "BAD_REQUEST"}),
        ))
        .expect_err("error envelope on 200");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "BAD_REQUEST");

        let error = parse_poll_response(&http_response(
            404,
            json!({"code": 404, "message": "Run not found", "errorCode": "NOT_FOUND"}),
        ))
        .expect_err("404");
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "NOT_FOUND");

        let error = parse_poll_response(&http_response(200, json!({"ok": true})))
            .expect_err("no run fields");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");

        let error = parse_poll_response(&host_api::HttpResponse {
            status: 200,
            headers: vec![],
            body: b"not json".to_vec(),
        })
        .expect_err("bad json");
        assert_eq!(error.status, 502);

        let error = parse_poll_response(&host_api::HttpResponse {
            status: 503,
            headers: vec![],
            body: b"unavailable".to_vec(),
        })
        .expect_err("503");
        assert_eq!(error.status, 503);
        assert_eq!(error.code, "upstream_error");
    }

    #[test]
    fn monid_error_maps_envelopes_and_falls_back() {
        let error = monid_error(
            404,
            &json!({
                "code": 404,
                "message": "Endpoint '/nope' not found for provider 'nope'",
                "errorCode": "NOT_FOUND"
            }),
        );
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "NOT_FOUND");
        assert!(error.message.contains("/nope"));

        let error = monid_error(400, &json!({"code": 401, "message": "key"}));
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "key");

        let error = monid_error(503, &json!({"code": "weird", "message": "  "}));
        assert_eq!(error.status, 503);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "Monid returned HTTP 503");

        let error = upstream_http_error(
            400,
            br#"{"code":400,"message":"Bad Request","errorCode":"BAD_REQUEST"}"#,
        );
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "BAD_REQUEST");
        assert_eq!(error.message, "Bad Request");

        let error = upstream_http_error(502, b"");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "upstream_error");
        assert!(error.message.contains("502"));

        let long = "y".repeat(700);
        let error = upstream_http_error(400, long.as_bytes());
        assert!(error.message.chars().count() <= 501);
        assert!(error.message.ends_with('…'));
    }

    #[test]
    fn simple_response_returns_json_text_or_error() {
        let ok =
            simple_response(&http_response(200, json!({"items": [], "total": 0}))).expect("ok");
        assert!(!ok.is_error);
        assert_eq!(ok.usd, None);
        let out = envelope(&ok);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
        let text: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().expect("text")).expect("JSON");
        assert_eq!(text, json!({"items": [], "total": 0}));

        let error = simple_response(&http_response(
            401,
            json!({"code": 401, "message": "Invalid API key", "errorCode": "UNAUTHENTICATED"}),
        ))
        .expect_err("401");
        assert_eq!(error.status, 401);
        assert_eq!(error.code, "UNAUTHENTICATED");

        let error = simple_response(&host_api::HttpResponse {
            status: 200,
            headers: vec![],
            body: b"not json".to_vec(),
        })
        .expect_err("bad json");
        assert_eq!(error.status, 502);
    }

    #[test]
    fn pending_outcome_returns_run_id_and_status_without_usd() {
        let pending = pending_outcome(json!({"runId": "01MAJC", "status": "RUNNING"}));
        assert!(!pending.is_error);
        assert_eq!(pending.usd, None);
        let out = envelope(&pending);
        assert_eq!(out["is_error"], false);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());
        let text: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().expect("text")).expect("JSON");
        assert_eq!(text["runId"], "01MAJC");
        assert_eq!(text["status"], "RUNNING");
    }

    #[test]
    fn outcome_envelope_reports_calls_and_optional_usd() {
        let outcome = Outcome {
            content: vec![json!({"type": "text", "text": "{}"})],
            is_error: false,
            usd: Some(0.0125),
        };
        let out = envelope(&outcome);
        assert_eq!(out["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(out["content"][0]["type"], "text");
        assert_eq!(out["is_error"], false);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert_eq!(out["usage"]["measures"]["usd"], 0.0125);

        let read = Outcome {
            content: vec![json!({"type": "text", "text": "{}"})],
            is_error: false,
            usd: None,
        };
        let out = envelope(&read);
        assert_eq!(out["usage"]["measures"]["calls"], 1);
        assert!(out["usage"]["measures"].get("usd").is_none());

        let negative = Outcome {
            content: vec![],
            is_error: true,
            usd: Some(-1.0),
        };
        let out = envelope(&negative);
        assert_eq!(out["is_error"], true);
        assert!(out["usage"]["measures"].get("usd").is_none());
    }

    #[test]
    fn opaque_call_parses_arguments_and_rejects_unknown_entries() {
        let (parsed, entry) = opaque_call(&invocation(
            Some("monid_inspect"),
            br#"{"schema":"atomic-router.opaque.request/v1","arguments":{"provider":"p","endpoint":"/e"}}"#,
        ))
        .expect("parses");
        assert_eq!(entry, "monid_inspect");
        assert_eq!(parsed["provider"], "p");
        assert_eq!(parsed["endpoint"], "/e");

        let (parsed, entry) = opaque_call(&invocation(
            Some("monid_balance"),
            br#"{"schema":"atomic-router.opaque.request/v1","arguments":null}"#,
        ))
        .expect("null args");
        assert_eq!(entry, "monid_balance");
        assert!(parsed.is_empty());

        assert_eq!(
            opaque_call(&invocation(
                Some("nope"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":{}}"#
            ))
            .expect_err("unknown")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                Some("monid_run"),
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":[]}"#
            ))
            .expect_err("bad args")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                None,
                br#"{"schema":"atomic-router.opaque.request/v1","arguments":{}}"#
            ))
            .expect_err("no entry")
            .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(
                Some("monid_run"),
                br#"{"schema":"wrong","arguments":{}}"#
            ))
            .expect_err("bad schema")
            .code,
            "invalid_request"
        );
    }

    #[test]
    fn backoff_and_poll_budget_constants() {
        assert_eq!(next_delay(1000, 2000), 1500);
        assert_eq!(next_delay(1500, 2000), 2000);
        assert_eq!(next_delay(2000, 2000), 2000);
        assert_eq!(TOOL_POLL_BUDGET_MS, 55_000);
        assert_eq!(
            run_poll_url("https://api.monid.ai/", "a/b"),
            "https://api.monid.ai/v1/runs/a%2Fb"
        );
    }
}
