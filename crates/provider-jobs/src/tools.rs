//! The seven opaque `tool` entries of the Jobs API (D128).
//!
//! `jobs_interview`, `jobs_resume`, `jobs_match`, `jobs_salary` (estimate path) and
//! `jobs_cover` make one OpenRouter chat call each; `jobs_search` and `jobs_salary`
//! (Monid path) run Monid endpoints (`litescrape /indeed/search`, `litescrape
//! /linkedin/jobs`, `indeed /get_salary_info`); `jobs_submit` is pure package assembly
//! (Monid has no application-submit endpoint → `submitted: false` + `next_step`).

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Map, Value, json};

use crate::llm::{self, ChatResult};
use crate::monid::{self, RunState};
use crate::{
    CallResult, Invocation, OPAQUE_REQUEST_SCHEMA, OPAQUE_RESPONSE_SCHEMA, ProviderError, Runtime,
    http_fetch, json_bytes, provider_error, truncate,
};

pub(super) const ENTRY_NAMES: &[&str] = &[
    "jobs_interview",
    "jobs_resume",
    "jobs_search",
    "jobs_match",
    "jobs_salary",
    "jobs_cover",
    "jobs_submit",
];

const MAX_MATCH_JOBS: usize = 30;
const MAX_SEARCH_LIMIT: i64 = 50;
const MAX_JOB_DESCRIPTION_CHARS: usize = 400;
const MAX_JOB_FIELD_CHARS: usize = 600;
const MIN_SALARY_MONID_COST_USD: f64 = 0.02;
const SYSTEM_JSON: &str =
    "You are a precise job-search assistant. Reply with one JSON object and nothing else.";
const SUBMIT_REASON: &str = "No automated job-application submission channel is available: Monid's job endpoints return postings and salary data only (no apply/submit endpoint), so the package was assembled for you to send.";

// ---------------------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------------------

const INTERVIEW_INPUT: &str = r###"{"type":"object","properties":{"answers":{"oneOf":[{"type":"string"},{"type":"object"}],"description":"The user's answers to the previous next_questions (free text, or an object keyed by question)."},"profile":{"type":"object","description":"The current profile object (pass the profile returned by the previous call)."},"focus":{"type":"string","maxLength":500,"description":"Optional focus for the next questions, e.g. 'preferences' or 'experience'."}},"additionalProperties":true}"###;

const INTERVIEW_OUTPUT: &str = r###"{"type":"object","properties":{"done":{"type":"boolean"},"next_questions":{"type":"array","items":{"type":"string"}},"profile_update":{"type":"object","description":"Partial profile merged into the previous profile."},"profile":{"type":"object","description":"Merged profile to pass into the next step.","properties":{"contact":{"type":"object","properties":{"name":{"type":"string"},"email":{"type":"string"},"phone":{"type":"string"},"location":{"type":"string"},"links":{"type":"array","items":{"type":"string"}}}},"summary":{"type":"string"},"experience":{"type":"array","items":{"type":"object"}},"education":{"type":"array","items":{"type":"object"}},"skills":{"type":"array","items":{"type":"string"}},"preferences":{"type":"object","properties":{"title":{"type":"string"},"locations":{"type":"array","items":{"type":"string"}},"remote":{"type":"string"},"seniority":{"type":"string"},"salary_min":{"type":"number"},"currency":{"type":"string"},"industries":{"type":"array","items":{"type":"string"}}}}}},"model":{"type":"string"},"cost_usd":{"type":["number","null"]}},"required":["done","next_questions","profile_update","profile"],"additionalProperties":true}"###;

const RESUME_INPUT: &str = r###"{"type":"object","properties":{"profile":{"type":"object","description":"Candidate profile from jobs_interview."},"job":{"type":"object","description":"Optional target job (from jobs_search) to tailor the resume to."},"instructions":{"type":"string","maxLength":2000,"description":"Optional extra instructions from the user."}},"required":["profile"],"additionalProperties":true}"###;

const RESUME_OUTPUT: &str = r###"{"type":"object","properties":{"markdown":{"type":"string","description":"Truthful markdown resume."},"missing":{"type":"array","items":{"type":"string"},"description":"Profile facts that were missing and flagged [MISSING: ...]."},"tailored":{"type":"boolean"},"job":{"type":["string","null"]},"model":{"type":"string"},"cost_usd":{"type":["number","null"]}},"required":["markdown","missing","tailored"],"additionalProperties":true}"###;

const SEARCH_INPUT: &str = r###"{"type":"object","anyOf":[{"required":["title"]},{"required":["keywords"]}],"properties":{"title":{"type":"string","maxLength":300,"description":"Job title or role (e.g. 'software engineer')."},"keywords":{"type":"string","maxLength":500,"description":"Extra keywords (skills, company); appended to title for the query."},"location":{"type":"string","maxLength":300,"description":"City, region, country, or 'Remote'."},"remote":{"type":"boolean","description":"Only remote roles."},"limit":{"type":"integer","minimum":1,"maximum":50,"default":10,"description":"Max normalized jobs returned (indeed supports up to 50; linkedin returns 10 per page)."},"source":{"type":"string","enum":["indeed","linkedin"],"default":"indeed","description":"Monid litescrape endpoint: indeed (/indeed/search, fast, supports limit) or linkedin (/linkedin/jobs, supports remote filter, 10/page). Both $0.00015/call."},"country":{"type":"string","pattern":"^[A-Za-z]{2}$","description":"Two-letter Indeed market for source indeed (US, DE, GB, ...). Default US."}},"additionalProperties":true}"###;

const SEARCH_OUTPUT: &str = r###"{"type":"object","properties":{"source":{"type":"string","enum":["indeed","linkedin"]},"query":{"type":"string"},"location":{"type":["string","null"]},"remote":{"type":"boolean"},"jobs":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"title":{"type":"string"},"company":{"type":"string"},"location":{"type":["string","null"]},"remote":{"type":"boolean"},"url":{"type":["string","null"]},"apply_url":{"type":"string"},"source":{"type":"string"},"posted_at":{"type":"string"},"salary":{"type":"object"},"description":{"type":"string"}},"required":["id","title","company","source"],"additionalProperties":true}},"count":{"type":"integer"},"has_more":{"type":"boolean"},"run_id":{"type":"string"},"pending":{"type":"boolean"},"status":{"type":"string"},"cost_usd":{"type":["number","null"]},"note":{"type":"string"}},"required":["source","query","jobs","count"],"additionalProperties":true}"###;

const MATCH_INPUT: &str = r###"{"type":"object","properties":{"resume":{"oneOf":[{"type":"string"},{"type":"object"}],"description":"Resume markdown (or a resume object with a markdown field). One of resume or profile is required."},"profile":{"type":"object","description":"Candidate profile (from jobs_interview). One of resume or profile is required."},"jobs":{"type":"array","maxItems":30,"items":{"type":"object"},"description":"Jobs to score (e.g. the jobs array from jobs_search); at most 30 per call."},"limit":{"type":"integer","minimum":1,"maximum":30,"default":10,"description":"Max matches returned after sorting by score."}},"required":["jobs"],"additionalProperties":true}"###;

const MATCH_OUTPUT: &str = r###"{"type":"object","properties":{"matches":{"type":"array","items":{"type":"object","properties":{"id":{"type":"string"},"title":{"type":"string"},"company":{"type":"string"},"score":{"type":"number","minimum":0,"maximum":100},"reason":{"type":"string"},"job":{"type":"object"}},"required":["id","score","reason"],"additionalProperties":true}},"count":{"type":"integer"},"total_jobs":{"type":"integer"},"model":{"type":"string"},"cost_usd":{"type":["number","null"]}},"required":["matches","count"],"additionalProperties":true}"###;

const SALARY_INPUT: &str = r###"{"type":"object","properties":{"title":{"type":"string","minLength":1,"maxLength":200,"description":"Job title to price (e.g. 'software engineer')."},"location":{"type":"string","maxLength":200,"description":"Optional location (Indeed resolves locations in its own markets, mostly US; add a country/city for clarity)."},"source":{"type":"string","enum":["auto","monid","estimate"],"default":"auto","description":"auto: Monid indeed /get_salary_info ($0.02/call) when monid_max_cost_usd >= 0.02, else an LLM estimate marked estimate:true; monid: force Monid; estimate: force the LLM estimate."}},"required":["title"],"additionalProperties":true}"###;

const SALARY_OUTPUT: &str = r###"{"type":"object","properties":{"estimate":{"type":"boolean"},"source":{"type":"string","enum":["monid","llm"]},"title":{"type":"string"},"location":{"type":["string","null"]},"currency":{"type":["string","null"]},"range":{"type":["object","null"],"properties":{"min":{"type":"number"},"low":{"type":"number"},"median":{"type":"number"},"max":{"type":"number"},"high":{"type":"number"},"mean":{"type":"number"},"period":{"type":"string"},"data_points":{"type":"integer"},"currency":{"type":"string"}},"additionalProperties":true},"national":{"type":["object","null"]},"related_titles":{"type":"array","items":{"type":"object"}},"display_location":{"type":["string","null"]},"notes":{"type":"string"},"provider":{"type":"string"},"endpoint":{"type":"string"},"run_id":{"type":"string"},"pending":{"type":"boolean"},"status":{"type":"string"},"model":{"type":"string"},"cost_usd":{"type":["number","null"]}},"required":["estimate","source","title"],"additionalProperties":true}"###;

const COVER_INPUT: &str = r###"{"type":"object","properties":{"resume":{"oneOf":[{"type":"string"},{"type":"object"}],"description":"Resume markdown or resume object (markdown field)."},"job":{"type":"object","description":"Target job object (from jobs_search)."},"profile":{"type":"object","description":"Optional candidate profile for extra facts."},"instructions":{"type":"string","maxLength":1000,"description":"Optional extra instructions."}},"required":["resume","job"],"additionalProperties":true}"###;

const COVER_OUTPUT: &str = r###"{"type":"object","properties":{"cover_letter":{"type":"string"},"missing":{"type":"array","items":{"type":"string"}},"job":{"type":["string","null"]},"model":{"type":"string"},"cost_usd":{"type":["number","null"]}},"required":["cover_letter","missing"],"additionalProperties":true}"###;

const SUBMIT_INPUT: &str = r###"{"type":"object","properties":{"job":{"type":"object","description":"Target job (from jobs_search: title/company/url/apply_url/...)."},"resume":{"oneOf":[{"type":"string"},{"type":"object"}],"description":"Resume markdown or resume object with a markdown field."},"cover_letter":{"type":"string","description":"Optional cover letter to include."},"profile":{"type":"object","description":"Candidate profile (contact/preferences) used for fields and answers."}},"required":["job","resume"],"additionalProperties":true}"###;

const SUBMIT_OUTPUT: &str = r###"{"type":"object","properties":{"submitted":{"type":"boolean"},"attempted":{"type":"boolean"},"channel":{"type":["string","null"]},"status":{"type":"string"},"reason":{"type":"string"},"to":{"type":"object","properties":{"company":{"type":["string","null"]},"role":{"type":["string","null"]},"url":{"type":["string","null"]},"email":{"type":["string","null"]}}},"subject":{"type":"string"},"fields":{"type":"object"},"resume":{"type":"string"},"cover_letter":{"type":["string","null"]},"answers":{"type":"object"},"next_step":{"type":"string"},"job":{"type":"object"}},"required":["submitted","attempted","next_step","to","subject","fields","resume","answers"],"additionalProperties":true}"###;

struct EntrySpec {
    name: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    input_schema: &'static str,
    output_schema: &'static str,
}

const ENTRY_SPECS: &[EntrySpec] = &[
    EntrySpec {
        name: "jobs_interview",
        description: "Interview the user step by step to build a job profile (one cheap OpenRouter LLM call). Pass the user's answers and the current profile; returns 2-4 next_questions, a profile_update and the merged profile. Repeat until done=true. Never invents facts. Actual cost is reported in measures.usd.",
        tags: &["jobs", "interview", "profile", "tools"],
        input_schema: INTERVIEW_INPUT,
        output_schema: INTERVIEW_OUTPUT,
    },
    EntrySpec {
        name: "jobs_resume",
        description: "Write a truthful markdown resume from the profile with one cheap OpenRouter LLM call; tailors it to job when given and flags missing facts in missing[]. Returns {markdown, missing, tailored}. Actual cost is reported in measures.usd.",
        tags: &["jobs", "resume", "tools"],
        input_schema: RESUME_INPUT,
        output_schema: RESUME_OUTPUT,
    },
    EntrySpec {
        name: "jobs_search",
        description: "Search open jobs through Monid's litescrape endpoints (indeed /indeed/search or linkedin /linkedin/jobs, $0.00015/call, capped by monid_max_cost_usd). Returns normalized jobs [{id, title, company, location, remote, url, source, ...}]. Actual cost is reported in measures.usd.",
        tags: &["jobs", "search", "monid", "tools"],
        input_schema: SEARCH_INPUT,
        output_schema: SEARCH_OUTPUT,
    },
    EntrySpec {
        name: "jobs_match",
        description: "Rank and score jobs against a resume/profile (one cheap OpenRouter LLM call): each job gets a fit score 0-100 and a one-line reason, sorted best first and limited to limit. Returns {matches, count, total_jobs}. Actual cost is reported in measures.usd.",
        tags: &["jobs", "match", "ranking", "tools"],
        input_schema: MATCH_INPUT,
        output_schema: MATCH_OUTPUT,
    },
    EntrySpec {
        name: "jobs_salary",
        description: "Salary data for a title/location: Monid indeed /get_salary_info ($0.02/call) by default; falls back to an LLM estimate marked estimate:true with a range when source=estimate or the cap is below $0.02. Say the $0.02 price before calling. Actual cost is reported in measures.usd.",
        tags: &["jobs", "salary", "tools"],
        input_schema: SALARY_INPUT,
        output_schema: SALARY_OUTPUT,
    },
    EntrySpec {
        name: "jobs_cover",
        description: "Write a short tailored cover letter for a job from the resume/profile (one cheap OpenRouter LLM call). Truthful only; flags missing facts in missing[]. Returns {cover_letter, missing}. Actual cost is reported in measures.usd.",
        tags: &["jobs", "cover", "tools"],
        input_schema: COVER_INPUT,
        output_schema: COVER_OUTPUT,
    },
    EntrySpec {
        name: "jobs_submit",
        description: "Assemble the application package {to, subject, fields, resume, cover_letter, answers} for a job. No automatic submission channel exists (Monid has no apply endpoint): returns submitted:false plus a precise next_step to execute. Free (no upstream call).",
        tags: &["jobs", "submit", "application", "tools"],
        input_schema: SUBMIT_INPUT,
        output_schema: SUBMIT_OUTPUT,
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
                output_schema: Some(spec.output_schema.to_string()),
                tags: spec.tags.iter().map(|tag| (*tag).to_string()).collect(),
                // Actual cost is reported as `measures.usd`; a zero `calls` rule gives a
                // finite `sort_price` of 0 for tool entries (aimlapi pattern, D121/D128).
                price: price_rules(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]),
            },
        })
        .collect()
}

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

// ---------------------------------------------------------------------------------------
// Opaque envelope and argument helpers
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct Outcome {
    content: Vec<Value>,
    is_error: bool,
    usd: Option<f64>,
}

impl Outcome {
    fn ok(value: Value, usd: Option<f64>) -> Self {
        Outcome {
            content: vec![text_block(&value)],
            is_error: false,
            usd: usd.filter(|usd| usd.is_finite() && *usd >= 0.0),
        }
    }

    /// A billed but failed tool result: `is_error: true` with the provider-error JSON and
    /// the call's `measures.usd` so the cost is still recorded.
    fn error(error: ProviderError, usd: Option<f64>) -> Self {
        let value = json!({
            "status": error.status,
            "code": error.code,
            "message": error.message,
        });
        Outcome {
            content: vec![text_block(&value)],
            is_error: true,
            usd: usd.filter(|usd| usd.is_finite() && *usd >= 0.0),
        }
    }
}

fn text_block(value: &Value) -> Value {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    json!({"type": "text", "text": text})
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
    json_bytes(&out)
}

fn opaque_call(call: &Invocation) -> Result<(Map<String, Value>, String), ProviderError> {
    let request = crate::parse_envelope(&call.payload, OPAQUE_REQUEST_SCHEMA, "opaque")?;
    let args = match request.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(object)) => object.clone(),
        Some(_) => {
            return Err(invalid_request(
                "opaque payload arguments must be a JSON object",
            ));
        }
    };
    let entry = call
        .entry
        .as_deref()
        .filter(|entry| !entry.is_empty())
        .ok_or_else(|| invalid_request("opaque invocation has no entry"))?;
    if !ENTRY_NAMES.contains(&entry) {
        return Err(invalid_request(format!("unknown opaque entry `{entry}`")));
    }
    Ok((args, entry.to_string()))
}

fn invalid_request(message: impl Into<String>) -> ProviderError {
    provider_error(400, "invalid_request", message)
}

fn required_string(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<String, ProviderError> {
    match args.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Some(Value::String(_)) => Err(invalid_request(format!(
            "{entry} `{key}` must not be empty"
        ))),
        Some(_) => Err(invalid_request(format!("{entry} `{key}` must be a string"))),
        None => Err(invalid_request(format!("{entry} `{key}` is required"))),
    }
}

fn optional_string(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<String>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(invalid_request(format!("{entry} `{key}` must be a string"))),
    }
}

fn optional_object<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<Option<&'a Map<String, Value>>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(object)) => Ok(Some(object)),
        Some(_) => Err(invalid_request(format!(
            "{entry} `{key}` must be an object"
        ))),
    }
}

fn required_object<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<&'a Map<String, Value>, ProviderError> {
    match args.get(key) {
        Some(Value::Object(object)) => Ok(object),
        Some(_) => Err(invalid_request(format!(
            "{entry} `{key}` must be an object"
        ))),
        None => Err(invalid_request(format!("{entry} `{key}` is required"))),
    }
}

fn optional_integer(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
    min: i64,
    max: i64,
) -> Result<Option<i64>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => {
            let value = number
                .as_i64()
                .or_else(|| {
                    number
                        .as_f64()
                        .filter(|f| f.fract() == 0.0)
                        .map(|f| f as i64)
                })
                .ok_or_else(|| invalid_request(format!("{entry} `{key}` must be an integer")))?;
            if value < min || value > max {
                return Err(invalid_request(format!(
                    "{entry} `{key}` must be between {min} and {max}"
                )));
            }
            Ok(Some(value))
        }
        Some(_) => Err(invalid_request(format!(
            "{entry} `{key}` must be an integer"
        ))),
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
        Some(_) => Err(invalid_request(format!(
            "{entry} `{key}` must be a boolean"
        ))),
    }
}

fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn field_string(object: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(found) = object.get(*key).and_then(scalar_string) {
            return Some(found);
        }
    }
    None
}

fn value_field_string(value: &Value, keys: &[&str]) -> Option<String> {
    value
        .as_object()
        .and_then(|object| field_string(object, keys))
}

/// Resume text from either a markdown string or a `jobs_resume` result object.
fn resume_text(value: &Value, entry: &str, key: &str) -> Result<String, ProviderError> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Value::String(_) => Err(invalid_request(format!(
            "{entry} `{key}` must not be empty"
        ))),
        Value::Object(object) => {
            for field in ["markdown", "resume_markdown", "resume"] {
                if let Some(text) = object.get(field).and_then(Value::as_str) {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        return Ok(trimmed.to_string());
                    }
                }
            }
            Err(invalid_request(format!(
                "{entry} `{key}` object has no non-empty `markdown` string"
            )))
        }
        _ => Err(invalid_request(format!(
            "{entry} `{key}` must be a string or an object with `markdown`"
        ))),
    }
}

// ---------------------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------------------

pub(super) async fn opaque(call: &Invocation, rt: &Runtime) -> Result<CallResult, ProviderError> {
    let (args, entry) = opaque_call(call)?;
    let outcome = match entry.as_str() {
        "jobs_interview" => jobs_interview(&args, rt).await?,
        "jobs_resume" => jobs_resume(&args, rt).await?,
        "jobs_search" => jobs_search(&args, rt).await?,
        "jobs_match" => jobs_match(&args, rt).await?,
        "jobs_salary" => jobs_salary(&args, rt).await?,
        "jobs_cover" => jobs_cover(&args, rt).await?,
        "jobs_submit" => jobs_submit(&args)?,
        other => {
            return Err(invalid_request(format!("unknown opaque entry `{other}`")));
        }
    };
    Ok(CallResult::Complete(opaque_bytes(&outcome)?))
}

// ---------------------------------------------------------------------------------------
// LLM plumbing
// ---------------------------------------------------------------------------------------

async fn llm_call(
    rt: &Runtime,
    system: &str,
    user: &str,
    json_mode: bool,
) -> Result<ChatResult, ProviderError> {
    let api_key = rt.require_openrouter_key()?;
    let body = llm::chat_body(&rt.model, rt.llm_max_tokens, system, user, json_mode);
    let request = llm::chat_http_request(&rt.llm_base_url, api_key, &body)?;
    let response = http_fetch(request)?;
    let chat = llm::parse_chat_response(response.status, &response.body)?;
    if chat.content.trim().is_empty() {
        let finish = chat.finish_reason.as_deref().unwrap_or("unknown");
        return Err(provider_error(
            502,
            "llm_bad_output",
            format!("OpenRouter returned no content (finish_reason: {finish})"),
        ));
    }
    Ok(chat)
}

async fn sleep_ms(ms: u64) {
    atomic_router_provider_sdk::wasi::clocks::monotonic_clock::wait_for(
        ms.saturating_mul(1_000_000),
    )
    .await;
}

/// One Monid run outcome: terminal (or last pending) run JSON, its USD cost when known, and
/// a terminal-run failure (FAILED/TIMED_OUT/STOPPED or a non-2xx provider status) that is
/// reported as an `is_error` result carrying the cost.
struct MonidRun {
    run: Value,
    cost: Option<f64>,
    failure: Option<ProviderError>,
}

/// Runs one Monid `/v1/run` (POST), polling a 202/pending run until terminal within
/// `POLL_BUDGET_MS` counted from before the POST. Returns the terminal (or last pending)
/// run, its USD cost when known, and any terminal-run failure.
async fn execute_monid_run(
    rt: &Runtime,
    api_key: &str,
    body: &Value,
) -> Result<MonidRun, ProviderError> {
    let request = monid::run_request(&rt.monid_base_url, api_key, body)?;
    let started = host_api::now_ms();
    let response = http_fetch(request)?;
    let mut run = monid::parse_run_response(response.status, &response.body)?;
    let mut delay = monid::POLL_START_MS;
    loop {
        match monid::run_state(&run)? {
            RunState::Blocked => return Err(monid::blocked_error(&run)),
            RunState::Terminal => {
                let cost = monid::run_cost_usd(&run);
                let failure = monid::run_failure(&run);
                return Ok(MonidRun { run, cost, failure });
            }
            RunState::Pending => {
                let elapsed = host_api::now_ms().saturating_sub(started);
                if elapsed >= monid::POLL_BUDGET_MS {
                    return Ok(MonidRun {
                        run,
                        cost: None,
                        failure: None,
                    });
                }
                let remaining = monid::POLL_BUDGET_MS.saturating_sub(elapsed);
                sleep_ms(delay.min(remaining)).await;
                let run_id = run
                    .get("runId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| provider_error(502, "upstream_error", "Monid run has no runId"))?
                    .to_string();
                let request = monid::run_get_request(&rt.monid_base_url, api_key, &run_id);
                let response = http_fetch(request)?;
                run = monid::parse_poll_response(response.status, &response.body)?;
                delay = monid::next_delay(delay, monid::POLL_MAX_MS);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// jobs_interview
// ---------------------------------------------------------------------------------------

async fn jobs_interview(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let profile = match args.get("profile") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(object)) => Value::Object(object.clone()),
        Some(_) => {
            return Err(invalid_request(
                "jobs_interview `profile` must be an object",
            ));
        }
    };
    let answers = match args.get("answers") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(value @ (Value::String(_) | Value::Object(_))) => Some(value.clone()),
        Some(_) => {
            return Err(invalid_request(
                "jobs_interview `answers` must be a string or an object",
            ));
        }
    };
    let focus = optional_string(args, "focus", "jobs_interview")?;
    let prompt = interview_prompt(&profile, answers.as_ref(), focus.as_deref());
    let chat = llm_call(rt, SYSTEM_JSON, &prompt, true).await?;
    let cost = chat.usage.cost();
    let model = chat.model.as_deref().unwrap_or(&rt.model);
    Ok(
        match llm::parse_json_output(&chat.content)
            .and_then(|llm| interview_result(&llm, &profile, model, cost))
        {
            Ok(result) => Outcome::ok(result, cost),
            Err(error) => Outcome::error(error, cost),
        },
    )
}

fn interview_prompt(profile: &Value, answers: Option<&Value>, focus: Option<&str>) -> String {
    let profile_text = serde_json::to_string_pretty(profile).unwrap_or_else(|_| "{}".to_string());
    let answers_text = match answers {
        Some(Value::String(text)) => text.clone(),
        Some(value) => serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string()),
        None => "(none yet — this is the first interview step)".to_string(),
    };
    let focus = focus.unwrap_or("none");
    format!(
        "Current profile (JSON):\n{profile_text}\n\nUser's latest answers:\n{answers_text}\n\nFocus: {focus}\n\nReturn one JSON object with keys:\n- \"done\": true when the profile has contact details, a summary, at least one experience or education entry, skills, and a target role with locations; otherwise false.\n- \"next_questions\": 2-4 short, concrete questions for the user ([] when done). Ask only what is still missing.\n- \"profile_update\": partial profile containing ONLY facts the answers establish: contact{{name,email,phone,location,links[]}}, summary, experience[{{company,title,start,end,highlights[]}}], education[{{school,degree,field,start,end,details}}], skills[], preferences{{title,locations[],remote,seniority,salary_min,currency,industries[]}}. For any array you change, return the complete updated array.\nRules: never invent or guess facts; keep strings short; ask the most important gaps first."
    )
}

fn interview_result(
    llm_value: &Value,
    profile: &Value,
    model: &str,
    cost: Option<f64>,
) -> Result<Value, ProviderError> {
    let Some(object) = llm_value.as_object() else {
        return Err(provider_error(
            502,
            "llm_bad_output",
            "jobs_interview LLM answer must be a JSON object",
        ));
    };
    let profile_update = match object.get("profile_update") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(update)) => update.clone(),
        Some(_) => {
            return Err(provider_error(
                502,
                "llm_bad_output",
                "jobs_interview `profile_update` must be an object",
            ));
        }
    };
    let mut next_questions: Vec<String> = Vec::new();
    match object.get("next_questions") {
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(text) = item.as_str().map(str::trim).filter(|text| !text.is_empty()) {
                    next_questions.push(text.to_string());
                }
            }
        }
        Some(Value::String(text)) => {
            let text = text.trim();
            if !text.is_empty() {
                next_questions.push(text.to_string());
            }
        }
        _ => {}
    }
    if next_questions.is_empty()
        && let Some(text) = object
            .get("next_question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    {
        next_questions.push(text.to_string());
    }
    let done =
        next_questions.is_empty() || object.get("done").and_then(Value::as_bool).unwrap_or(false);
    let merged = merge_profile(profile, &Value::Object(profile_update.clone()));
    Ok(json!({
        "done": done,
        "next_questions": next_questions,
        "profile_update": Value::Object(profile_update),
        "profile": merged,
        "model": model,
        "cost_usd": cost,
    }))
}

fn merge_profile(base: &Value, update: &Value) -> Value {
    let mut merged = match base {
        Value::Object(object) => object.clone(),
        _ => Map::new(),
    };
    if let Some(update) = update.as_object() {
        merge_into(&mut merged, update);
    }
    Value::Object(merged)
}

fn merge_into(base: &mut Map<String, Value>, update: &Map<String, Value>) {
    for (key, value) in update {
        if value.is_null() {
            continue;
        }
        if let Value::Array(items) = value
            && items.is_empty()
        {
            // Never wipe an existing list with an empty update.
            continue;
        }
        match (base.get_mut(key), value) {
            (Some(Value::Object(base_object)), Value::Object(update_object)) => {
                merge_into(base_object, update_object);
            }
            (Some(existing), other) => *existing = other.clone(),
            (None, other) => {
                base.insert(key.clone(), other.clone());
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// jobs_resume / jobs_cover
// ---------------------------------------------------------------------------------------

async fn jobs_resume(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let profile = required_object(args, "profile", "jobs_resume")?;
    let job = optional_object(args, "job", "jobs_resume")?;
    let instructions = optional_string(args, "instructions", "jobs_resume")?;
    let prompt = resume_prompt(profile, job, instructions.as_deref());
    let chat = llm_call(rt, SYSTEM_JSON, &prompt, true).await?;
    let cost = chat.usage.cost();
    let model = chat.model.as_deref().unwrap_or(&rt.model);
    Ok(
        match markdown_payload(&chat.content, &["markdown", "resume_markdown"]) {
            Ok((markdown, missing)) => Outcome::ok(
                json!({
                    "markdown": markdown,
                    "missing": missing,
                    "tailored": job.is_some(),
                    "job": job.map(job_label),
                    "model": model,
                    "cost_usd": cost,
                }),
                cost,
            ),
            Err(error) => Outcome::error(error, cost),
        },
    )
}

fn resume_prompt(
    profile: &Map<String, Value>,
    job: Option<&Map<String, Value>>,
    instructions: Option<&str>,
) -> String {
    let profile_text = serde_json::to_string_pretty(&Value::Object(profile.clone()))
        .unwrap_or_else(|_| "{}".to_string());
    let job_text = job
        .map(|job| {
            serde_json::to_string_pretty(&Value::Object(compact_job(job)))
                .unwrap_or_else(|_| "{}".to_string())
        })
        .unwrap_or_else(|| "none".to_string());
    let instructions = instructions.unwrap_or("none");
    format!(
        "Profile (JSON):\n{profile_text}\n\nTarget job:\n{job_text}\n\nExtra instructions: {instructions}\n\nWrite a truthful one-page markdown resume for this candidate.\nRules:\n- Use ONLY facts from the profile. Never invent employers, titles, dates, numbers, degrees, skills or achievements.\n- If something a resume needs is missing (email, dates, education...), write [MISSING: field] where it belongs and list it in \"missing\".\n- Tailor the summary and ordering to the target job when given: emphasise matching experience and use its keywords only where the profile supports them.\n- Plain markdown, no code fence.\nReturn JSON: {{\"markdown\":\"# ...\",\"missing\":[\"...\"]}}"
    )
}

async fn jobs_cover(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let resume_value = args
        .get("resume")
        .filter(|value| !value.is_null())
        .ok_or_else(|| invalid_request("jobs_cover `resume` is required"))?;
    let resume = resume_text(resume_value, "jobs_cover", "resume")?;
    let job = required_object(args, "job", "jobs_cover")?;
    let profile = optional_object(args, "profile", "jobs_cover")?;
    let instructions = optional_string(args, "instructions", "jobs_cover")?;
    let prompt = cover_prompt(&resume, job, profile, instructions.as_deref());
    let chat = llm_call(rt, SYSTEM_JSON, &prompt, true).await?;
    let cost = chat.usage.cost();
    let model = chat.model.as_deref().unwrap_or(&rt.model);
    Ok(
        match markdown_payload(&chat.content, &["cover_letter", "cover", "letter"]) {
            Ok((cover_letter, missing)) => Outcome::ok(
                json!({
                    "cover_letter": cover_letter,
                    "missing": missing,
                    "job": job_label(job),
                    "model": model,
                    "cost_usd": cost,
                }),
                cost,
            ),
            Err(error) => Outcome::error(error, cost),
        },
    )
}

fn cover_prompt(
    resume: &str,
    job: &Map<String, Value>,
    profile: Option<&Map<String, Value>>,
    instructions: Option<&str>,
) -> String {
    let resume = truncate(resume, 20_000);
    let job_text = serde_json::to_string_pretty(&Value::Object(compact_job(job)))
        .unwrap_or_else(|_| "{}".to_string());
    let profile_text = profile
        .map(|profile| {
            serde_json::to_string_pretty(&Value::Object(profile.clone()))
                .unwrap_or_else(|_| "none".to_string())
        })
        .unwrap_or_else(|| "none".to_string());
    let instructions = instructions.unwrap_or("none");
    format!(
        "Candidate resume:\n{resume}\n\nCandidate profile (JSON):\n{profile_text}\n\nTarget job (JSON):\n{job_text}\n\nExtra instructions: {instructions}\n\nWrite a short (150-250 words) tailored cover letter in the first person.\nRules:\n- Use ONLY facts in the resume/profile. Never invent experience, skills, companies, numbers or dates.\n- Mention the company, the role and 2-3 concrete overlaps with the job.\n- If a key detail is missing, write [MISSING: ...] or list it in \"missing\" instead of inventing.\n- Plain text, no code fence. Sign off with the candidate's name if the profile has it.\nReturn JSON: {{\"cover_letter\":\"...\",\"missing\":[\"...\"]}}"
    )
}

/// Parses an LLM markdown answer that should be `{<key>: string, missing?: [string]}`; falls
/// back to raw/fenced markdown when the model ignored the JSON instruction.
fn markdown_payload(content: &str, keys: &[&str]) -> Result<(String, Vec<String>), ProviderError> {
    if let Ok(Value::Object(object)) = llm::parse_json_output(content) {
        if let Some(text) = keys.iter().find_map(|key| {
            object
                .get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        }) {
            let missing = object
                .get("missing")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            item.as_str()
                                .map(str::trim)
                                .filter(|text| !text.is_empty())
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            return Ok((text.to_string(), missing));
        }
        if let Some(salvaged) = keys
            .iter()
            .find_map(|key| salvage_json_string(content, key))
        {
            return Ok((salvaged, Vec::new()));
        }
        let trimmed = content.trim();
        if trimmed.starts_with('{') || trimmed.contains("```") {
            return Err(provider_error(
                502,
                "llm_bad_output",
                format!(
                    "LLM JSON has no non-empty `{}` string",
                    keys.first().copied().unwrap_or("text")
                ),
            ));
        }
    }
    if let Some(salvaged) = keys
        .iter()
        .find_map(|key| salvage_json_string(content, key))
    {
        return Ok((salvaged, Vec::new()));
    }
    Ok((llm::strip_markdown_fence(content), Vec::new()))
}

/// Recovers a (possibly max-token-truncated) JSON string value from `"key":"..."`.
fn salvage_json_string(content: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = content.find(&needle)?;
    let after_key = &content[start + needle.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some('u') => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other),
                None => break,
            },
            '"' => break,
            other => out.push(other),
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

// ---------------------------------------------------------------------------------------
// jobs_search
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct SearchPlan {
    source: String,
    query: String,
    query_params: Value,
    limit: usize,
    remote: bool,
    location: Option<String>,
}

fn search_plan(args: &Map<String, Value>) -> Result<SearchPlan, ProviderError> {
    let title = optional_string(args, "title", "jobs_search")?;
    let keywords = optional_string(args, "keywords", "jobs_search")?;
    let parts: Vec<&str> = [title.as_deref(), keywords.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        return Err(invalid_request("jobs_search needs a `title` or `keywords`"));
    }
    let query = parts.join(" ");
    let location = optional_string(args, "location", "jobs_search")?;
    let remote = optional_bool(args, "remote", "jobs_search")?.unwrap_or(false);
    let source =
        optional_string(args, "source", "jobs_search")?.unwrap_or_else(|| "indeed".to_string());
    if source != "indeed" && source != "linkedin" {
        return Err(invalid_request(
            "jobs_search `source` must be \"indeed\" or \"linkedin\"",
        ));
    }
    let limit =
        optional_integer(args, "limit", "jobs_search", 1, MAX_SEARCH_LIMIT)?.unwrap_or(10) as usize;
    let mut params = Map::new();
    params.insert("q".to_string(), json!(query));
    if let Some(location) = &location {
        params.insert("location".to_string(), json!(location));
    }
    if source == "indeed" {
        params.insert("limit".to_string(), json!(limit));
        if remote {
            params.insert("workplace".to_string(), json!("remote"));
        }
        if let Some(country) = optional_string(args, "country", "jobs_search")? {
            let country = country.to_ascii_uppercase();
            if country.len() != 2 || !country.chars().all(|c| c.is_ascii_alphabetic()) {
                return Err(invalid_request(
                    "jobs_search `country` must be a two-letter market code (e.g. US, DE)",
                ));
            }
            params.insert("country".to_string(), json!(country));
        }
    } else {
        params.insert("page".to_string(), json!(1));
        if remote {
            params.insert("remote".to_string(), json!("remote"));
        }
    }
    Ok(SearchPlan {
        source,
        query,
        query_params: Value::Object(params),
        limit,
        remote,
        location,
    })
}

async fn jobs_search(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let plan = search_plan(args)?;
    let api_key = rt.require_monid_key()?;
    let (provider, endpoint) = match plan.source.as_str() {
        "linkedin" => ("litescrape", "/linkedin/jobs"),
        _ => ("litescrape", "/indeed/search"),
    };
    let body = monid::run_body(
        provider,
        endpoint,
        plan.query_params.clone(),
        rt.monid_max_cost_usd,
    );
    let monid_run = execute_monid_run(rt, api_key, &body).await?;
    let cost = monid_run.cost;
    if let Some(failure) = monid_run.failure {
        return Ok(Outcome::error(failure, cost));
    }
    let run = monid_run.run;
    let state = monid::run_state(&run)?;
    let run_id = run
        .get("runId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if state == RunState::Pending {
        let value = json!({
            "source": plan.source,
            "query": plan.query,
            "location": plan.location,
            "remote": plan.remote,
            "jobs": [],
            "count": 0,
            "has_more": false,
            "run_id": run_id,
            "pending": true,
            "status": run.get("status").cloned().unwrap_or(Value::Null),
            "cost_usd": Value::Null,
            "note": "Monid run is still pending after the poll budget; retry jobs_search (or call monid_run_get with run_id if the monid plugin is installed).",
        });
        return Ok(Outcome::ok(value, None));
    }
    let output = run.get("output").cloned().unwrap_or(Value::Null);
    let (jobs, has_more) = normalize_jobs(&plan.source, &output, plan.remote, plan.limit);
    let count = jobs.len();
    let value = json!({
        "source": plan.source,
        "query": plan.query,
        "location": plan.location,
        "remote": plan.remote,
        "jobs": jobs,
        "count": count,
        "has_more": has_more,
        "run_id": run_id,
        "cost_usd": cost,
    });
    Ok(Outcome::ok(value, cost))
}

fn infer_remote(job: &Map<String, Value>, location: Option<&str>) -> bool {
    if job.get("remote").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    if let Some(workplace) = job.get("workplace_type").and_then(Value::as_str)
        && workplace.eq_ignore_ascii_case("remote")
    {
        return true;
    }
    location
        .map(|location| location.to_ascii_lowercase().contains("remote"))
        .unwrap_or(false)
}

fn normalize_jobs(
    source: &str,
    output: &Value,
    request_remote: bool,
    limit: usize,
) -> (Vec<Value>, bool) {
    let array_from = |keys: &[&str]| -> Vec<Value> {
        for key in keys {
            if let Some(items) = output.get(*key).and_then(Value::as_array) {
                return items.clone();
            }
        }
        Vec::new()
    };
    let items = if source == "linkedin" {
        let primary = array_from(&["jobs"]);
        if primary.is_empty() {
            array_from(&["jobs_results"])
        } else {
            primary
        }
    } else {
        let primary = array_from(&["jobs_results"]);
        if primary.is_empty() {
            array_from(&["jobs"])
        } else {
            primary
        }
    };
    let has_more = output
        .pointer("/pagination/has_more")
        .and_then(Value::as_bool)
        .or_else(|| {
            output
                .pointer("/pagination/next_page_token")
                .and_then(Value::as_str)
                .map(|token| !token.is_empty())
        })
        .or_else(|| {
            output
                .pointer("/litescrape_pagination/next_page_token")
                .and_then(Value::as_str)
                .map(|token| !token.is_empty())
        })
        .unwrap_or(false);
    let mut jobs = Vec::new();
    for item in &items {
        let Some(job) = item.as_object() else {
            continue;
        };
        let id = field_string(job, &["job_id", "id"]).unwrap_or_default();
        let title = field_string(job, &["title", "position"]).unwrap_or_default();
        let company = field_string(job, &["company", "company_name"]).unwrap_or_default();
        let location = field_string(job, &["location"]);
        let url =
            field_string(job, &["link", "url"]).or_else(|| field_string(job, &["apply_link"]));
        let apply_url = field_string(job, &["apply_link"]);
        let remote = request_remote || infer_remote(job, location.as_deref());
        let mut entry = Map::new();
        entry.insert("id".to_string(), json!(id));
        entry.insert("title".to_string(), json!(title));
        entry.insert("company".to_string(), json!(company));
        entry.insert(
            "location".to_string(),
            location.clone().map(Value::String).unwrap_or(Value::Null),
        );
        entry.insert("remote".to_string(), json!(remote));
        entry.insert(
            "url".to_string(),
            url.clone().map(Value::String).unwrap_or(Value::Null),
        );
        if let Some(apply_url) = apply_url
            && url.as_deref() != Some(apply_url.as_str())
        {
            entry.insert("apply_url".to_string(), json!(apply_url));
        }
        entry.insert("source".to_string(), json!(source));
        if let Some(posted) = field_string(job, &["posted_at", "date"]) {
            entry.insert("posted_at".to_string(), json!(posted));
        }
        if let Some(salary) = job.get("salary").filter(|salary| !salary.is_null()) {
            entry.insert("salary".to_string(), salary.clone());
        }
        if let Some(description) = job
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|description| !description.is_empty())
        {
            entry.insert(
                "description".to_string(),
                json!(truncate(description, MAX_JOB_DESCRIPTION_CHARS)),
            );
        }
        for key in ["seniority", "employment_type", "job_function"] {
            if let Some(value) = job.get(key).filter(|value| !value.is_null()) {
                entry.insert(key.to_string(), value.clone());
            }
        }
        jobs.push(Value::Object(entry));
        if jobs.len() >= limit {
            break;
        }
    }
    (jobs, has_more)
}

// ---------------------------------------------------------------------------------------
// jobs_match
// ---------------------------------------------------------------------------------------

async fn jobs_match(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let jobs_value = args
        .get("jobs")
        .filter(|value| !value.is_null())
        .ok_or_else(|| invalid_request("jobs_match `jobs` is required"))?;
    let jobs = jobs_value
        .as_array()
        .ok_or_else(|| invalid_request("jobs_match `jobs` must be an array"))?;
    if jobs.is_empty() {
        return Err(invalid_request("jobs_match `jobs` must not be empty"));
    }
    if jobs.len() > MAX_MATCH_JOBS {
        return Err(invalid_request(format!(
            "jobs_match scores at most {MAX_MATCH_JOBS} jobs per call"
        )));
    }
    if jobs.iter().any(|job| !job.is_object()) {
        return Err(invalid_request("jobs_match `jobs` items must be objects"));
    }
    let resume = match args.get("resume") {
        None | Some(Value::Null) => None,
        Some(value) => Some(resume_text(value, "jobs_match", "resume")?),
    };
    let profile = optional_object(args, "profile", "jobs_match")?;
    if resume.is_none() && profile.is_none() {
        return Err(invalid_request("jobs_match needs `resume` or `profile`"));
    }
    let limit = optional_integer(args, "limit", "jobs_match", 1, MAX_MATCH_JOBS as i64)?
        .unwrap_or(10) as usize;
    let prompt = match_prompt(resume.as_deref(), profile, jobs);
    let chat = llm_call(rt, SYSTEM_JSON, &prompt, true).await?;
    let cost = chat.usage.cost();
    let model = chat.model.as_deref().unwrap_or(&rt.model);
    Ok(
        match llm::parse_json_output(&chat.content)
            .and_then(|llm| match_result(&llm, jobs, limit, model, cost))
        {
            Ok(result) => Outcome::ok(result, cost),
            Err(error) => Outcome::error(error, cost),
        },
    )
}

fn job_key(job: &Value, index: usize) -> String {
    if let Some(object) = job.as_object()
        && let Some(key) = field_string(object, &["id", "job_id"])
    {
        return key;
    }
    format!("job-{index}")
}

fn compact_job(job: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in job {
        if value.is_null() {
            continue;
        }
        match value {
            Value::String(text) => {
                out.insert(key.clone(), json!(truncate(text, MAX_JOB_FIELD_CHARS)));
            }
            other => {
                let text = other.to_string();
                if text.chars().count() > 1500 {
                    out.insert(key.clone(), json!(truncate(&text, 1500)));
                } else {
                    out.insert(key.clone(), other.clone());
                }
            }
        }
    }
    out
}

fn match_prompt(
    resume: Option<&str>,
    profile: Option<&Map<String, Value>>,
    jobs: &[Value],
) -> String {
    let profile_text = profile
        .map(|profile| {
            serde_json::to_string_pretty(&Value::Object(profile.clone()))
                .unwrap_or_else(|_| "{}".to_string())
        })
        .unwrap_or_else(|| "none".to_string());
    let resume = resume.map(|resume| truncate(resume, 20_000));
    let resume_text = resume.as_deref().unwrap_or("(none)");
    let keyed: Vec<Value> = jobs
        .iter()
        .enumerate()
        .map(|(index, job)| {
            let mut compact = job.as_object().map(compact_job).unwrap_or_default();
            compact.insert("key".to_string(), json!(job_key(job, index)));
            Value::Object(compact)
        })
        .collect();
    let jobs_json = truncate(
        &serde_json::to_string(&keyed).unwrap_or_else(|_| "[]".to_string()),
        30_000,
    );
    format!(
        "Candidate profile (JSON):\n{profile_text}\n\nCandidate resume:\n{resume_text}\n\nJobs to score (JSON array; each has a unique \"key\"):\n{jobs_json}\n\nFor each job, score the fit with the candidate on 0-100 (honest: missing required experience or information lowers the score; 90+ only for a strong match) and give a one-line reason.\nReturn JSON: {{\"matches\":[{{\"key\":\"<job key>\",\"score\":0-100,\"reason\":\"one line\"}}]}}\nInclude every job key exactly once."
    )
}

fn score_number(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }?;
    number.is_finite().then_some(number)
}

fn match_result(
    llm_value: &Value,
    jobs: &[Value],
    limit: usize,
    model: &str,
    cost: Option<f64>,
) -> Result<Value, ProviderError> {
    let items = match llm_value {
        Value::Array(items) => items.as_slice(),
        Value::Object(object) => object
            .get("matches")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or_else(|| {
                provider_error(
                    502,
                    "llm_bad_output",
                    "jobs_match LLM JSON has no `matches` array",
                )
            })?,
        _ => {
            return Err(provider_error(
                502,
                "llm_bad_output",
                "jobs_match LLM answer must be a JSON object",
            ));
        }
    };
    let keys: Vec<String> = jobs
        .iter()
        .enumerate()
        .map(|(index, job)| job_key(job, index))
        .collect();
    let mut scored: Vec<(usize, i64, String)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(key) = object
            .get("key")
            .or_else(|| object.get("id"))
            .and_then(scalar_string)
        else {
            continue;
        };
        let Some(index) = keys.iter().position(|candidate| candidate == &key) else {
            continue;
        };
        let Some(raw_score) = object.get("score").and_then(score_number) else {
            continue;
        };
        let score = raw_score.round().clamp(0.0, 100.0) as i64;
        let reason = object
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if !seen.insert(index) {
            continue;
        }
        scored.push((index, score, reason));
    }
    if scored.is_empty() {
        return Err(provider_error(
            502,
            "llm_bad_output",
            "jobs_match LLM answer scored no known job key",
        ));
    }
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let total_jobs = jobs.len();
    let matches: Vec<Value> = scored
        .into_iter()
        .take(limit)
        .map(|(index, score, reason)| {
            let job = &jobs[index];
            let title = value_field_string(job, &["title", "position"]).unwrap_or_default();
            let company = value_field_string(job, &["company", "company_name"]).unwrap_or_default();
            json!({
                "id": keys[index],
                "title": title,
                "company": company,
                "score": score,
                "reason": reason,
                "job": job,
            })
        })
        .collect();
    let count = matches.len();
    Ok(json!({
        "matches": matches,
        "count": count,
        "total_jobs": total_jobs,
        "model": model,
        "cost_usd": cost,
    }))
}

// ---------------------------------------------------------------------------------------
// jobs_salary
// ---------------------------------------------------------------------------------------

async fn jobs_salary(args: &Map<String, Value>, rt: &Runtime) -> Result<Outcome, ProviderError> {
    let title = required_string(args, "title", "jobs_salary")?;
    let location = optional_string(args, "location", "jobs_salary")?;
    let source =
        optional_string(args, "source", "jobs_salary")?.unwrap_or_else(|| "auto".to_string());
    if !matches!(source.as_str(), "auto" | "monid" | "estimate") {
        return Err(invalid_request(
            "jobs_salary `source` must be \"auto\", \"monid\" or \"estimate\"",
        ));
    }
    let auto = source == "auto";
    let use_monid = match source.as_str() {
        "monid" => true,
        "estimate" => false,
        _ => rt.monid_max_cost_usd >= MIN_SALARY_MONID_COST_USD,
    };
    if use_monid {
        match salary_via_monid(&title, location.as_deref(), rt).await {
            Ok(outcome) => return Ok(outcome),
            Err(error) if auto && error.code == "MAX_COST_EXCEEDED" => {
                // The cap is below the $0.02 endpoint price: fall back to the LLM estimate.
            }
            Err(error) => return Err(error),
        }
    }
    let prompt = salary_prompt(&title, location.as_deref());
    let chat = llm_call(rt, SYSTEM_JSON, &prompt, true).await?;
    let cost = chat.usage.cost();
    let model = chat.model.as_deref().unwrap_or(&rt.model);
    Ok(
        match llm::parse_json_output(&chat.content)
            .and_then(|llm| salary_estimate_result(&llm, &title, location.as_deref(), model, cost))
        {
            Ok(result) => Outcome::ok(result, cost),
            Err(error) => Outcome::error(error, cost),
        },
    )
}

async fn salary_via_monid(
    title: &str,
    location: Option<&str>,
    rt: &Runtime,
) -> Result<Outcome, ProviderError> {
    let api_key = rt.require_monid_key()?;
    let mut params = Map::new();
    params.insert("job_title".to_string(), json!(title));
    if let Some(location) = location {
        params.insert("location".to_string(), json!(location));
    }
    let body = monid::run_body(
        "indeed",
        "/get_salary_info",
        Value::Object(params),
        rt.monid_max_cost_usd,
    );
    let monid_run = execute_monid_run(rt, api_key, &body).await?;
    let cost = monid_run.cost;
    if let Some(failure) = monid_run.failure {
        return Ok(Outcome::error(failure, cost));
    }
    let run = monid_run.run;
    let run_id = run
        .get("runId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if monid::run_state(&run)? == RunState::Pending {
        let value = json!({
            "estimate": false,
            "source": "monid",
            "provider": "indeed",
            "endpoint": "/get_salary_info",
            "title": title,
            "location": location,
            "run_id": run_id,
            "pending": true,
            "status": run.get("status").cloned().unwrap_or(Value::Null),
            "cost_usd": Value::Null,
        });
        return Ok(Outcome::ok(value, None));
    }
    let output = run.get("output").cloned().unwrap_or(Value::Null);
    let result = salary_monid_result(title, location, &output, &run_id, cost);
    Ok(Outcome::ok(result, cost))
}

fn period_summary(aggregate: &Value) -> Option<Value> {
    let salaries = aggregate.get("salaries")?;
    let currency = salaries
        .get("currency")
        .and_then(Value::as_str)
        .unwrap_or("USD");
    let periods = salaries.get("salaries")?.as_object()?;
    let (period, block) = ["YEARLY", "MONTHLY", "HOURLY", "WEEKLY", "DAILY"]
        .iter()
        .find_map(|period| periods.get(*period).map(|block| (*period, block)))
        .or_else(|| {
            periods
                .iter()
                .next()
                .map(|(key, block)| (key.as_str(), block))
        })?;
    let number = |key: &str| {
        block
            .get(key)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
    };
    let mut out = Map::new();
    out.insert("period".to_string(), json!(period));
    out.insert("currency".to_string(), json!(currency));
    for (from, to) in [
        ("estimatedMin", "min"),
        ("estimatedMedian", "median"),
        ("estimatedMax", "max"),
        ("mean", "mean"),
    ] {
        if let Some(value) = number(from) {
            out.insert(to.to_string(), json!(value));
        }
    }
    if let Some(points) = block.get("numDataPoints").and_then(Value::as_u64) {
        out.insert("data_points".to_string(), json!(points));
    }
    if out.len() <= 2 {
        return None;
    }
    Some(Value::Object(out))
}

fn salary_monid_result(
    title: &str,
    location: Option<&str>,
    output: &Value,
    run_id: &str,
    cost: Option<f64>,
) -> Value {
    let data = output.get("data").unwrap_or(output);
    let local = data.get("localSalaryAggregate");
    let national = data.get("nationalSalaryAggregate");
    let currency = local
        .and_then(|aggregate| aggregate.pointer("/salaries/currency"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            national
                .and_then(|aggregate| aggregate.pointer("/salaries/currency"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let range = local.and_then(period_summary);
    let national_summary = national.and_then(period_summary);
    let display_location = local
        .and_then(|aggregate| aggregate.pointer("/location/displayLocation"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let related_titles: Vec<Value> = data
        .pointer("/relatedTitlesResponse/relatedTitles")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(6)
                .filter_map(|item| {
                    let object = item.as_object()?;
                    Some(json!({
                        "title": object
                            .get("displayTitle")
                            .and_then(Value::as_str)
                            .or_else(|| object.get("title").and_then(Value::as_str))
                            .unwrap_or(""),
                        "salary_mean": object.get("salaryMean").and_then(Value::as_f64),
                        "period": object.get("salaryType").and_then(Value::as_str),
                        "currency": currency,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "estimate": false,
        "source": "monid",
        "provider": "indeed",
        "endpoint": "/get_salary_info",
        "title": title,
        "location": location,
        "currency": currency,
        "display_location": display_location,
        "range": range,
        "national": national_summary,
        "related_titles": related_titles,
        "run_id": run_id,
        "cost_usd": cost,
    })
}

fn salary_prompt(title: &str, location: Option<&str>) -> String {
    let location = location.unwrap_or("unspecified");
    format!(
        "Job title: {title}\nLocation: {location}\n\nEstimate a realistic gross annual salary range for this role in this location. Use USD unless the location clearly implies another local currency (then say which).\nReturn JSON: {{\"low\":<number>,\"median\":<number>,\"high\":<number>,\"currency\":\"USD\",\"period\":\"year\",\"notes\":\"1-2 short sentences; state it is an estimate\"}}\nKeep the range plausible and not over-precise."
    )
}

fn salary_estimate_result(
    llm_value: &Value,
    title: &str,
    location: Option<&str>,
    model: &str,
    cost: Option<f64>,
) -> Result<Value, ProviderError> {
    let Some(object) = llm_value.as_object() else {
        return Err(provider_error(
            502,
            "llm_bad_output",
            "jobs_salary LLM answer must be a JSON object",
        ));
    };
    let number = |key: &str| {
        object
            .get(key)
            .and_then(|value| {
                value.as_f64().or_else(|| {
                    value
                        .as_str()
                        .and_then(|text| text.trim().parse::<f64>().ok())
                })
            })
            .filter(|value| value.is_finite() && *value >= 0.0)
    };
    let Some(mut low) = number("low") else {
        return Err(provider_error(
            502,
            "llm_bad_output",
            "jobs_salary LLM JSON has no numeric `low`",
        ));
    };
    let Some(mut high) = number("high") else {
        return Err(provider_error(
            502,
            "llm_bad_output",
            "jobs_salary LLM JSON has no numeric `high`",
        ));
    };
    if low > high {
        std::mem::swap(&mut low, &mut high);
    }
    let median = number("median")
        .unwrap_or((low + high) / 2.0)
        .clamp(low, high);
    let currency = object
        .get("currency")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("USD")
        .to_string();
    let period = object
        .get("period")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("year")
        .to_string();
    let notes = object
        .get("notes")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    Ok(json!({
        "estimate": true,
        "source": "llm",
        "title": title,
        "location": location,
        "currency": currency,
        "range": {"low": low, "median": median, "high": high, "period": period},
        "notes": notes,
        "model": model,
        "cost_usd": cost,
    }))
}

// ---------------------------------------------------------------------------------------
// jobs_submit (pure package assembly — no submission channel exists)
// ---------------------------------------------------------------------------------------

fn jobs_submit(args: &Map<String, Value>) -> Result<Outcome, ProviderError> {
    let job = required_object(args, "job", "jobs_submit")?;
    let resume_value = args
        .get("resume")
        .filter(|value| !value.is_null())
        .ok_or_else(|| invalid_request("jobs_submit `resume` is required"))?;
    let resume = resume_text(resume_value, "jobs_submit", "resume")?;
    let cover_letter = match args.get("cover_letter") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => {
            return Err(invalid_request(
                "jobs_submit `cover_letter` must be a string",
            ));
        }
    };
    let profile = match args.get("profile") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(object)) => object.clone(),
        Some(_) => {
            return Err(invalid_request("jobs_submit `profile` must be an object"));
        }
    };
    let package = submit_package(job, &resume, cover_letter.as_deref(), &profile);
    Ok(Outcome::ok(package, None))
}

fn lookup_string(object: Option<&Map<String, Value>>, keys: &[&str]) -> Option<String> {
    object.and_then(|object| field_string(object, keys))
}

fn opt_json(value: Option<String>) -> Value {
    value.map(Value::String).unwrap_or(Value::Null)
}

fn job_title_of(object: &Map<String, Value>) -> Option<String> {
    field_string(object, &["title", "position", "role"])
}

fn job_label(object: &Map<String, Value>) -> Option<String> {
    let title = job_title_of(object);
    let company = field_string(object, &["company", "company_name", "employer"]);
    match (title, company) {
        (Some(title), Some(company)) => Some(format!("{title} at {company}")),
        (Some(title), None) => Some(title),
        (None, Some(company)) => Some(company),
        (None, None) => None,
    }
}

fn answer_question(question: &str, profile: &Map<String, Value>) -> Value {
    let contact = profile.get("contact").and_then(Value::as_object);
    let preferences = profile.get("preferences").and_then(Value::as_object);
    let name = lookup_string(contact, &["name"])
        .or_else(|| lookup_string(Some(profile), &["name", "full_name"]));
    let email =
        lookup_string(contact, &["email"]).or_else(|| lookup_string(Some(profile), &["email"]));
    let phone =
        lookup_string(contact, &["phone"]).or_else(|| lookup_string(Some(profile), &["phone"]));
    let location = lookup_string(contact, &["location"])
        .or_else(|| lookup_string(Some(profile), &["location"]));
    let links: Vec<String> = contact
        .and_then(|contact| contact.get("links"))
        .and_then(Value::as_array)
        .map(|links| {
            links
                .iter()
                .filter_map(|link| {
                    link.as_str()
                        .map(str::trim)
                        .filter(|link| !link.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let q = question.to_ascii_lowercase();
    if q.contains("e-mail") || q.contains("email") {
        return opt_json(email);
    }
    if q.contains("phone") || q.contains("mobile") {
        return opt_json(phone);
    }
    if q.contains("linkedin") {
        let link = links
            .iter()
            .find(|link| link.to_ascii_lowercase().contains("linkedin"))
            .cloned();
        return opt_json(link);
    }
    if q.contains("website") || q.contains("portfolio") || q.contains("github") {
        let link = links
            .iter()
            .find(|link| {
                let lower = link.to_ascii_lowercase();
                lower.contains("github") || lower.contains("portfolio") || lower.contains("http")
            })
            .cloned();
        return opt_json(link);
    }
    if q.contains("salary") || q.contains("compensation") || q.contains("pay expectation") {
        return preferences
            .and_then(|preferences| preferences.get("salary_min"))
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(Value::Null);
    }
    if q.contains("authoriz") || q.contains("visa") || q.contains("sponsor") {
        return profile
            .get("work_authorization")
            .or_else(|| contact.and_then(|contact| contact.get("work_authorization")))
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(Value::Null);
    }
    if q.contains("remote") {
        return preferences
            .and_then(|preferences| preferences.get("remote"))
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(Value::Null);
    }
    if q.contains("location") || q.contains("city") || q.contains("based") {
        return opt_json(location);
    }
    if q.contains("name") {
        return opt_json(name);
    }
    Value::Null
}

fn submit_package(
    job: &Map<String, Value>,
    resume: &str,
    cover_letter: Option<&str>,
    profile: &Map<String, Value>,
) -> Value {
    let contact = profile.get("contact").and_then(Value::as_object);
    let preferences = profile.get("preferences").and_then(Value::as_object);
    let name = lookup_string(contact, &["name"])
        .or_else(|| lookup_string(Some(profile), &["name", "full_name"]));
    let email =
        lookup_string(contact, &["email"]).or_else(|| lookup_string(Some(profile), &["email"]));
    let phone =
        lookup_string(contact, &["phone"]).or_else(|| lookup_string(Some(profile), &["phone"]));
    let location = lookup_string(contact, &["location"])
        .or_else(|| lookup_string(Some(profile), &["location"]));
    let links: Vec<String> = contact
        .and_then(|contact| contact.get("links"))
        .and_then(Value::as_array)
        .map(|links| {
            links
                .iter()
                .filter_map(|link| {
                    link.as_str()
                        .map(str::trim)
                        .filter(|link| !link.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let title = job_title_of(job);
    let company = field_string(job, &["company", "company_name", "employer"]);
    let url = field_string(job, &["apply_url", "url", "link"]);
    let job_email = field_string(job, &["apply_email", "email", "contact_email"]);
    let job_id = field_string(job, &["id", "job_id"]);

    let subject = match (&title, &company, &name) {
        (Some(title), Some(company), Some(name)) => {
            format!("Application for {title} at {company} — {name}")
        }
        (Some(title), Some(company), None) => format!("Application for {title} at {company}"),
        (Some(title), None, Some(name)) => format!("Application for {title} — {name}"),
        (Some(title), None, None) => format!("Application for {title}"),
        (None, Some(company), Some(name)) => format!("Application for {company} — {name}"),
        (None, Some(company), None) => format!("Application for {company}"),
        (None, None, Some(name)) => format!("Job application — {name}"),
        (None, None, None) => "Job application".to_string(),
    };

    let mut fields = Map::new();
    if let Some(name) = &name {
        fields.insert("name".to_string(), json!(name));
    }
    if let Some(email) = &email {
        fields.insert("email".to_string(), json!(email));
    }
    if let Some(phone) = &phone {
        fields.insert("phone".to_string(), json!(phone));
    }
    if let Some(location) = &location {
        fields.insert("location".to_string(), json!(location));
    }
    if !links.is_empty() {
        fields.insert("links".to_string(), json!(links));
    }
    fields.insert("resume".to_string(), json!(resume));
    if let Some(cover_letter) = cover_letter {
        fields.insert("cover_letter".to_string(), json!(cover_letter));
    }

    let mut answers = Map::new();
    if let Some(name) = &name {
        answers.insert("name".to_string(), json!(name));
    }
    if let Some(email) = &email {
        answers.insert("email".to_string(), json!(email));
    }
    if let Some(phone) = &phone {
        answers.insert("phone".to_string(), json!(phone));
    }
    if let Some(location) = &location {
        answers.insert("location".to_string(), json!(location));
    }
    if !links.is_empty() {
        answers.insert("links".to_string(), json!(links));
    }
    if let Some(preferences) = preferences {
        for (from, to) in [
            ("title", "target_title"),
            ("remote", "remote_preference"),
            ("seniority", "seniority"),
            ("salary_min", "salary_expectation"),
            ("industries", "industries"),
        ] {
            if let Some(value) = preferences.get(from).filter(|value| !value.is_null()) {
                answers.insert(to.to_string(), value.clone());
            }
        }
    }
    if let Some(value) = profile
        .get("work_authorization")
        .or_else(|| contact.and_then(|contact| contact.get("work_authorization")))
        .filter(|value| !value.is_null())
    {
        answers.insert("work_authorization".to_string(), value.clone());
    }
    if let Some(questions) = job
        .get("questions")
        .and_then(Value::as_array)
        .filter(|questions| !questions.is_empty())
    {
        let answers_list: Vec<Value> = questions
            .iter()
            .filter_map(|question| {
                let text = match question {
                    Value::String(text) => text.trim().to_string(),
                    Value::Object(object) => object
                        .get("question")
                        .or_else(|| object.get("label"))
                        .or_else(|| object.get("text"))
                        .or_else(|| object.get("prompt"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    _ => return None,
                };
                if text.is_empty() {
                    return None;
                }
                let answer = answer_question(&text, profile);
                Some(json!({"question": text, "answer": answer}))
            })
            .collect();
        if !answers_list.is_empty() {
            answers.insert("job_questions".to_string(), Value::Array(answers_list));
        }
    }

    let question_hint = if answers.contains_key("job_questions") {
        " and answer the job_questions in answers"
    } else {
        ""
    };
    let mut present_fields: Vec<String> = Vec::new();
    for key in [
        "name",
        "email",
        "phone",
        "location",
        "links",
        "resume",
        "cover_letter",
    ] {
        if fields.contains_key(key) {
            present_fields.push(format!("fields.{key}"));
        }
    }
    let field_list = present_fields.join(", ");
    let next_step = if let Some(url) = &url {
        format!(
            "Open {url} and complete the employer's application: paste {field_list}{question_hint}; submit, then report the confirmation. (No automated submission channel exists — jobs_submit only prepared the package.)"
        )
    } else if let Some(email) = &job_email {
        format!(
            "Email the application to {email} with subject \"{subject}\": use {field_list}{question_hint}. Then report the confirmation."
        )
    } else if let Some(company) = &company {
        format!(
            "Find the {} opening on {company}'s careers page (the job record had no direct URL), paste {field_list} into the form{question_hint} and submit. Then report the confirmation.",
            title.as_deref().unwrap_or("role")
        )
    } else {
        format!(
            "Open the employer's application page (the job record had no URL), paste {field_list} into the form{question_hint} and submit, then report the confirmation."
        )
    };

    let to = json!({
        "company": company,
        "role": title,
        "url": url,
        "email": job_email,
    });
    let job_summary = json!({
        "id": job_id,
        "title": title,
        "company": company,
        "url": url,
    });
    json!({
        "submitted": false,
        "attempted": false,
        "channel": Value::Null,
        "status": "prepared",
        "reason": SUBMIT_REASON,
        "to": to,
        "subject": subject,
        "fields": fields,
        "resume": resume,
        "cover_letter": cover_letter,
        "answers": answers,
        "next_step": next_step,
        "job": job_summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    fn runtime() -> Runtime {
        Runtime {
            monid_api_key: Some("monid-key".to_string()),
            openrouter_api_key: Some("or-key".to_string()),
            model: "deepseek/deepseek-v4.1-flash-1214".to_string(),
            monid_max_cost_usd: 0.05,
            monid_base_url: "https://api.monid.ai".to_string(),
            llm_base_url: "https://openrouter.ai/api/v1".to_string(),
            llm_max_tokens: 1200,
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
    fn entries_expose_all_tools_with_output_schemas_and_zero_sort_price_rules() {
        let entries = entries();
        assert_eq!(entries.len(), 7);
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
            assert!(manifest.tags.iter().any(|tag| tag == "jobs"));
            assert!(manifest.tags.iter().any(|tag| tag == "tools"));
            let output = manifest
                .output_schema
                .as_deref()
                .unwrap_or_else(|| panic!("{} has no output_schema", manifest.name));
            let output: Value = serde_json::from_str(output).expect("output_schema JSON");
            assert_eq!(output["type"], "object");
            let input: Value =
                serde_json::from_str(&manifest.input_schema).expect("input_schema JSON");
            assert_eq!(input["type"], "object");
            assert!(input["properties"].is_object());
            let price = &manifest.price;
            valid_price(price);
            assert_eq!(price.rules.len(), 2);
            assert_eq!(price.rules[0].measure, "calls");
            assert_eq!(price.rules[0].rate, 0.0);
            assert_eq!(price.rules[0].per, 1.0);
            assert_eq!(price.rules[1].measure, "usd");
            assert_eq!(price.rules[1].rate, 1.0);
            assert_eq!(price.rules[1].per, 1.0);
            assert_eq!(1.0 * price.rules[0].rate / price.rules[0].per, 0.0);
        }
        for name in ENTRY_NAMES {
            assert!(entry_spec(name).is_some(), "missing spec {name}");
        }
        assert!(entry_spec("nope").is_none());
        assert!(
            entry_spec("jobs_submit")
                .expect("submit")
                .tags
                .contains(&"submit")
        );
    }

    #[test]
    fn schemas_declare_required_fields_and_enums() {
        let schema = |name: &str| -> Value {
            let spec = entry_spec(name).expect("spec");
            serde_json::from_str(spec.input_schema).expect("schema")
        };
        let output = |name: &str| -> Value {
            let spec = entry_spec(name).expect("spec");
            serde_json::from_str(spec.output_schema).expect("output schema")
        };

        let interview = schema("jobs_interview");
        assert!(interview.get("required").is_none());
        assert!(interview["properties"]["answers"]["oneOf"].is_array());
        assert!(interview["properties"]["profile"].is_object());
        assert_eq!(
            output("jobs_interview")["required"],
            json!(["done", "next_questions", "profile_update", "profile"])
        );

        assert_eq!(schema("jobs_resume")["required"], json!(["profile"]));
        assert!(schema("jobs_resume")["properties"]["job"].is_object());
        assert!(
            output("jobs_resume")["required"]
                .as_array()
                .expect("required")
                .contains(&json!("markdown"))
        );

        let search = schema("jobs_search");
        assert!(search["anyOf"].is_array());
        assert_eq!(
            search["properties"]["source"]["enum"],
            json!(["indeed", "linkedin"])
        );
        assert_eq!(
            search["properties"]["limit"]["maximum"],
            json!(MAX_SEARCH_LIMIT)
        );
        assert_eq!(search["properties"]["limit"]["default"], json!(10));
        assert_eq!(
            output("jobs_search")["required"],
            json!(["source", "query", "jobs", "count"])
        );

        let matcher = schema("jobs_match");
        assert_eq!(matcher["required"], json!(["jobs"]));
        assert_eq!(
            matcher["properties"]["jobs"]["maxItems"],
            json!(MAX_MATCH_JOBS)
        );
        assert_eq!(matcher["properties"]["limit"]["maximum"], json!(30));
        assert_eq!(
            output("jobs_match")["required"],
            json!(["matches", "count"])
        );

        let salary = schema("jobs_salary");
        assert_eq!(salary["required"], json!(["title"]));
        assert_eq!(
            salary["properties"]["source"]["enum"],
            json!(["auto", "monid", "estimate"])
        );
        assert_eq!(
            output("jobs_salary")["required"],
            json!(["estimate", "source", "title"])
        );

        assert_eq!(schema("jobs_cover")["required"], json!(["resume", "job"]));
        assert_eq!(schema("jobs_submit")["required"], json!(["job", "resume"]));
        for key in [
            "submitted",
            "attempted",
            "next_step",
            "to",
            "subject",
            "fields",
            "resume",
            "answers",
        ] {
            assert!(
                output("jobs_submit")["required"]
                    .as_array()
                    .expect("required")
                    .contains(&json!(key)),
                "submit output missing {key}"
            );
        }
    }

    #[test]
    fn descriptor_validates_against_contract_limits() {
        let descriptor = crate::descriptor();
        assert_eq!(descriptor.contract, "atomic-router:provider@0.1.0");
        assert!(descriptor.models.len() <= 256);
        assert!(descriptor.entries.len() <= 1024);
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
            let raw_mcp = format!("local_atomic_router_provider_jobs__{}", manifest.name);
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
            let input: Value = serde_json::from_str(&manifest.input_schema)
                .unwrap_or_else(|error| panic!("{} input_schema: {error}", manifest.name));
            assert!(input.is_object());
            assert_eq!(input["type"], "object");
            let output: Value =
                serde_json::from_str(manifest.output_schema.as_deref().expect("output schema"))
                    .unwrap_or_else(|error| panic!("{} output_schema: {error}", manifest.name));
            assert!(output.is_object());
            assert_eq!(output["type"], "object");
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
        assert!(crate::valid_http_url(crate::DEFAULT_MONID_BASE_URL));
        assert!(crate::valid_http_url(crate::DEFAULT_LLM_BASE_URL));
        for host in &descriptor.hosts {
            assert!(
                !host.is_empty()
                    && host.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == '.'
                        || c == '-')
            );
        }
        assert_eq!(
            descriptor.hosts,
            vec!["api.monid.ai".to_string(), "openrouter.ai".to_string()]
        );

        for skill in &descriptor.skills {
            assert!(!skill.name.is_empty());
            assert!(!skill.description.is_empty());
            assert!(skill.files.len() <= 32);
            let total: usize = skill.files.iter().map(|file| file.contents.len()).sum();
            assert!(total <= 128 * 1024);
            for file in &skill.files {
                assert!(!file.path.is_empty());
                assert!(!file.contents.is_empty());
            }
            assert_eq!(skill.name, "jobs");
            assert_eq!(skill.files[0].path, "SKILL.md");
            assert!(crate::skill_frontmatter_valid_mirror(
                &skill.files[0].contents
            ));
        }
    }

    #[test]
    fn opaque_envelope_and_entry_validation() {
        let payload = json!({
            "schema": OPAQUE_REQUEST_SCHEMA,
            "arguments": {"title": "rust"}
        });
        let bytes = serde_json::to_vec(&payload).expect("json");
        let (parsed, entry) = opaque_call(&invocation(Some("jobs_search"), &bytes)).expect("valid");
        assert_eq!(entry, "jobs_search");
        assert_eq!(parsed["title"], "rust");

        let empty_args =
            serde_json::to_vec(&json!({"schema": OPAQUE_REQUEST_SCHEMA})).expect("json");
        let (parsed, entry) =
            opaque_call(&invocation(Some("jobs_submit"), &empty_args)).expect("no arguments");
        assert!(parsed.is_empty());
        assert_eq!(entry, "jobs_submit");

        assert_eq!(
            opaque_call(&invocation(None, &bytes))
                .expect_err("no entry")
                .code,
            "invalid_request"
        );
        assert_eq!(
            opaque_call(&invocation(Some("nope"), &bytes))
                .expect_err("unknown entry")
                .code,
            "invalid_request"
        );
        let bad_args =
            serde_json::to_vec(&json!({"schema": OPAQUE_REQUEST_SCHEMA, "arguments": 1}))
                .expect("json");
        assert!(opaque_call(&invocation(Some("jobs_search"), &bad_args)).is_err());
        let bad_schema =
            serde_json::to_vec(&json!({"schema": "other", "arguments": {}})).expect("json");
        assert!(opaque_call(&invocation(Some("jobs_search"), &bad_schema)).is_err());
        assert!(opaque_call(&invocation(Some("jobs_search"), b"not json")).is_err());

        let via_bytes = |outcome: &Outcome| -> Value {
            serde_json::from_slice(&opaque_bytes(outcome).expect("bytes")).expect("json")
        };
        let no_cost = via_bytes(&Outcome::ok(json!({"a": 1}), None));
        assert_eq!(no_cost["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(no_cost["is_error"], false);
        assert_eq!(no_cost["usage"]["measures"], json!({"calls": 1}));
        assert!(no_cost.get("usd").is_none());
        let text = no_cost["content"][0]["text"].as_str().expect("text");
        assert_eq!(
            serde_json::from_str::<Value>(text).expect("json"),
            json!({"a": 1})
        );
        let with_cost = via_bytes(&Outcome::ok(json!({"a": 1}), Some(0.00015)));
        assert_eq!(
            with_cost["usage"]["measures"],
            json!({"calls": 1, "usd": 0.00015})
        );
        let negative = via_bytes(&Outcome::ok(json!({}), Some(-1.0)));
        assert!(negative["usage"]["measures"].get("usd").is_none());
        let billed_error = via_bytes(&Outcome::error(
            provider_error(502, "llm_bad_output", "bad json"),
            Some(0.0001),
        ));
        assert_eq!(billed_error["is_error"], true);
        assert_eq!(
            billed_error["usage"]["measures"],
            json!({"calls": 1, "usd": 0.0001})
        );
        let error_text = billed_error["content"][0]["text"].as_str().expect("text");
        assert_eq!(
            serde_json::from_str::<Value>(error_text).expect("error json"),
            json!({"status": 502, "code": "llm_bad_output", "message": "bad json"})
        );
    }

    #[test]
    fn runtime_requires_keys_per_surface() {
        let full = runtime();
        assert_eq!(full.require_monid_key().expect("monid"), "monid-key");
        assert_eq!(full.require_openrouter_key().expect("or"), "or-key");
        let mut missing = full.clone();
        missing.monid_api_key = None;
        let error = missing.require_monid_key().expect_err("missing monid");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "missing_setting");
        assert!(error.message.contains("monid_api_key"));
        assert!(missing.require_openrouter_key().is_ok());
        missing.openrouter_api_key = None;
        assert_eq!(
            missing
                .require_openrouter_key()
                .expect_err("missing or")
                .code,
            "missing_setting"
        );
    }

    #[test]
    fn merge_profile_deep_merges_objects_and_replaces_non_empty_lists() {
        let base = json!({
            "contact": {"name": "Ada", "links": ["https://a.example"]},
            "skills": ["rust"],
            "experience": [{"company": "X"}],
            "summary": "old"
        });
        let update = json!({
            "contact": {"email": "ada@example.com", "phone": null},
            "skills": ["rust", "sql"],
            "experience": [],
            "summary": "new",
            "preferences": {"title": "engineer", "locations": ["Berlin"]}
        });
        let merged = merge_profile(&base, &update);
        assert_eq!(merged["contact"]["name"], "Ada");
        assert_eq!(merged["contact"]["email"], "ada@example.com");
        assert!(merged["contact"].get("phone").is_none());
        assert_eq!(merged["skills"], json!(["rust", "sql"]));
        assert_eq!(merged["experience"], json!([{"company": "X"}]));
        assert_eq!(merged["summary"], "new");
        assert_eq!(merged["preferences"]["title"], "engineer");
        assert_eq!(
            merge_profile(&json!("nope"), &update)["preferences"]["title"],
            "engineer"
        );
    }

    #[test]
    fn interview_result_merges_profile_and_supports_singular_question() {
        let profile = json!({"contact": {"name": "Ada"}});
        let llm = json!({
            "done": false,
            "next_questions": ["Which city?", "Seniority?"],
            "profile_update": {"contact": {"email": "ada@example.com"}, "skills": ["rust"]}
        });
        let result = interview_result(&llm, &profile, "model-x", Some(0.0001)).expect("result");
        assert_eq!(result["done"], false);
        assert_eq!(
            result["next_questions"],
            json!(["Which city?", "Seniority?"])
        );
        assert_eq!(
            result["profile_update"]["contact"]["email"],
            "ada@example.com"
        );
        assert_eq!(result["profile"]["contact"]["name"], "Ada");
        assert_eq!(result["profile"]["contact"]["email"], "ada@example.com");
        assert_eq!(result["profile"]["skills"], json!(["rust"]));
        assert_eq!(result["model"], "model-x");
        assert_eq!(result["cost_usd"], 0.0001);

        let singular = interview_result(
            &json!({"next_question": "Where are you based?", "profile_update": {}}),
            &json!({}),
            "m",
            None,
        )
        .expect("singular");
        assert_eq!(singular["next_questions"], json!(["Where are you based?"]));
        assert_eq!(singular["done"], false);

        let empty_array_singular = interview_result(
            &json!({"next_questions": [], "next_question": "What is your phone?", "profile_update": {}}),
            &json!({}),
            "m",
            None,
        )
        .expect("empty array + singular");
        assert_eq!(
            empty_array_singular["next_questions"],
            json!(["What is your phone?"])
        );
        assert_eq!(empty_array_singular["done"], false);

        let string_questions = interview_result(
            &json!({"next_questions": "Which city?"}),
            &json!({}),
            "m",
            None,
        )
        .expect("string questions");
        assert_eq!(string_questions["next_questions"], json!(["Which city?"]));
        assert_eq!(string_questions["done"], false);

        let done = interview_result(
            &json!({"done": true, "next_questions": [], "profile_update": {}}),
            &json!({}),
            "m",
            None,
        )
        .expect("done");
        assert_eq!(done["done"], true);
        let auto_done = interview_result(&json!({"profile_update": {}}), &json!({}), "m", None)
            .expect("auto done");
        assert_eq!(auto_done["done"], true);

        assert_eq!(
            interview_result(&json!([]), &json!({}), "m", None)
                .expect_err("array")
                .code,
            "llm_bad_output"
        );
        assert_eq!(
            interview_result(&json!({"profile_update": "bad"}), &json!({}), "m", None)
                .expect_err("update")
                .code,
            "llm_bad_output"
        );
    }

    #[test]
    fn interview_prompt_carries_profile_answers_and_focus() {
        let prompt = interview_prompt(
            &json!({"contact": {"name": "Ada"}}),
            Some(&json!("I am a Rust engineer in Berlin")),
            Some("preferences"),
        );
        assert!(prompt.contains("Ada"));
        assert!(prompt.contains("Rust engineer in Berlin"));
        assert!(prompt.contains("Focus: preferences"));
        assert!(prompt.contains("next_questions"));
        assert!(prompt.contains("never invent"));
        let first = interview_prompt(&json!({}), None, None);
        assert!(first.contains("first interview step"));
        assert!(first.contains("Focus: none"));
    }

    #[test]
    fn markdown_payload_handles_json_fenced_and_raw_answers() {
        let (markdown, missing) = markdown_payload(
            r###"{"markdown":"# Ada\nRust","missing":["phone",""]}"###,
            &["markdown"],
        )
        .expect("json");
        assert_eq!(markdown, "# Ada\nRust");
        assert_eq!(missing, vec!["phone".to_string()]);

        let (markdown, missing) = markdown_payload(
            "```json\n{\"markdown\":\"# Fenced\",\"missing\":[]}\n```",
            &["markdown"],
        )
        .expect("fenced json");
        assert_eq!(markdown, "# Fenced");
        assert!(missing.is_empty());

        let (markdown, missing) =
            markdown_payload("# Raw resume\n\nBody", &["markdown"]).expect("raw");
        assert_eq!(markdown, "# Raw resume\n\nBody");
        assert!(missing.is_empty());

        let (markdown, _) =
            markdown_payload("```markdown\n# Fenced\n```", &["markdown"]).expect("fenced md");
        assert_eq!(markdown, "# Fenced");

        let error =
            markdown_payload(r#"{"resume":"wrong key"}"#, &["markdown"]).expect_err("missing key");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "llm_bad_output");

        let (cover, _) = markdown_payload(
            r#"{"cover_letter":"Dear team"}"#,
            &["cover_letter", "cover"],
        )
        .expect("cover alias");
        assert_eq!(cover, "Dear team");

        // A max-token-truncated JSON string is salvaged instead of leaking the raw JSON.
        let (cover, _) = markdown_payload(
            "{\"cover_letter\":\"Dear team,\nI am excited to apply for this role",
            &["cover_letter", "cover"],
        )
        .expect("truncated salvage");
        assert_eq!(cover, "Dear team,\nI am excited to apply for this role");
        assert_eq!(
            salvage_json_string("{\"markdown\":\"a \\\"quoted\\\" word\"}", "markdown"),
            Some("a \"quoted\" word".to_string())
        );
    }

    #[test]
    fn resume_text_accepts_string_or_object_and_rejects_empty() {
        assert_eq!(
            resume_text(&json!("  # CV  "), "e", "resume").expect("string"),
            "# CV"
        );
        assert_eq!(
            resume_text(&json!({"markdown": "# CV"}), "e", "resume").expect("object"),
            "# CV"
        );
        assert_eq!(
            resume_text(&json!({"resume_markdown": "# CV2"}), "e", "resume").expect("alt"),
            "# CV2"
        );
        assert_eq!(
            resume_text(&json!(""), "e", "resume")
                .expect_err("empty")
                .code,
            "invalid_request"
        );
        assert_eq!(
            resume_text(&json!({"missing": []}), "e", "resume")
                .expect_err("no markdown")
                .code,
            "invalid_request"
        );
        assert_eq!(
            resume_text(&json!(3), "e", "resume")
                .expect_err("number")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn search_plan_maps_indeed_and_linkedin_queries() {
        let plan = search_plan(&args(json!({"title": "rust developer"}))).expect("indeed default");
        assert_eq!(plan.source, "indeed");
        assert_eq!(plan.query, "rust developer");
        assert_eq!(plan.limit, 10);
        assert!(!plan.remote);
        assert_eq!(plan.query_params["q"], "rust developer");
        assert_eq!(plan.query_params["limit"], 10);
        assert!(plan.query_params.get("workplace").is_none());
        assert!(plan.query_params.get("location").is_none());

        let plan = search_plan(&args(json!({
            "title": "rust developer",
            "keywords": "tokio remote",
            "location": "Berlin",
            "remote": true,
            "limit": 5,
            "country": "de"
        })))
        .expect("full indeed");
        assert_eq!(plan.query, "rust developer tokio remote");
        assert_eq!(plan.query_params["location"], "Berlin");
        assert_eq!(plan.query_params["workplace"], "remote");
        assert_eq!(plan.query_params["limit"], 5);
        assert_eq!(plan.query_params["country"], "DE");
        assert!(plan.remote);

        let plan = search_plan(&args(json!({
            "keywords": "data engineer",
            "remote": true,
            "limit": 3,
            "source": "linkedin",
            "country": "US"
        })))
        .expect("linkedin");
        assert_eq!(plan.source, "linkedin");
        assert_eq!(plan.query, "data engineer");
        assert_eq!(plan.query_params["remote"], "remote");
        assert_eq!(plan.query_params["page"], 1);
        assert!(plan.query_params.get("limit").is_none());
        assert!(plan.query_params.get("country").is_none());
        assert_eq!(plan.limit, 3);

        for (value, needle) in [
            (json!({}), "title"),
            (json!({"title": "x", "source": "google"}), "source"),
            (json!({"title": "x", "limit": 0}), "limit"),
            (json!({"title": "x", "limit": 51}), "limit"),
            (json!({"title": "x", "limit": 1.5}), "integer"),
            (json!({"title": "x", "country": "USA"}), "country"),
            (json!({"title": "x", "country": "D3"}), "country"),
            (json!({"title": "x", "remote": "yes"}), "boolean"),
            (json!({"title": 3}), "string"),
        ] {
            let error = search_plan(&args(value)).expect_err(needle);
            assert_eq!(error.status, 400);
            assert_eq!(error.code, "invalid_request");
            assert!(error.message.contains(needle), "{}", error.message);
        }
    }

    #[test]
    fn normalize_jobs_handles_indeed_and_linkedin_results() {
        let long_description = "x".repeat(800);
        let indeed_output = json!({
            "jobs_results": [
                {
                    "job_id": "abc123",
                    "title": "Rust Engineer",
                    "company_name": "Acme",
                    "location": "Remote",
                    "link": "https://indeed.example/view",
                    "apply_link": "https://acme.example/apply",
                    "description": long_description,
                    "salary": {"minimum": 1, "maximum": 2, "currency": "USD"},
                    "posted_at": "2026-11-13T06:00:00+00:00",
                    "position": 1
                },
                {
                    "job_id": "def456",
                    "title": "Backend Engineer",
                    "company_name": "Globex",
                    "location": "Berlin",
                    "link": "https://indeed.example/view2"
                },
                {
                    "job_id": "third",
                    "title": "Third",
                    "company_name": "Third Co",
                    "location": "Paris"
                }
            ],
            "pagination": {"next_page": 2, "next_page_token": "tok"}
        });
        let (jobs, has_more) = normalize_jobs("indeed", &indeed_output, false, 10);
        assert!(has_more);
        assert_eq!(jobs.len(), 3);
        let first = &jobs[0];
        assert_eq!(first["id"], "abc123");
        assert_eq!(first["title"], "Rust Engineer");
        assert_eq!(first["company"], "Acme");
        assert_eq!(first["location"], "Remote");
        assert_eq!(first["remote"], true);
        assert_eq!(first["url"], "https://indeed.example/view");
        assert_eq!(first["apply_url"], "https://acme.example/apply");
        assert_eq!(first["source"], "indeed");
        assert_eq!(first["posted_at"], "2026-11-13T06:00:00+00:00");
        assert_eq!(first["salary"]["currency"], "USD");
        let description = first["description"].as_str().expect("description");
        assert_eq!(description.chars().count(), MAX_JOB_DESCRIPTION_CHARS + 1);
        assert!(description.ends_with('…'));
        assert_eq!(jobs[1]["remote"], false);
        assert!(jobs[1].get("apply_url").is_none());
        assert_eq!(jobs[2]["url"], Value::Null);

        let (limited, _) = normalize_jobs("indeed", &indeed_output, true, 1);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0]["remote"], true);

        let linkedin_output = json!({
            "jobs": [
                {
                    "job_id": "li-1",
                    "title": "Platform Engineer",
                    "company": "Initech",
                    "location": "Berlin, Germany",
                    "link": "https://linkedin.example/job/li-1",
                    "posted_at": "2026-08-05",
                    "description": null,
                    "seniority": null
                }
            ],
            "pagination": {"has_more": true, "next_page": 2}
        });
        let (jobs, has_more) = normalize_jobs("linkedin", &linkedin_output, false, 10);
        assert!(has_more);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["id"], "li-1");
        assert_eq!(jobs[0]["company"], "Initech");
        assert_eq!(jobs[0]["source"], "linkedin");
        assert_eq!(jobs[0]["url"], "https://linkedin.example/job/li-1");
        assert_eq!(jobs[0]["remote"], false);
        assert!(jobs[0].get("description").is_none());
        assert!(jobs[0].get("seniority").is_none());

        let (empty, has_more) = normalize_jobs("indeed", &json!({}), false, 10);
        assert!(empty.is_empty());
        assert!(!has_more);
    }

    #[test]
    fn match_result_sorts_clamps_and_limits() {
        let jobs = vec![
            json!({"id": "a", "title": "Rust", "company": "Acme"}),
            json!({"id": "b", "title": "Go", "company": "Globex"}),
            json!({"job_id": 7, "title": "Python", "company": "Initech"}),
        ];
        let llm = json!({
            "matches": [
                {"key": "a", "score": 55, "reason": "some overlap"},
                {"key": "b", "score": 95, "reason": "strong match"},
                {"key": "7", "score": "120", "reason": "over"}
            ]
        });
        let result = match_result(&llm, &jobs, 2, "m", Some(0.0002)).expect("match");
        assert_eq!(result["count"], 2);
        assert_eq!(result["total_jobs"], 3);
        assert_eq!(result["matches"][0]["id"], "7");
        assert_eq!(result["matches"][0]["score"], 100);
        assert_eq!(result["matches"][0]["title"], "Python");
        assert_eq!(result["matches"][1]["id"], "b");
        assert_eq!(result["matches"][1]["score"], 95);
        assert_eq!(result["matches"][1]["job"]["company"], "Globex");
        assert_eq!(result["model"], "m");
        assert_eq!(result["cost_usd"], 0.0002);

        // Tie keeps input order; negative scores clamp to 0; duplicate keys ignored.
        let llm = json!({"matches": [
            {"key": "a", "score": 50, "reason": "a"},
            {"key": "b", "score": -3, "reason": "b"},
            {"key": "a", "score": 99, "reason": "again"}
        ]});
        let result = match_result(&llm, &jobs, 10, "m", None).expect("tie");
        assert_eq!(result["matches"][0]["id"], "a");
        assert_eq!(result["matches"][0]["score"], 50);
        assert_eq!(result["matches"][1]["id"], "b");
        assert_eq!(result["matches"][1]["score"], 0);

        // Top-level array is accepted too.
        let result = match_result(
            &json!([{"id": "a", "score": 10, "reason": "low"}]),
            &jobs,
            10,
            "m",
            None,
        )
        .expect("array");
        assert_eq!(result["count"], 1);

        let error = match_result(
            &json!({"matches": [{"key": "nope", "score": 10}]}),
            &jobs,
            10,
            "m",
            None,
        )
        .expect_err("unknown keys");
        assert_eq!(error.code, "llm_bad_output");
        let error =
            match_result(&json!({"oops": []}), &jobs, 10, "m", None).expect_err("no matches");
        assert_eq!(error.code, "llm_bad_output");
        let error = match_result(&json!(3), &jobs, 10, "m", None).expect_err("scalar");
        assert_eq!(error.code, "llm_bad_output");
    }

    #[test]
    fn match_prompt_includes_job_keys_and_truncates() {
        let long = "y".repeat(1_000);
        let jobs = vec![json!({"id": "a", "title": "Rust", "description": long})];
        let profile = args(json!({"skills": ["rust"]}));
        let prompt = match_prompt(Some("# Resume"), Some(&profile), &jobs);
        assert!(prompt.contains("\"key\":\"a\""));
        assert!(prompt.contains("Rust"));
        assert!(prompt.contains("# Resume"));
        assert!(prompt.contains("Candidate profile"));
        assert!(prompt.contains("Include every job key exactly once"));
        assert!(!prompt.contains(&"y".repeat(700)));
        let empty_profile = Map::new();
        let no_resume = match_prompt(None, Some(&empty_profile), &jobs);
        assert!(no_resume.contains("(none)"));
    }

    #[test]
    fn salary_monid_result_extracts_yearly_ranges_and_related_titles() {
        let output = json!({
            "status": "success",
            "data": {
                "country": "US",
                "localSalaryAggregate": {
                    "location": {"displayLocation": "Berlin, NH"},
                    "salaries": {
                        "currency": "USD",
                        "salaries": {
                            "HOURLY": {"estimatedMin": 1.0, "estimatedMedian": 2.0, "estimatedMax": 3.0, "numDataPoints": 1},
                            "YEARLY": {"estimatedMin": 70000.0, "estimatedMedian": 81000.0, "estimatedMax": 91000.0, "mean": 81385.0, "numDataPoints": 5}
                        }
                    }
                },
                "nationalSalaryAggregate": {
                    "salaries": {
                        "currency": "USD",
                        "salaries": {
                            "YEARLY": {"estimatedMin": 81000.0, "estimatedMedian": 136000.0, "estimatedMax": 231000.0, "mean": 148000.0, "numDataPoints": 43510}
                        }
                    }
                },
                "relatedTitlesResponse": {
                    "relatedTitles": [
                        {"displayTitle": "Senior Software Engineer", "salaryMean": 103296.9, "salaryType": "YEARLY"},
                        {"displayTitle": "Junior Software Engineer", "salaryMean": 71059.9, "salaryType": "YEARLY"}
                    ]
                }
            }
        });
        let result = salary_monid_result(
            "software engineer",
            Some("Berlin"),
            &output,
            "run-1",
            Some(0.02),
        );
        assert_eq!(result["estimate"], false);
        assert_eq!(result["source"], "monid");
        assert_eq!(result["provider"], "indeed");
        assert_eq!(result["endpoint"], "/get_salary_info");
        assert_eq!(result["title"], "software engineer");
        assert_eq!(result["location"], "Berlin");
        assert_eq!(result["currency"], "USD");
        assert_eq!(result["display_location"], "Berlin, NH");
        assert_eq!(result["range"]["period"], "YEARLY");
        assert_eq!(result["range"]["median"], 81000.0);
        assert_eq!(result["range"]["min"], 70000.0);
        assert_eq!(result["range"]["data_points"], 5);
        assert_eq!(result["national"]["median"], 136000.0);
        assert_eq!(
            result["related_titles"].as_array().expect("related").len(),
            2
        );
        assert_eq!(
            result["related_titles"][0]["title"],
            "Senior Software Engineer"
        );
        assert_eq!(result["run_id"], "run-1");
        assert_eq!(result["cost_usd"], 0.02);

        let empty = salary_monid_result("x", None, &json!({}), "run-2", None);
        assert_eq!(empty["range"], Value::Null);
        assert_eq!(empty["national"], Value::Null);
        assert_eq!(empty["currency"], Value::Null);
        assert_eq!(empty["related_titles"], json!([]));
        assert_eq!(empty["location"], Value::Null);
    }

    #[test]
    fn salary_estimate_result_validates_and_fixes_ranges() {
        let llm = json!({
            "low": 90000,
            "median": 110000,
            "high": 130000,
            "currency": "EUR",
            "period": "year",
            "notes": "Rough estimate for Berlin."
        });
        let result =
            salary_estimate_result(&llm, "rust engineer", Some("Berlin"), "m", Some(0.0001))
                .expect("estimate");
        assert_eq!(result["estimate"], true);
        assert_eq!(result["source"], "llm");
        assert_eq!(result["currency"], "EUR");
        assert_eq!(result["range"]["low"], 90000.0);
        assert_eq!(result["range"]["median"], 110000.0);
        assert_eq!(result["range"]["high"], 130000.0);
        assert_eq!(result["notes"], "Rough estimate for Berlin.");
        assert_eq!(result["model"], "m");

        let reversed = json!({"low": "150000", "high": 100000});
        let result = salary_estimate_result(&reversed, "x", None, "m", None).expect("reversed");
        assert_eq!(result["range"]["low"], 100000.0);
        assert_eq!(result["range"]["high"], 150000.0);
        assert_eq!(result["range"]["median"], 125000.0);
        assert_eq!(result["currency"], "USD");
        assert_eq!(result["location"], Value::Null);

        let error = salary_estimate_result(&json!({"high": 10}), "x", None, "m", None)
            .expect_err("missing low");
        assert_eq!(error.code, "llm_bad_output");
        let error = salary_estimate_result(&json!([]), "x", None, "m", None).expect_err("array");
        assert_eq!(error.code, "llm_bad_output");
    }

    #[test]
    fn submit_package_assembles_package_and_next_step() {
        let job = args(json!({
            "id": "job-1",
            "title": "Senior Rust Engineer",
            "company": "Acme",
            "apply_url": "https://acme.example/apply/1",
            "url": "https://indeed.example/view/1"
        }));
        let profile = args(json!({
            "contact": {
                "name": "Ada Lovelace",
                "email": "ada@example.com",
                "phone": "+49 1",
                "location": "Berlin",
                "links": ["https://linkedin.example/in/ada", "https://github.com/ada"]
            },
            "preferences": {
                "title": "Rust Engineer",
                "remote": "remote",
                "salary_min": 90000,
                "industries": ["devtools"]
            },
            "work_authorization": "EU citizen"
        }));
        let package = submit_package(&job, "# Ada\nResume", Some("Dear Acme"), &profile);
        assert_eq!(package["submitted"], false);
        assert_eq!(package["attempted"], false);
        assert_eq!(package["channel"], Value::Null);
        assert_eq!(package["status"], "prepared");
        assert!(
            package["reason"]
                .as_str()
                .expect("reason")
                .contains("no apply/submit endpoint")
        );
        assert_eq!(package["to"]["company"], "Acme");
        assert_eq!(package["to"]["role"], "Senior Rust Engineer");
        assert_eq!(package["to"]["url"], "https://acme.example/apply/1");
        assert_eq!(package["to"]["email"], Value::Null);
        assert_eq!(
            package["subject"],
            "Application for Senior Rust Engineer at Acme — Ada Lovelace"
        );
        assert_eq!(package["fields"]["name"], "Ada Lovelace");
        assert_eq!(package["fields"]["email"], "ada@example.com");
        assert_eq!(package["fields"]["phone"], "+49 1");
        assert_eq!(package["fields"]["location"], "Berlin");
        assert_eq!(
            package["fields"]["links"][0],
            "https://linkedin.example/in/ada"
        );
        assert_eq!(package["fields"]["resume"], "# Ada\nResume");
        assert_eq!(package["fields"]["cover_letter"], "Dear Acme");
        assert_eq!(package["resume"], "# Ada\nResume");
        assert_eq!(package["cover_letter"], "Dear Acme");
        assert_eq!(package["answers"]["target_title"], "Rust Engineer");
        assert_eq!(package["answers"]["remote_preference"], "remote");
        assert_eq!(package["answers"]["salary_expectation"], 90000);
        assert_eq!(package["answers"]["work_authorization"], "EU citizen");
        assert!(
            package["next_step"]
                .as_str()
                .expect("next")
                .contains("https://acme.example/apply/1")
        );
        assert_eq!(package["job"]["id"], "job-1");

        // Email-only destination.
        let email_job = args(json!({
            "title": "Rust Engineer",
            "company": "Globex",
            "apply_email": "jobs@globex.example"
        }));
        let package = submit_package(&email_job, "RESUME", None, &args(json!({})));
        assert!(
            package["next_step"]
                .as_str()
                .expect("next")
                .contains("jobs@globex.example")
        );
        assert!(
            package["next_step"]
                .as_str()
                .expect("next")
                .contains("Email the application")
        );
        assert_eq!(
            package["subject"],
            "Application for Rust Engineer at Globex"
        );
        assert_eq!(package["cover_letter"], Value::Null);
        assert!(package["fields"].get("cover_letter").is_none());
        let next = package["next_step"].as_str().expect("next");
        assert!(next.contains("fields.resume"));
        assert!(!next.contains("fields.phone"));
        assert!(!next.contains("fields.cover_letter"));

        // No URL or email: careers-page instructions.
        let bare_job = args(json!({"title": "Rust Engineer", "company": "Initech"}));
        let package = submit_package(&bare_job, "RESUME", None, &args(json!({})));
        assert!(
            package["next_step"]
                .as_str()
                .expect("next")
                .contains("careers page")
        );

        // Application questions are answered from the profile when possible.
        let question_job = args(json!({
            "title": "Rust Engineer",
            "company": "Acme",
            "url": "https://acme.example/apply",
            "questions": [
                "Full name?",
                {"label": "Email address"},
                {"question": "Salary expectation"},
                "Why do you want this role?"
            ]
        }));
        let package = submit_package(&question_job, "RESUME", None, &profile);
        let questions = package["answers"]["job_questions"]
            .as_array()
            .expect("questions");
        assert_eq!(questions.len(), 4);
        assert_eq!(questions[0]["answer"], "Ada Lovelace");
        assert_eq!(questions[1]["answer"], "ada@example.com");
        assert_eq!(questions[2]["answer"], 90000);
        assert_eq!(questions[3]["answer"], Value::Null);
        assert!(
            package["next_step"]
                .as_str()
                .expect("next")
                .contains("job_questions")
        );
    }

    #[test]
    fn jobs_submit_validates_arguments_and_needs_no_keys() {
        let outcome = jobs_submit(&args(json!({
            "job": {"title": "Engineer", "company": "Acme", "url": "https://acme.example"},
            "resume": {"markdown": "# CV"},
            "profile": {"contact": {"name": "Ada"}}
        })))
        .expect("submit");
        assert!(!outcome.is_error);
        assert_eq!(outcome.usd, None);
        let envelope: Value =
            serde_json::from_slice(&opaque_bytes(&outcome).expect("bytes")).expect("json");
        assert_eq!(envelope["usage"]["measures"], json!({"calls": 1}));
        let text = envelope["content"][0]["text"].as_str().expect("text");
        let package: Value = serde_json::from_str(text).expect("package");
        assert_eq!(package["submitted"], false);
        assert_eq!(package["resume"], "# CV");
        assert_eq!(package["subject"], "Application for Engineer at Acme — Ada");

        assert_eq!(
            jobs_submit(&args(json!({"resume": "x"})))
                .expect_err("no job")
                .code,
            "invalid_request"
        );
        assert_eq!(
            jobs_submit(&args(json!({"job": {}})))
                .expect_err("no resume")
                .code,
            "invalid_request"
        );
        assert_eq!(
            jobs_submit(&args(json!({"job": {}, "resume": "x", "cover_letter": 3})))
                .expect_err("bad cover")
                .code,
            "invalid_request"
        );
        assert_eq!(
            jobs_submit(&args(json!({"job": {}, "resume": "x", "profile": []})))
                .expect_err("bad profile")
                .code,
            "invalid_request"
        );
    }
}
