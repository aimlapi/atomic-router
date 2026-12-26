//! The six `jobs_*` tools of the `jobs` combo plugin (D151): deterministic workflow
//! state, validation, composition and attribution over the declared Hirebase, Atomic
//! Mail and Jev dependencies. No model runs in this plugin; the `jobs` skill conducts
//! the conversation and writes prose.

use std::collections::BTreeMap;
use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::types::*;
use base64::Engine as _;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::profile;
use crate::resume;

pub(crate) const OPAQUE_REQUEST_SCHEMA: &str = "atomic-router.opaque.request/v1";
pub(crate) const OPAQUE_RESPONSE_SCHEMA: &str = "atomic-router.opaque.response/v1";
pub(crate) const DECISION_REQUEST_SCHEMA: &str = "atomic-router.decision.request/v1";

pub(crate) const HIREBASE_DEP: &str =
    "github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm";
pub(crate) const ATOMIC_MAIL_DEP: &str =
    "github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm";
pub(crate) const JEV_DEP: &str = "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm";

const RESUME_FILE: &str = "resume.md";
const RESUME_EMBEDDING_FILE: &str = "resume_embedding.json";
const APPLICATIONS_FILE: &str = "applications.jsonl";
const CONTACTS_PENDING_FILE: &str = "contacts_tasks.json";

const MAX_ATTACHMENT_BYTES: usize = 1024 * 1024;
const MAX_RESUME_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
const MAX_RECIPIENTS: usize = 50;
const MAX_MATCH_JOBS: usize = 8;
const DUPLICATE_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
const JEV_INPUT_RATE_PER_MILLION: f64 = 0.042;
const MAX_CONTACT_WAIT_MS: u64 = 55_000;
const DEFAULT_CONTACT_WAIT_MS: u64 = 30_000;

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn invalid(message: impl Into<String>) -> ProviderError {
    provider_error(400, "invalid_request", message)
}

fn internal(message: impl Into<String>) -> ProviderError {
    provider_error(500, "internal", message)
}

fn round_usd(value: f64) -> f64 {
    // 9 decimals keep sub-$0.0001 Jev costs exact (e.g. 615 input tokens = 0.00002583).
    (value * 1_000_000_000.0).round() / 1_000_000_000.0
}

fn plugin_label(plugin: &str) -> &str {
    if plugin == HIREBASE_DEP {
        "hirebase"
    } else if plugin == ATOMIC_MAIL_DEP {
        "atomic-mail"
    } else if plugin == JEV_DEP {
        "jev"
    } else {
        plugin
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

// ---------------------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------------------

fn empty_output() -> Value {
    json!({"type": "object", "additionalProperties": true})
}

fn jobs_profile_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["get", "set", "reset", "ingest"], "default": "get"},
            "patch": {"type": "object", "description": "Profile fields to merge (action set)."},
            "text": {"type": "string", "description": "Old resume as plain text (action ingest)."},
            "file_base64": {"type": "string", "description": "Old resume file base64, PDF/DOCX/text, max 5 MB (action ingest)."},
            "filename": {"type": "string"},
            "mime_type": {"type": "string"},
            "consent_upload": {"type": "boolean", "description": "Explicit user consent to upload the resume to Hirebase."},
            "apply": {"type": "boolean", "description": "Merge the last ingest suggestions into the profile (action set)."}
        },
        "additionalProperties": false
    })
}

fn jobs_create_resume_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["brief", "validate", "save", "get"]},
            "resume": {"type": "string"},
            "format": {"type": "string", "enum": ["markdown", "text"], "default": "markdown"},
            "job_id": {"type": "string"},
            "target_role": {"type": "string"},
            "target_company": {"type": "string"},
            "embed": {"type": "boolean", "description": "Upload the saved resume to Hirebase for an embedding (needs consent_upload:true; $0.002)."},
            "consent_upload": {"type": "boolean"}
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

fn location_filter_schema() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "city": {"type": "string"},
                "region": {"type": "string"},
                "country": {"type": "string"}
            },
            "additionalProperties": false
        },
        "description": "Structured locations (same shape as Hirebase geo_locations)."
    })
}

fn company_filters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "locations": location_filter_schema(),
            "work_arrangement": {"type": "string", "enum": ["Remote", "Hybrid", "In-Person"]},
            "seniority": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
            "industry": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
            "job_category": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
            "salary_min": {"type": "number", "minimum": 0},
            "days_ago": {"type": "integer", "minimum": 1}
        },
        "additionalProperties": false
    })
}

fn jobs_find_companies_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Natural-language or resume-summary query for Hirebase neural search."},
            "use_resume": {"type": "boolean", "description": "Match with the saved resume embedding or resume/profile summary."},
            "filters": company_filters_schema(),
            "limit": {"type": "integer", "minimum": 0, "maximum": 25, "default": 10, "description": "Max jobs to return (1-25, default 10). In estimate mode 0 returns the total match count without spending."},
            "estimate": {"type": "boolean", "description": "Free estimate only (hirebase_estimate): billable job count and USD (limit 0 returns the total match count), no spend."},
            "include_company_profiles": {"type": "boolean", "description": "Fetch Hirebase company profiles (1 company each, $0.01 per company)."}
        },
        "additionalProperties": false
    })
}

fn open_role_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "job_id": {"type": ["string", "null"]},
            "job_title": {"type": ["string", "null"]},
            "company_name": {"type": ["string", "null"]},
            "location_raw": {"type": ["string", "null"]},
            "location_type": {"type": ["string", "null"]},
            "salary_range": {"type": ["object", "null"]},
            "application_link": {"type": ["string", "null"]},
            "date_posted": {"type": ["string", "null"]},
            "description": {"type": ["string", "null"], "description": "Compact job description when the upstream record includes it (up to 6000 chars); pass the role object to jobs_match to avoid a refetch."},
            "requirements": {"type": "array", "items": {"type": "string"}}
        },
        "additionalProperties": true
    })
}

fn jobs_find_companies_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "companies": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": {"type": "string"},
                        "job_count": {"type": "integer"},
                        "open_roles": {"type": "array", "items": open_role_output()},
                        "profile": {"type": ["object", "null"]}
                    },
                    "required": ["name", "job_count", "open_roles"],
                    "additionalProperties": true
                }
            },
            "estimate": {"type": ["object", "null"]},
            "total_matches": {"type": ["integer", "null"], "description": "Total matching jobs when Hirebase knows it (estimate with limit 0, or estimate cost < limit); null when capped at limit."},
            "costs": {"type": "object"}
        },
        "required": ["companies", "costs"],
        "additionalProperties": true
    })
}

fn jobs_get_contacts_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "company": {"type": "string", "description": "Company name; resolved to an open job when job_id is omitted."},
            "company_slug": {"type": "string", "description": "Hirebase company slug; resolved to an open job when job_id is omitted."},
            "job_id": {"type": "string", "description": "Hirebase job _id to find hiring contacts for."},
            "roles": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Filter values: relationships (hiring_manager, function_leader, recruiter, hr, executive, other) or functions (recruiting, legal, hr, executive, other)."
            },
            "limit": {"type": "integer", "minimum": 1, "maximum": 10, "default": 5},
            "task_id": {"type": "string", "description": "Resume polling a pending contacts_extraction or enrich_contact task."},
            "wait_ms": {"type": "integer", "minimum": 0, "maximum": 55000, "default": 30000},
            "enrich": {"type": "boolean", "description": "Run enrich_contact (work email reveal) for the top contacts; $0.05 per email found."}
        },
        "additionalProperties": false
    })
}

fn jobs_get_contacts_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "contacts": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": {"type": ["string", "null"]},
                        "title": {"type": ["string", "null"]},
                        "company": {"type": ["string", "null"]},
                        "linkedin_url": {"type": ["string", "null"]},
                        "email": {"type": ["string", "null"]},
                        "confidence": {"type": ["number", "string", "null"]},
                        "source_urls": {"type": "array", "items": {"type": "string"}},
                        "relationship": {"type": ["string", "null"]},
                        "function": {"type": ["string", "null"]},
                        "reason": {"type": ["string", "null"]},
                        "email_status": {"type": ["string", "null"]},
                        "phone_number": {"type": ["string", "null"]}
                    },
                    "additionalProperties": true
                }
            },
            "pending": {"type": "boolean"},
            "task_id": {"type": ["string", "null"]},
            "costs": {"type": "object"}
        },
        "required": ["contacts", "pending", "costs"],
        "additionalProperties": true
    })
}

fn jobs_match_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "job_ids": {"type": "array", "items": {"type": "string"}, "description": "Hirebase job _ids to fetch (each bills 1 job, $0.005)."},
            "jobs": {"type": "array", "items": {"type": "object"}, "description": "Job objects from a previous result. Objects carrying job text (description and requirements) are used as-is; objects without job text are refetched with hirebase_get_job ($0.005 each, listed in costs and refetched_job_ids)."},
            "resume": {"type": "string", "description": "Resume text; defaults to the saved /data/resume.md."},
            "model": {"type": "string", "default": "jev-latest"},
            "include_must_haves": {"type": "boolean", "default": true}
        },
        "additionalProperties": false
    })
}

fn jobs_match_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "matches": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "job_id": {"type": "string"},
                        "score": {"type": ["number", "null"]},
                        "confidence": {"type": "number"},
                        "legend": {"type": "object"},
                        "probabilities": {"type": "object"},
                        "must_haves": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "requirement": {"type": "string"},
                                    "probability": {"type": ["number", "null"]}
                                },
                                "required": ["requirement", "probability"]
                            }
                        },
                        "rank": {"type": "integer"}
                    },
                    "required": ["job_id", "score", "confidence", "must_haves", "rank"]
                }
            },
            "model": {"type": "string"},
            "usage": {"type": ["object", "null"]},
            "costs": {"type": "object"}
        },
        "required": ["matches", "model", "costs"],
        "additionalProperties": true
    })
}

fn jobs_send_resume_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "to": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
            "subject": {"type": "string"},
            "body": {"type": "string"},
            "attachment": {
                "oneOf": [
                    {
                        "type": "object",
                        "properties": {
                            "filename": {"type": "string"},
                            "content_type": {"type": "string"},
                            "data_base64": {"type": "string"}
                        },
                        "required": ["filename", "data_base64"],
                        "additionalProperties": false
                    },
                    {
                        "type": "object",
                        "properties": {
                            "resume": {"type": "boolean"},
                            "format": {"type": "string", "enum": ["markdown", "text"], "default": "markdown"}
                        },
                        "required": ["resume"],
                        "additionalProperties": false
                    }
                ]
            },
            "confirm": {"type": "boolean", "description": "false/omitted returns the exact preview and its preview_hash; true sends only with the matching preview_hash from that preview."},
            "preview_hash": {"type": "string", "description": "The preview_hash returned by the non-confirm preview call; required when confirm is true and must match the exact to/subject/body/attachment/job_id/company."},
            "job_id": {"type": "string"},
            "company": {"type": "string"},
            "resend": {"type": "boolean", "description": "Allow a duplicate send within 24 hours."},
            "reply_to": {"type": "string"}
        },
        "required": ["to", "subject", "body"],
        "additionalProperties": false
    })
}

fn jobs_send_resume_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "sent": {"type": "boolean"},
            "needs_confirmation": {"type": "boolean"},
            "preview_hash": {"type": ["string", "null"]},
            "warnings": {"type": "array", "items": {"type": "string"}},
            "to": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
            "subject": {"type": "string"},
            "message_id": {"type": ["string", "null"]},
            "result": {},
            "preview": {"type": ["object", "null"]},
            "costs": {"type": "object"}
        },
        "additionalProperties": true
    })
}

struct EntrySpec {
    name: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    input_schema: fn() -> Value,
    output_schema: fn() -> Value,
}

const ENTRY_SPECS: &[EntrySpec] = &[
    EntrySpec {
        name: "jobs_profile",
        description: "Read, update, reset or ingest the job-hunt profile (/data/profile.json): get returns {profile, complete, missing[], next_question} (links is optional and never missing); set type-checks and shallow-merges patch (unknown/bad values 400 invalid_request; seniority Entry/Junior/Mid/Senior/Executive, work_arrangement Remote/Hybrid/In-Person, salary_floor a number >= 0) or merges ingest suggestions with apply:true; reset clears; ingest parses an old resume (text or file_base64+filename+mime_type, PDF/DOCX/text <= 5 MB) through Hirebase hirebase_embed_resume ($0.002; requires consent_upload:true because the resume is uploaded to Hirebase) and returns {parsed, applied:false}. On a Free plan (0 resume embeds) a text resume is parsed locally into {parsed, applied:false, note} without uploading; a file ingest returns an actionable error suggesting jobs_profile set.",
        tags: &["jobs", "profile", "interview", "tools"],
        input_schema: jobs_profile_input,
        output_schema: empty_output,
    },
    EntrySpec {
        name: "jobs_create_resume",
        description: "Deterministic resume helper: brief returns the profile, target, required sections and anti-slop checklist (the agent writes the prose); validate checks headings, banned cliches, first-person pronouns, bullets over ~220 chars, [MISSING: ...] markers, dates and at least one quantified achievement and returns {ok, warnings[]}; save validates then stores /data/resume.md (and /data/resumes/<job_id>.md) atomically; get returns the saved text; embed:true with consent_upload:true calls hirebase_embed_resume ($0.002, uploads to Hirebase).",
        tags: &["jobs", "resume", "tools"],
        input_schema: jobs_create_resume_input,
        output_schema: empty_output,
    },
    EntrySpec {
        name: "jobs_find_companies",
        description: "Find companies hiring with open roles for the candidate, grouped by company. estimate:true calls free hirebase_estimate and returns {estimate, total_matches} without spending; limit 0 in estimate mode returns the total match count in total_matches/estimate.matching_jobs. Otherwise limit is 1-25 and each job returned costs 1 Hirebase job ($0.005), via hirebase_neural_search with query or the saved resume/profile (use_resume, reuses the saved embedding when present) plus lexical filters, or hirebase_search_jobs with filters only. Each open_role carries job_id, job_title, company_name, location_raw, location_type, salary_range, application_link, date_posted plus compact description and requirements when the upstream record has them (pass the role object to jobs_match to avoid a refetch). include_company_profiles fetches hirebase_search_companies ($0.01 per company). Returns {companies:[{name, job_count, open_roles[]}], estimate?, total_matches?, costs}.",
        tags: &["jobs", "companies", "search", "tools"],
        input_schema: jobs_find_companies_input,
        output_schema: jobs_find_companies_output,
    },
    EntrySpec {
        name: "jobs_get_contacts",
        description: "Find likely hiring contacts behind a job posting (Hirebase Hiring Manager API via hirebase_contacts: POST /v2/jobs/contacts, task_type contacts_extraction) and poll hirebase_task_status inside wait_ms; if still running returns {pending:true, task_id} and a later call with task_id resumes. Provide job_id, or company/company_slug to resolve an open job first. roles filters relationships/functions; limit 1-10; enrich:true runs enrich_contact (work email reveal) per top contact via hirebase_contacts with linkedin_url. Hiring Manager: Free 5 free lookups, then included runs or $0.30 per run that finds a contact; email reveal $0.05, phone $0.40; nothing charged when nothing is found. Returns {contacts, pending, task_id?, costs}.",
        tags: &["jobs", "contacts", "tools"],
        input_schema: jobs_get_contacts_input,
        output_schema: jobs_get_contacts_output,
    },
    EntrySpec {
        name: "jobs_match",
        description: "Score the resume against 1-8 jobs with one Jev decision call (call-plugin decision surface, model default jev-latest): per job a score question fit_<job_id> (0 no fit .. 4 excellent) and up to 4 noul questions must_<job_id>_<n> (resume satisfies requirement?). job_ids are fetched with hirebase_get_job ($0.005 each); jobs objects from a previous result are used as-is when they carry job text (description and requirements) and refetched with hirebase_get_job ($0.005 each, listed in costs and refetched_job_ids) when they lack it, so both paths score the same job text. Returns {matches sorted by score then confidence with rank, must_haves, model, usage, refetched_job_ids, costs}. The resume and job text leave the machine to TypeSafe (Jev): about $0.042/Mtok input, typically < $0.001 per batch.",
        tags: &["jobs", "match", "decision", "tools"],
        input_schema: jobs_match_input,
        output_schema: jobs_match_output,
    },
    EntrySpec {
        name: "jobs_send_resume",
        description: "Send an application email through Atomic Mail (mail_send_email). Recipients (to, reply_to) must be valid local@domain.tld addresses (400 invalid_request otherwise). Without confirm:true nothing is sent: returns a normal (is_error:false) confirmation result {sent:false, needs_confirmation:true, preview:{to, subject, body, attachment{filename, bytes}|null, resume_hash, job_id?}, warnings:[...], message} and asks to show it and call again with confirm:true; a preview without an attachment carries a warning. With confirm:true checks /data/applications.jsonl for the same (job_id|company, to, resume_hash) within 24 h (is_error:true with the previous send unless resend:true), calls mail_send_email with optional attachment (explicit filename/content_type/data_base64 or resume:true with format markdown|text, max 1 MB, <= 50 recipients) and appends the send to /data/applications.jsonl. Returns {sent:true, to, subject, message_id?, result}.",
        tags: &["jobs", "mail", "apply", "tools"],
        input_schema: jobs_send_resume_input,
        output_schema: jobs_send_resume_output,
    },
];

pub(crate) fn entries() -> Vec<Entry> {
    ENTRY_SPECS
        .iter()
        .map(|spec| Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: spec.name.to_string(),
                description: spec.description.to_string(),
                input_schema: (spec.input_schema)().to_string(),
                output_schema: Some((spec.output_schema)().to_string()),
                tags: spec.tags.iter().map(|tag| (*tag).to_string()).collect(),
                price: Price {
                    currency: "USD".to_string(),
                    rules: vec![PriceRule {
                        measure: "calls".to_string(),
                        rate: 0.0,
                        per: 1.0,
                    }],
                },
                timeout_ms: None,
            },
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn tool_names() -> Vec<&'static str> {
    ENTRY_SPECS.iter().map(|spec| spec.name).collect()
}

// ---------------------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------------------

fn string_arg(args: &Map<String, Value>, key: &str) -> Result<Option<String>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

fn nonempty_string_arg(
    args: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ProviderError> {
    Ok(string_arg(args, key)?
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty()))
}

fn required_string(args: &Map<String, Value>, key: &str) -> Result<String, ProviderError> {
    nonempty_string_arg(args, key)?.ok_or_else(|| {
        invalid(format!(
            "`{key}` is required and must be a non-empty string"
        ))
    })
}

/// Like `required_string` but keeps the text verbatim (resume and email body bytes).
fn required_raw_string(args: &Map<String, Value>, key: &str) -> Result<String, ProviderError> {
    match args.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        Some(Value::String(_)) | None | Some(Value::Null) => Err(invalid(format!(
            "`{key}` is required and must be a non-empty string"
        ))),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

fn raw_string_arg(args: &Map<String, Value>, key: &str) -> Result<Option<String>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
        Some(Value::String(_)) => Ok(None),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

fn bool_arg(args: &Map<String, Value>, key: &str, default: bool) -> Result<bool, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(invalid(format!("`{key}` must be a boolean"))),
    }
}

fn u64_arg(
    args: &Map<String, Value>,
    key: &str,
    min: u64,
    max: u64,
    default: u64,
) -> Result<u64, ProviderError> {
    let value = match args.get(key) {
        None | Some(Value::Null) => return Ok(default),
        Some(value) => value
            .as_u64()
            .ok_or_else(|| invalid(format!("`{key}` must be an integer")))?,
    };
    if value < min || value > max {
        return Err(invalid(format!("`{key}` must be between {min} and {max}")));
    }
    Ok(value)
}

fn string_list_arg(
    args: &Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(invalid(format!("`{key}` must be an array of strings")));
                };
                out.push(text.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(invalid(format!("`{key}` must be an array of strings"))),
    }
}

// ---------------------------------------------------------------------------------------
// Dependency calls and costs
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct ToolOutcome {
    pub value: Value,
    pub is_error: bool,
}

impl ToolOutcome {
    pub(crate) fn ok(value: Value) -> ToolOutcome {
        ToolOutcome {
            value,
            is_error: false,
        }
    }

    pub(crate) fn error(value: Value) -> ToolOutcome {
        ToolOutcome {
            value,
            is_error: true,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DependencyResponse {
    pub value: Value,
    pub is_error: bool,
    pub usd: f64,
}

/// Parses an `atomic-router.opaque.response/v1` envelope from a dependency and extracts the
/// first text block's JSON (when it is JSON).
pub(crate) fn parse_opaque_response(bytes: &[u8]) -> Result<DependencyResponse, ProviderError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|error| {
        provider_error(
            502,
            "dependency_error",
            format!("dependency response is not JSON: {error}"),
        )
    })?;
    if value.get("schema").and_then(Value::as_str) != Some(OPAQUE_RESPONSE_SCHEMA) {
        return Err(provider_error(
            502,
            "dependency_error",
            "dependency response schema mismatch",
        ));
    }
    let is_error = value
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let usd = value
        .get("usage")
        .and_then(|usage| usage.get("measures"))
        .and_then(|measures| measures.get("usd"))
        .and_then(Value::as_f64)
        .filter(|usd| usd.is_finite() && *usd >= 0.0)
        .unwrap_or(0.0);
    let payload = value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|blocks| {
            blocks.iter().find_map(|block| {
                let text = block.get("text").and_then(Value::as_str)?;
                Some(match serde_json::from_str::<Value>(text) {
                    Ok(parsed) => parsed,
                    Err(_) => Value::String(text.to_string()),
                })
            })
        })
        .unwrap_or(Value::Null);
    Ok(DependencyResponse {
        value: payload,
        is_error,
        usd,
    })
}

#[allow(async_fn_in_trait)]
pub(crate) trait Deps {
    fn now_ms(&self) -> u64;
    async fn sleep_ms(&self, ms: u64);
    async fn call_tool(
        &self,
        plugin: &str,
        entry: &str,
        arguments: Value,
    ) -> Result<DependencyResponse, ProviderError>;
    async fn call_decision(
        &self,
        plugin: &str,
        model: &str,
        payload: Value,
    ) -> Result<Value, ProviderError>;
}

#[derive(Debug, Default)]
struct Costs {
    total_usd: f64,
    items: Vec<Value>,
    note: Option<String>,
}

impl Costs {
    fn add_tool(&mut self, plugin: &str, entry: &str, usd: f64) {
        let usd = if usd.is_finite() && usd >= 0.0 {
            round_usd(usd)
        } else {
            0.0
        };
        self.total_usd += usd;
        self.items.push(json!({
            "plugin": plugin_label(plugin),
            "entry": entry,
            "usd": usd,
        }));
    }

    fn add_jev_estimate(&mut self, model: &str, input_tokens: u64) {
        let usd = round_usd(input_tokens as f64 * JEV_INPUT_RATE_PER_MILLION / 1_000_000.0);
        self.total_usd += usd;
        self.items.push(json!({
            "plugin": "jev",
            "model": model,
            "input_tokens": input_tokens,
            "usd": usd,
            "estimated": true,
        }));
    }

    fn add_note(&mut self, note: impl Into<String>) {
        self.note = Some(note.into());
    }

    fn to_value(&self) -> Value {
        let mut out = json!({
            "total_usd": round_usd(self.total_usd),
            "items": self.items,
        });
        if let Some(note) = &self.note
            && let Some(map) = out.as_object_mut()
        {
            map.insert("note".to_string(), Value::String(note.clone()));
        }
        out
    }
}

// ---------------------------------------------------------------------------------------
// Data files
// ---------------------------------------------------------------------------------------

fn read_data_file(dir: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(file)).ok()
}

fn ensure_dir(dir: &Path) -> Result<(), ProviderError> {
    crate::fsutil::ensure_private_dir(dir)
}

fn write_bytes_atomic(dir: &Path, file: &str, bytes: &[u8]) -> Result<(), ProviderError> {
    crate::fsutil::write_bytes_atomic(dir, file, bytes)
}

fn safe_job_id(job_id: &str) -> Result<String, ProviderError> {
    let clean = job_id.trim();
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.chars().count() > 128
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(invalid(
            "`job_id` must be 1-128 of [A-Za-z0-9._-] to name a saved resume",
        ));
    }
    Ok(clean.to_string())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn consent_prompt() -> ToolOutcome {
    ToolOutcome::error(json!({
        "error": "consent_required",
        "message": "Your resume text or file will be uploaded to and stored at Hirebase (a third party) to parse it and create an embedding; if the embed is unavailable for your plan, plain text is parsed locally instead. Ask the user for explicit permission, then call again with consent_upload:true."
    }))
}

fn embed_help_message(original: &str) -> String {
    format!(
        "Hirebase's Free plan includes 0 resume embeds (meter m_resume_embeds), so hirebase_embed_resume ($0.002) needs pay-as-you-go balance: top up at https://api.hirebase.org/v2/billing/portal and retry with consent_upload:true. Alternatively fill the profile directly with jobs_profile {{\"action\":\"set\",\"patch\":{{...}}}}; `ingest` with `text` parses a plain-text resume locally when the embed is unavailable. Original error: {original}"
    )
}

fn embed_failure_outcome(
    dir: &Path,
    text: Option<&str>,
    status: u16,
    code: &str,
    message: &str,
    costs: &Costs,
) -> Result<ToolOutcome, ProviderError> {
    let original = if message.trim().is_empty() {
        code.to_string()
    } else {
        format!("{code}: {message}")
    };
    let help = embed_help_message(&original);
    if let Some(resume_text) = text {
        let suggestions = profile::suggestions_from_text(resume_text);
        profile::save_suggestions(dir, &suggestions)?;
        return Ok(ToolOutcome::ok(json!({
            "parsed": suggestions,
            "applied": false,
            "parsed_locally": true,
            "uploaded": false,
            "note": format!("Hirebase resume embed is unavailable, so the text was parsed locally without uploading. Review `parsed` and call jobs_profile {{\"action\":\"set\",\"apply\":true}}, or retry ingest after topping up: {help}"),
            "embed_error": {"status": status, "code": code, "message": message},
            "costs": costs.to_value(),
        })));
    }
    Ok(ToolOutcome::error(json!({
        "error": "embed_failed",
        "code": code,
        "status": status,
        "message": help,
        "hint": help,
        "alternative": "jobs_profile {\"action\":\"set\",\"patch\":{...}}",
        "parsed": null,
        "applied": false,
        "note": "No PDF/DOCX parser is bundled; fill the profile with jobs_profile set, or retry ingest after topping up Hirebase.",
        "embed_error": {"status": status, "code": code, "message": message},
        "costs": costs.to_value(),
    })))
}

// ---------------------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------------------

pub(crate) async fn dispatch<D: Deps>(
    deps: &D,
    dir: &Path,
    entry: &str,
    args: Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    match entry {
        "jobs_profile" => jobs_profile(deps, dir, &args).await,
        "jobs_create_resume" => jobs_create_resume(deps, dir, &args).await,
        "jobs_find_companies" => jobs_find_companies(deps, dir, &args).await,
        "jobs_get_contacts" => jobs_get_contacts(deps, dir, &args).await,
        "jobs_match" => jobs_match(deps, dir, &args).await,
        "jobs_send_resume" => jobs_send_resume(deps, dir, &args).await,
        other => Err(invalid(format!("unknown jobs tool `{other}`"))),
    }
}

pub(crate) fn opaque_response(outcome: &ToolOutcome) -> Result<Vec<u8>, ProviderError> {
    let text = serde_json::to_string(&outcome.value).unwrap_or_else(|_| "null".to_string());
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": [{"type": "text", "text": text}],
        "is_error": outcome.is_error,
        "usage": {"measures": {"calls": 1}},
    });
    serde_json::to_vec(&out).map_err(|error| internal(format!("serialize response: {error}")))
}

// ---------------------------------------------------------------------------------------
// jobs_profile
// ---------------------------------------------------------------------------------------

async fn jobs_profile<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let action = nonempty_string_arg(args, "action")?.unwrap_or_else(|| "get".to_string());
    match action.as_str() {
        "get" => Ok(ToolOutcome::ok(profile::profile_view(
            &profile::load_profile(dir),
        ))),
        "reset" => {
            profile::clear_profile(dir)?;
            profile::clear_suggestions(dir)?;
            Ok(ToolOutcome::ok(profile::profile_view(
                &profile::empty_profile(),
            )))
        }
        "set" => {
            let apply = bool_arg(args, "apply", false)?;
            let patch = match args.get("patch") {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map.clone()),
                Some(_) => return Err(invalid("`patch` must be an object")),
            };
            if !apply && patch.is_none() {
                return Err(invalid(
                    "`patch` is required for action set unless apply is true",
                ));
            }
            let mut profile = profile::load_profile(dir);
            if apply {
                let suggestions = profile::load_suggestions(dir).ok_or_else(|| {
                    invalid("no pending profile suggestions to apply; run action ingest first")
                })?;
                let suggestions_map = suggestions
                    .as_object()
                    .ok_or_else(|| internal("stored profile suggestions are not an object"))?;
                profile::validate_patch(suggestions_map)?;
                profile::merge_profile(&mut profile, suggestions_map);
            }
            if let Some(patch) = patch {
                profile::validate_patch(&patch)?;
                profile::merge_profile(&mut profile, &patch);
            }
            profile::save_profile(dir, &profile)?;
            if apply {
                profile::clear_suggestions(dir)?;
            }
            Ok(ToolOutcome::ok(profile::profile_view(&profile)))
        }
        "ingest" => {
            if !bool_arg(args, "consent_upload", false)? {
                return Ok(consent_prompt());
            }
            let text = raw_string_arg(args, "text")?;
            let file_base64 = nonempty_string_arg(args, "file_base64")?;
            if text.is_some() && file_base64.is_some() {
                return Err(invalid("send either `text` or `file_base64`, not both"));
            }
            let mut dep_args = Map::new();
            match (text, file_base64) {
                (Some(text), None) => {
                    dep_args.insert("text".to_string(), Value::String(text));
                }
                (None, Some(base64)) => {
                    let filename = required_string(args, "filename")?;
                    let mime_type = required_string(args, "mime_type")?;
                    if !matches!(
                        mime_type.as_str(),
                        "application/pdf"
                            | "application/msword"
                            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                            | "text/plain"
                            | "text/markdown"
                            | "text/html"
                    ) {
                        return Err(invalid(
                            "`mime_type` must be application/pdf, a DOC/DOCX type or text/plain|markdown|html",
                        ));
                    }
                    let decoded = base64::engine::general_purpose::STANDARD
                        .decode(base64.split_whitespace().collect::<String>())
                        .map_err(|error| {
                            invalid(format!("`file_base64` is not valid base64: {error}"))
                        })?;
                    if decoded.len() > MAX_RESUME_UPLOAD_BYTES {
                        return Err(invalid("resume file exceeds the 5 MB ingest limit"));
                    }
                    dep_args.insert("file_base64".to_string(), Value::String(base64));
                    dep_args.insert("filename".to_string(), Value::String(filename));
                    dep_args.insert("mime_type".to_string(), Value::String(mime_type));
                }
                (None, None) => {
                    return Err(invalid(
                        "`text` or (`file_base64` + `filename` + `mime_type`) is required for action ingest",
                    ));
                }
                (Some(_), Some(_)) => unreachable!(),
            }
            let mut costs = Costs::default();
            let response = match deps
                .call_tool(
                    HIREBASE_DEP,
                    "hirebase_embed_resume",
                    Value::Object(dep_args.clone()),
                )
                .await
            {
                Ok(response) => {
                    costs.add_tool(HIREBASE_DEP, "hirebase_embed_resume", response.usd);
                    if response.is_error {
                        let code = response
                            .value
                            .get("error")
                            .and_then(|error| error.get("code"))
                            .or_else(|| response.value.get("code"))
                            .and_then(Value::as_str)
                            .unwrap_or("embed_failed");
                        let message = response
                            .value
                            .get("error")
                            .and_then(|error| error.get("message"))
                            .or_else(|| response.value.get("message"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| response.value.to_string());
                        return embed_failure_outcome(
                            dir,
                            dep_args.get("text").and_then(Value::as_str),
                            502,
                            code,
                            &message,
                            &costs,
                        );
                    }
                    response
                }
                Err(error) => {
                    return embed_failure_outcome(
                        dir,
                        dep_args.get("text").and_then(Value::as_str),
                        error.status,
                        &error.code,
                        &error.message,
                        &costs,
                    );
                }
            };
            let suggestions = profile::suggestions_from_embed(&response.value);
            profile::save_suggestions(dir, &suggestions)?;
            Ok(ToolOutcome::ok(json!({
                "parsed": suggestions,
                "applied": false,
                "costs": costs.to_value(),
            })))
        }
        other => Err(invalid(format!(
            "unknown action `{other}` (get, set, reset, ingest)"
        ))),
    }
}

// ---------------------------------------------------------------------------------------
// jobs_create_resume
// ---------------------------------------------------------------------------------------

async fn jobs_create_resume<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let action = required_string(args, "action")?;
    let format = nonempty_string_arg(args, "format")?.unwrap_or_else(|| "markdown".to_string());
    if !matches!(format.as_str(), "markdown" | "text") {
        return Err(invalid("`format` must be markdown or text"));
    }
    let job_id = nonempty_string_arg(args, "job_id")?;
    let target_role = nonempty_string_arg(args, "target_role")?;
    let target_company = nonempty_string_arg(args, "target_company")?;
    match action.as_str() {
        "brief" => Ok(ToolOutcome::ok(resume::brief(
            &profile::load_profile(dir),
            &format,
            target_role.as_deref(),
            target_company.as_deref(),
            job_id.as_deref(),
        ))),
        "validate" => {
            let text = required_raw_string(args, "resume")?;
            let warnings = resume::validate_resume(&text);
            let ok = warnings.is_empty();
            Ok(ToolOutcome::ok(json!({
                "ok": ok,
                "warnings": warnings.iter().map(resume::Warning::to_value).collect::<Vec<_>>(),
            })))
        }
        "save" => {
            let text = required_raw_string(args, "resume")?;
            let warnings = resume::validate_resume(&text);
            if !warnings.is_empty() {
                return Ok(ToolOutcome::error(json!({
                    "ok": false,
                    "warnings": warnings.iter().map(resume::Warning::to_value).collect::<Vec<_>>(),
                    "saved": false,
                })));
            }
            let embed = bool_arg(args, "embed", false)?;
            if embed && !bool_arg(args, "consent_upload", false)? {
                return Ok(consent_prompt());
            }
            write_bytes_atomic(dir, RESUME_FILE, text.as_bytes())?;
            let mut job_path = None;
            if let Some(job_id) = &job_id {
                let safe = safe_job_id(job_id)?;
                let relative = format!("resumes/{safe}.md");
                write_bytes_atomic(dir, &relative, text.as_bytes())?;
                job_path = Some(format!("/data/{relative}"));
            }
            let mut out = json!({
                "ok": true,
                "warnings": [],
                "saved": true,
                "path": "/data/resume.md",
                "warnings_count": 0,
            });
            if let Some(job_path) = job_path {
                out["job_path"] = Value::String(job_path);
            }
            let mut costs = Costs::default();
            let mut embedded = false;
            if embed {
                let embed_note = |code: &str, message: &str| {
                    format!(
                        "Resume saved, but Hirebase resume embed is unavailable ({code}: {message}). {}",
                        embed_help_message("")
                    )
                };
                let response = match deps
                    .call_tool(HIREBASE_DEP, "hirebase_embed_resume", json!({"text": text}))
                    .await
                {
                    Ok(response) => {
                        costs.add_tool(HIREBASE_DEP, "hirebase_embed_resume", response.usd);
                        if response.is_error {
                            let code = response
                                .value
                                .get("error")
                                .and_then(|error| error.get("code"))
                                .or_else(|| response.value.get("code"))
                                .and_then(Value::as_str)
                                .unwrap_or("embed_failed");
                            let message = response
                                .value
                                .get("error")
                                .and_then(|error| error.get("message"))
                                .or_else(|| response.value.get("message"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| response.value.to_string());
                            out["embedded"] = Value::Bool(false);
                            out["embed_error"] = json!({"code": code, "message": message});
                            out["note"] = Value::String(embed_note(code, &message));
                            out["costs"] = costs.to_value();
                            return Ok(ToolOutcome::ok(out));
                        }
                        response
                    }
                    Err(error) => {
                        out["embedded"] = Value::Bool(false);
                        out["embed_error"] = json!({"status": error.status, "code": error.code, "message": error.message});
                        out["note"] = Value::String(embed_note(&error.code, &error.message));
                        out["costs"] = costs.to_value();
                        return Ok(ToolOutcome::ok(out));
                    }
                };
                let embedding = response
                    .value
                    .get("embedding")
                    .cloned()
                    .unwrap_or(Value::Null);
                write_bytes_atomic(
                    dir,
                    RESUME_EMBEDDING_FILE,
                    &serde_json::to_vec(&json!({"embedding": embedding}))
                        .map_err(|error| internal(format!("serialize embedding: {error}")))?,
                )?;
                embedded = true;
            }
            if embed {
                out["embedded"] = Value::Bool(embedded);
                out["costs"] = costs.to_value();
            }
            Ok(ToolOutcome::ok(out))
        }
        "get" => match read_data_file(dir, RESUME_FILE) {
            Some(text) => Ok(ToolOutcome::ok(json!({
                "resume": text,
                "saved": true,
                "bytes": text.len(),
            }))),
            None => Ok(ToolOutcome::ok(json!({"resume": null, "saved": false}))),
        },
        other => Err(invalid(format!(
            "unknown action `{other}` (brief, validate, save, get)"
        ))),
    }
}

// ---------------------------------------------------------------------------------------
// jobs_find_companies
// ---------------------------------------------------------------------------------------

fn seniority_canonical(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "entry" | "entry-level" | "entry level" => Some("Entry"),
        "junior" => Some("Junior"),
        "mid" | "mid-level" | "mid level" => Some("Mid"),
        "senior" => Some("Senior"),
        "executive" => Some("Executive"),
        _ => None,
    }
}

fn work_arrangement_canonical(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "remote" => Some("Remote"),
        "hybrid" => Some("Hybrid"),
        "in-person" | "in person" | "onsite" | "on-site" => Some("In-Person"),
        _ => None,
    }
}

/// Maps the plugin's `filters` object onto Hirebase search/estimate arguments (D151).
fn company_filter_args(args: &Map<String, Value>) -> Result<Map<String, Value>, ProviderError> {
    let mut out = Map::new();
    let Some(filters) = args.get("filters") else {
        return Ok(out);
    };
    if filters.is_null() {
        return Ok(out);
    }
    let Some(filters) = filters.as_object() else {
        return Err(invalid("`filters` must be an object"));
    };
    for (key, value) in filters {
        match key.as_str() {
            "locations" => {
                if value.is_null() {
                    continue;
                }
                let Some(items) = value.as_array() else {
                    return Err(invalid(
                        "`filters.locations` must be an array of {city?, region?, country?} objects",
                    ));
                };
                let mut geo = Vec::with_capacity(items.len());
                for item in items {
                    let Some(location) = item.as_object() else {
                        return Err(invalid(
                            "`filters.locations` items must be {city?, region?, country?} objects",
                        ));
                    };
                    let mut clean = Map::new();
                    for field in ["city", "region", "country"] {
                        match location.get(field) {
                            None | Some(Value::Null) => {}
                            Some(Value::String(text)) if !text.trim().is_empty() => {
                                clean.insert(field.to_string(), json!(text.trim()));
                            }
                            Some(_) => {
                                return Err(invalid(format!(
                                    "`filters.locations[].{field}` must be a non-empty string"
                                )));
                            }
                        }
                    }
                    for field in location.keys() {
                        if !matches!(field.as_str(), "city" | "region" | "country") {
                            return Err(invalid(format!(
                                "unknown `filters.locations` field `{field}`"
                            )));
                        }
                    }
                    if clean.is_empty() {
                        return Err(invalid(
                            "`filters.locations` items need at least one of city, region, country",
                        ));
                    }
                    geo.push(Value::Object(clean));
                }
                if !geo.is_empty() {
                    out.insert("geo_locations".to_string(), Value::Array(geo));
                }
            }
            "work_arrangement" => {
                if value.is_null() {
                    continue;
                }
                let Some(text) = value.as_str() else {
                    return Err(invalid("`filters.work_arrangement` must be a string"));
                };
                let canonical = work_arrangement_canonical(text).ok_or_else(|| {
                    invalid("`filters.work_arrangement` must be Remote, Hybrid or In-Person")
                })?;
                out.insert("location_types".to_string(), json!([canonical]));
            }
            "seniority" => {
                if value.is_null() {
                    continue;
                }
                let raw: Vec<String> = match value {
                    Value::String(text) => vec![text.clone()],
                    Value::Array(items) => {
                        let mut out = Vec::with_capacity(items.len());
                        for item in items {
                            let Some(text) = item.as_str() else {
                                return Err(invalid(
                                    "`filters.seniority` must be a string or array of strings",
                                ));
                            };
                            out.push(text.to_string());
                        }
                        out
                    }
                    _ => {
                        return Err(invalid(
                            "`filters.seniority` must be a string or array of strings",
                        ));
                    }
                };
                let mut mapped = Vec::with_capacity(raw.len());
                for item in raw {
                    let canonical = seniority_canonical(&item).ok_or_else(|| {
                        invalid(format!(
                            "`filters.seniority` value `{item}` must be Entry, Junior, Mid, Senior or Executive"
                        ))
                    })?;
                    mapped.push(json!(canonical));
                }
                if !mapped.is_empty() {
                    out.insert("experience".to_string(), Value::Array(mapped));
                }
            }
            "industry" | "job_category" => {
                if value.is_null() {
                    continue;
                }
                match value {
                    Value::String(text) if !text.trim().is_empty() => {
                        let field = if key == "industry" {
                            "industry"
                        } else {
                            "job_category"
                        };
                        out.insert(field.to_string(), json!([text.trim()]));
                    }
                    Value::Array(_) => {
                        let items = string_list_arg(filters, key)?
                            .unwrap_or_default()
                            .into_iter()
                            .map(|text| text.trim().to_string())
                            .filter(|text| !text.is_empty())
                            .collect::<Vec<_>>();
                        if !items.is_empty() {
                            let field = if key == "industry" {
                                "industry"
                            } else {
                                "job_category"
                            };
                            out.insert(field.to_string(), json!(items));
                        }
                    }
                    _ => {
                        return Err(invalid(format!(
                            "`filters.{key}` must be a non-empty string or array of strings"
                        )));
                    }
                }
            }
            "salary_min" => {
                if value.is_null() {
                    continue;
                }
                let Some(number) = value.as_f64() else {
                    return Err(invalid("`filters.salary_min` must be a number"));
                };
                if !number.is_finite() || number < 0.0 {
                    return Err(invalid("`filters.salary_min` must be >= 0"));
                }
                out.insert(
                    "salary".to_string(),
                    json!({"min": if number.fract() == 0.0 {
                        json!(number as i64)
                    } else {
                        json!(number)
                    }}),
                );
            }
            "days_ago" => {
                if value.is_null() {
                    continue;
                }
                let Some(days) = value.as_u64() else {
                    return Err(invalid("`filters.days_ago` must be a positive integer"));
                };
                if days == 0 {
                    return Err(invalid("`filters.days_ago` must be >= 1"));
                }
                out.insert("days_ago".to_string(), json!(days));
            }
            other => {
                return Err(invalid(format!("unknown `filters` field `{other}`")));
            }
        }
    }
    Ok(out)
}

fn optional_field(job: &Value, keys: &[&str]) -> Value {
    for key in keys {
        if let Some(value) = job.get(*key)
            && !value.is_null()
        {
            return value.clone();
        }
    }
    Value::Null
}

const MATCH_DESCRIPTION_CHARS: usize = 6_000;

/// The job text used for matching: `description` first (the same cleaned summary a
/// search result carries), then `description_markdown`, then `description_raw` (D206).
fn job_description(job: &Value) -> String {
    for key in ["description", "description_markdown", "description_raw"] {
        if let Some(text) = job
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
        {
            return text.to_string();
        }
    }
    String::new()
}

fn open_role(job: &Value) -> Value {
    let description = job_description(job);
    json!({
        "job_id": optional_field(job, &["_id", "job_id", "id"]),
        "job_title": optional_field(job, &["job_title", "title"]),
        "company_name": optional_field(job, &["company_name", "company"]),
        "location_raw": optional_field(job, &["location_raw"]),
        "location_type": optional_field(job, &["location_type"]),
        "salary_range": optional_field(job, &["salary_range"]),
        "application_link": optional_field(job, &["application_link"]),
        "date_posted": optional_field(job, &["date_posted"]),
        "description": if description.trim().is_empty() {
            Value::Null
        } else {
            Value::String(truncate_chars(&description, MATCH_DESCRIPTION_CHARS))
        },
        "requirements": job_requirements(job),
    })
}

/// Groups Hirebase job records by company (D151).
pub(crate) fn group_companies(jobs: &[Value]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for job in jobs {
        let name = job
            .get("company_name")
            .or_else(|| job.get("company"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Unknown")
            .to_string();
        if !groups.contains_key(&name) {
            order.push(name.clone());
        }
        groups.entry(name).or_default().push(open_role(job));
    }
    let mut out: Vec<Value> = order
        .into_iter()
        .map(|name| {
            let roles = groups.remove(&name).unwrap_or_default();
            json!({
                "name": name,
                "job_count": roles.len(),
                "open_roles": roles,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        let count_a = a["job_count"].as_u64().unwrap_or(0);
        let count_b = b["job_count"].as_u64().unwrap_or(0);
        count_b
            .cmp(&count_a)
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    out
}

async fn jobs_find_companies<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let estimate = bool_arg(args, "estimate", false)?;
    let (min_limit, max_limit) = if estimate { (0, 25) } else { (1, 25) };
    let limit = u64_arg(args, "limit", min_limit, max_limit, 10)?;
    if !estimate && limit == 0 {
        return Err(invalid(
            "`limit` must be between 1 and 25 (0 is allowed only with estimate:true)",
        ));
    }
    let include_profiles = bool_arg(args, "include_company_profiles", false)?;
    let use_resume = bool_arg(args, "use_resume", false)?;
    let query = nonempty_string_arg(args, "query")?;
    let mut filters = company_filter_args(args)?;
    filters.insert("limit".to_string(), json!(limit));
    let mut costs = Costs::default();

    if estimate {
        let response = deps
            .call_tool(HIREBASE_DEP, "hirebase_estimate", Value::Object(filters))
            .await?;
        costs.add_tool(HIREBASE_DEP, "hirebase_estimate", response.usd);
        if response.is_error {
            return Ok(ToolOutcome::error(json!({
                "companies": [],
                "estimate": response.value,
                "total_matches": null,
                "costs": costs.to_value(),
            })));
        }
        let total_matches = response
            .value
            .get("matching_jobs")
            .filter(|value| value.is_number())
            .cloned()
            .unwrap_or(Value::Null);
        return Ok(ToolOutcome::ok(json!({
            "companies": [],
            "estimate": response.value,
            "total_matches": total_matches,
            "costs": costs.to_value(),
        })));
    }

    let (entry, mut call_args) = if query.is_some() || use_resume {
        let vector = if let Some(query) = query {
            json!({"query": query})
        } else {
            let embedding = read_data_file(dir, RESUME_EMBEDDING_FILE)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value.get("embedding").cloned())
                .filter(|embedding| embedding.as_array().is_some_and(|items| !items.is_empty()));
            if let Some(embedding) = embedding {
                json!({"vectors": [embedding]})
            } else if let Some(resume_text) = read_data_file(dir, RESUME_FILE)
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
            {
                json!({"query": truncate_chars(&resume_text, 2000)})
            } else if let Some(summary) = profile::load_profile(dir)
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|summary| !summary.is_empty())
                .map(str::to_string)
            {
                json!({"query": summary})
            } else {
                return Err(invalid(
                    "`use_resume` needs a saved resume (/data/resume.md), a saved embedding or a profile summary",
                ));
            }
        };
        let mut lexical = filters.clone();
        lexical.remove("limit");
        let mut call = Map::new();
        call.insert("vector".to_string(), vector);
        call.insert("limit".to_string(), json!(limit));
        if !lexical.is_empty() {
            call.insert("lexical".to_string(), Value::Object(lexical));
        }
        ("hirebase_neural_search", call)
    } else {
        let mut call = filters.clone();
        let only_filters = call.keys().any(|key| key != "limit");
        if !only_filters {
            return Err(invalid(
                "provide `query`, `use_resume:true`, or funnel at least one `filters` field",
            ));
        }
        call.entry("limit".to_string()).or_insert(json!(limit));
        ("hirebase_search_jobs", call)
    };
    call_args.entry("limit".to_string()).or_insert(json!(limit));

    let response = deps
        .call_tool(HIREBASE_DEP, entry, Value::Object(call_args))
        .await?;
    costs.add_tool(HIREBASE_DEP, entry, response.usd);
    if response.is_error {
        return Ok(ToolOutcome::error(json!({
            "companies": [],
            "costs": costs.to_value(),
            "result": response.value,
        })));
    }
    let jobs = response
        .value
        .get("jobs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut companies = group_companies(&jobs);
    if include_profiles {
        for company in &mut companies {
            let name = company["name"].as_str().unwrap_or("").to_string();
            if name.is_empty() || name == "Unknown" {
                company["profile"] = Value::Null;
                continue;
            }
            let profile_response = deps
                .call_tool(
                    HIREBASE_DEP,
                    "hirebase_search_companies",
                    json!({"company_name": name, "limit": 1}),
                )
                .await?;
            costs.add_tool(
                HIREBASE_DEP,
                "hirebase_search_companies",
                profile_response.usd,
            );
            if profile_response.is_error {
                return Ok(ToolOutcome::error(json!({
                    "companies": companies,
                    "costs": costs.to_value(),
                    "result": profile_response.value,
                })));
            }
            let profile = profile_response
                .value
                .get("companies")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .cloned()
                .unwrap_or(Value::Null);
            company["profile"] = profile;
        }
    }
    Ok(ToolOutcome::ok(json!({
        "companies": companies,
        "costs": costs.to_value(),
    })))
}

// ---------------------------------------------------------------------------------------
// jobs_get_contacts
// ---------------------------------------------------------------------------------------

const RELATIONSHIPS: [&str; 6] = [
    "hiring_manager",
    "function_leader",
    "recruiter",
    "hr",
    "executive",
    "other",
];
const FUNCTIONS: [&str; 5] = ["legal", "hr", "recruiting", "executive", "other"];

pub(crate) fn map_roles(roles: &[String]) -> Result<(Vec<String>, Vec<String>), ProviderError> {
    let mut relationships = Vec::new();
    let mut functions = Vec::new();
    for role in roles {
        let clean = role.trim().to_ascii_lowercase();
        let clean = clean.strip_prefix("relationship:").unwrap_or(&clean);
        if clean.starts_with("function:") {
            let value = clean.trim_start_matches("function:").trim();
            if FUNCTIONS.contains(&value) {
                if !functions.iter().any(|existing| existing == value) {
                    functions.push(value.to_string());
                }
                continue;
            }
        }
        if RELATIONSHIPS.contains(&clean) {
            if !relationships.iter().any(|existing| existing == clean) {
                relationships.push(clean.to_string());
            }
        } else if FUNCTIONS.contains(&clean) {
            if !functions.iter().any(|existing| existing == clean) {
                functions.push(clean.to_string());
            }
        } else {
            return Err(invalid(format!(
                "unknown role filter `{role}`: use a relationship ({}) or a function ({}), optionally prefixed `function:`",
                RELATIONSHIPS.join(", "),
                FUNCTIONS.join(", ")
            )));
        }
    }
    Ok((relationships, functions))
}

fn task_state(task: &Value) -> Option<&str> {
    task.get("state").and_then(Value::as_str)
}

fn task_terminal(state: Option<&str>) -> bool {
    matches!(state, Some("finished" | "failed" | "canceled"))
}

enum PollOutcome {
    Terminal(Value),
    Pending(Value),
    DependencyError(Value),
}

async fn poll_task<D: Deps>(
    deps: &D,
    task_id: &str,
    wait_ms: u64,
    costs: &mut Costs,
) -> Result<PollOutcome, ProviderError> {
    let started = deps.now_ms();
    let mut delay: u64 = 1_000;
    loop {
        let response = deps
            .call_tool(
                HIREBASE_DEP,
                "hirebase_task_status",
                json!({"task_id": task_id}),
            )
            .await?;
        costs.add_tool(HIREBASE_DEP, "hirebase_task_status", response.usd);
        if response.is_error {
            return Ok(PollOutcome::DependencyError(response.value));
        }
        let task = response.value;
        if task_terminal(task_state(&task)) {
            return Ok(PollOutcome::Terminal(task));
        }
        let elapsed = deps.now_ms().saturating_sub(started);
        if elapsed >= wait_ms {
            return Ok(PollOutcome::Pending(task));
        }
        let sleep = delay.min(wait_ms - elapsed);
        deps.sleep_ms(sleep).await;
        delay = (delay.saturating_mul(3) / 2).min(3_000);
    }
}

fn map_contact(raw: &Value, company: Option<&str>) -> Value {
    let mut out = Map::new();
    let text = |keys: &[&str]| -> Value {
        for key in keys {
            if let Some(value) = raw.get(*key)
                && !value.is_null()
            {
                return value.clone();
            }
        }
        Value::Null
    };
    out.insert("name".to_string(), text(&["name"]));
    out.insert("title".to_string(), text(&["role", "title"]));
    out.insert(
        "company".to_string(),
        match company {
            Some(company) => Value::String(company.to_string()),
            None => text(&["company", "company_name"]),
        },
    );
    for (source, target) in [
        ("profile_url", "linkedin_url"),
        ("linkedin_url", "linkedin_url"),
        ("email", "email"),
        ("confidence", "confidence"),
        ("relationship", "relationship"),
        ("function", "function"),
        ("reason", "reason"),
        ("email_status", "email_status"),
        ("phone_number", "phone_number"),
    ] {
        if let Some(value) = raw.get(source)
            && !value.is_null()
            && (target != "linkedin_url" || !out.contains_key("linkedin_url"))
        {
            out.insert(target.to_string(), value.clone());
        }
    }
    if let Some(urls) = raw.get("source_urls").and_then(Value::as_array) {
        out.insert("source_urls".to_string(), Value::Array(urls.clone()));
    }
    Value::Object(out)
}

fn contacts_from_task(task: &Value, company: Option<&str>, limit: usize) -> Vec<Value> {
    task.get("result")
        .and_then(|result| result.get("contacts"))
        .and_then(Value::as_array)
        .map(|contacts| {
            contacts
                .iter()
                .take(limit)
                .map(|contact| map_contact(contact, company))
                .collect()
        })
        .unwrap_or_default()
}

fn failed_task_outcome(
    task: &Value,
    task_id: &str,
    costs: &Costs,
    company: Option<&str>,
) -> ToolOutcome {
    ToolOutcome::error(json!({
        "contacts": [],
        "pending": false,
        "task_id": task_id,
        "error": {
            "code": task.get("error_code").cloned().unwrap_or(Value::Null),
            "message": task.get("error").cloned().unwrap_or(Value::Null),
            "retryable": task.get("retryable").cloned().unwrap_or(Value::Null),
        },
        "company": company,
        "costs": costs.to_value(),
    }))
}

fn apply_reveal(contact: &mut Value, result: &Value) {
    let Some(map) = contact.as_object_mut() else {
        return;
    };
    for key in ["email", "email_status", "phone_number"] {
        if let Some(value) = result.get(key)
            && !value.is_null()
        {
            map.insert(key.to_string(), value.clone());
        }
    }
}

fn load_pending_groups(dir: &Path) -> Vec<Value> {
    let Some(text) = read_data_file(dir, CONTACTS_PENDING_FILE) else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(groups)) => groups,
        _ => Vec::new(),
    }
}

fn save_pending_groups(dir: &Path, groups: &[Value]) -> Result<(), ProviderError> {
    if groups.is_empty() {
        match std::fs::remove_file(dir.join(CONTACTS_PENDING_FILE)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(internal(format!("remove pending contacts: {error}"))),
        }
    } else {
        let bytes = serde_json::to_vec(&Value::Array(groups.to_vec()))
            .map_err(|error| internal(format!("serialize pending contacts: {error}")))?;
        write_bytes_atomic(dir, CONTACTS_PENDING_FILE, &bytes)
    }
}

fn remaining_wait(deps_now: u64, started: u64, wait_ms: u64) -> u64 {
    wait_ms.saturating_sub(deps_now.saturating_sub(started))
}

async fn jobs_get_contacts<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let limit = u64_arg(args, "limit", 1, 10, 5)? as usize;
    let wait_ms = u64_arg(
        args,
        "wait_ms",
        0,
        MAX_CONTACT_WAIT_MS,
        DEFAULT_CONTACT_WAIT_MS,
    )?;
    let enrich = bool_arg(args, "enrich", false)?;
    let company_arg = nonempty_string_arg(args, "company")?;
    let company_slug = nonempty_string_arg(args, "company_slug")?;
    let job_id_arg = nonempty_string_arg(args, "job_id")?;
    let task_id_arg = nonempty_string_arg(args, "task_id")?;
    let roles = string_list_arg(args, "roles")?.unwrap_or_default();
    let (relationships, functions) = map_roles(&roles)?;
    let started = deps.now_ms();
    let mut costs = Costs::default();
    costs.add_note(
        "hirebase_contacts: Free 5 free lookups, then included Hiring Manager runs or $0.30 per run that finds a contact; email reveal $0.05 and phone reveal $0.40 when found; nothing charged when nothing is found (settled when the task finishes).",
    );

    if let Some(task_id) = task_id_arg {
        let mut groups = load_pending_groups(dir);
        if let Some(index) = groups.iter().position(|group| {
            group
                .get("pending")
                .and_then(Value::as_array)
                .is_some_and(|pending| {
                    pending.iter().any(|item| {
                        item.get("task_id").and_then(Value::as_str) == Some(task_id.as_str())
                    })
                })
        }) {
            let company = groups[index]
                .get("company")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut contacts = groups[index]["contacts"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let pending = groups[index]["pending"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut still_pending = Vec::new();
            for item in pending {
                let Some(id) = item.get("task_id").and_then(Value::as_str) else {
                    continue;
                };
                let contact_index = item
                    .get("contact_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let outcome = poll_task(
                    deps,
                    id,
                    remaining_wait(deps.now_ms(), started, wait_ms),
                    &mut costs,
                )
                .await?;
                match outcome {
                    PollOutcome::Terminal(task) if task_state(&task) == Some("finished") => {
                        let result = task.get("result").cloned().unwrap_or(Value::Null);
                        if let Some(contact) = contacts.get_mut(contact_index) {
                            apply_reveal(contact, &result);
                        }
                    }
                    PollOutcome::Terminal(task) if task_state(&task) == Some("failed") => {
                        if let Some(contact) = contacts.get_mut(contact_index)
                            && let Some(map) = contact.as_object_mut()
                        {
                            map.insert(
                                "enrich_error".to_string(),
                                json!({
                                    "code": task.get("error_code").cloned().unwrap_or(Value::Null),
                                    "message": task.get("error").cloned().unwrap_or(Value::Null),
                                }),
                            );
                        }
                    }
                    PollOutcome::Terminal(task) | PollOutcome::Pending(task) => {
                        still_pending.push(json!({"task_id": id, "contact_index": contact_index}));
                        let _ = task;
                    }
                    PollOutcome::DependencyError(value) => {
                        return Ok(ToolOutcome::error(json!({
                            "contacts": contacts,
                            "pending": true,
                            "task_id": id,
                            "result": value,
                            "costs": costs.to_value(),
                        })));
                    }
                }
            }
            if still_pending.is_empty() {
                groups.remove(index);
                save_pending_groups(dir, &groups)?;
                return Ok(ToolOutcome::ok(json!({
                    "contacts": contacts,
                    "pending": false,
                    "company": company,
                    "costs": costs.to_value(),
                })));
            }
            let next_task = still_pending[0]["task_id"].clone();
            groups[index]["pending"] = Value::Array(still_pending);
            groups[index]["contacts"] = Value::Array(contacts.clone());
            save_pending_groups(dir, &groups)?;
            return Ok(ToolOutcome::ok(json!({
                "contacts": contacts,
                "pending": true,
                "task_id": next_task,
                "company": company,
                "costs": costs.to_value(),
            })));
        }
        // Not an enrich group: poll as a standalone extraction/enrich task.
        let outcome = poll_task(deps, &task_id, wait_ms, &mut costs).await?;
        return match outcome {
            PollOutcome::DependencyError(value) => Ok(ToolOutcome::error(json!({
                "contacts": [],
                "pending": true,
                "task_id": task_id,
                "result": value,
                "costs": costs.to_value(),
            }))),
            PollOutcome::Pending(_) => Ok(ToolOutcome::ok(json!({
                "contacts": [],
                "pending": true,
                "task_id": task_id,
                "costs": costs.to_value(),
            }))),
            PollOutcome::Terminal(task) => {
                let company = company_arg.as_deref();
                match task_state(&task) {
                    Some("finished") => {
                        if task.get("type").and_then(Value::as_str) == Some("enrich_contact") {
                            let result = task.get("result").cloned().unwrap_or(Value::Null);
                            let mut contact = map_contact(&result, company);
                            apply_reveal(&mut contact, &result);
                            return Ok(ToolOutcome::ok(json!({
                                "contacts": [contact],
                                "pending": false,
                                "task_id": task_id,
                                "costs": costs.to_value(),
                            })));
                        }
                        let contacts = contacts_from_task(&task, company, limit);
                        return Ok(ToolOutcome::ok(json!({
                            "contacts": contacts,
                            "pending": false,
                            "task_id": task_id,
                            "company": company,
                            "costs": costs.to_value(),
                        })));
                    }
                    _ => Ok(failed_task_outcome(&task, &task_id, &costs, company)),
                }
            }
        };
    }

    // New extraction: resolve the job id.
    let (job_id, company) = match job_id_arg {
        Some(job_id) => (job_id, company_arg.clone()),
        None => {
            let mut search = Map::new();
            if let Some(slug) = &company_slug {
                search.insert("company_slugs".to_string(), json!([slug]));
            } else if let Some(company) = &company_arg {
                search.insert("company_names".to_string(), json!([company]));
            } else {
                return Err(invalid(
                    "provide `job_id`, `company`, `company_slug` or `task_id`",
                ));
            }
            search.insert("limit".to_string(), json!(1));
            search.insert("sort_by".to_string(), json!("date_posted"));
            search.insert("sort_order".to_string(), json!("desc"));
            let response = deps
                .call_tool(HIREBASE_DEP, "hirebase_search_jobs", Value::Object(search))
                .await?;
            costs.add_tool(HIREBASE_DEP, "hirebase_search_jobs", response.usd);
            if response.is_error {
                return Ok(ToolOutcome::error(json!({
                    "contacts": [],
                    "pending": false,
                    "result": response.value,
                    "costs": costs.to_value(),
                })));
            }
            let job = response
                .value
                .get("jobs")
                .and_then(Value::as_array)
                .and_then(|jobs| jobs.first());
            let Some(job) = job else {
                return Ok(ToolOutcome::error(json!({
                    "contacts": [],
                    "pending": false,
                    "error": {
                        "code": "no_open_jobs",
                        "message": "no open Hirebase job matched this company; pass job_id from a search result",
                    },
                    "costs": costs.to_value(),
                })));
            };
            let id = job
                .get("_id")
                .or_else(|| job.get("job_id"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    provider_error(502, "upstream_error", "hirebase_search_jobs job has no _id")
                })?
                .to_string();
            let name = job
                .get("company_name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| company_arg.clone());
            (id, name)
        }
    };

    let mut contact_args = Map::new();
    contact_args.insert("job_id".to_string(), json!(job_id));
    if !relationships.is_empty() {
        contact_args.insert("relationships".to_string(), json!(relationships));
    }
    if !functions.is_empty() {
        contact_args.insert("functions".to_string(), json!(functions));
    }
    let submit = deps
        .call_tool(
            HIREBASE_DEP,
            "hirebase_contacts",
            Value::Object(contact_args),
        )
        .await?;
    costs.add_tool(HIREBASE_DEP, "hirebase_contacts", submit.usd);
    if submit.is_error {
        return Ok(ToolOutcome::error(json!({
            "contacts": [],
            "pending": false,
            "result": submit.value,
            "costs": costs.to_value(),
        })));
    }
    let task = submit.value;
    let task_id = task
        .get("id")
        .or_else(|| task.get("task_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            provider_error(
                502,
                "upstream_error",
                "hirebase_contacts response has no task id",
            )
        })?;

    let mut finished = if task_terminal(task_state(&task)) {
        Some(task.clone())
    } else {
        None
    };
    if finished.is_none() {
        match poll_task(
            deps,
            &task_id,
            remaining_wait(deps.now_ms(), started, wait_ms),
            &mut costs,
        )
        .await?
        {
            PollOutcome::Terminal(task) => finished = Some(task),
            PollOutcome::Pending(_) => {
                return Ok(ToolOutcome::ok(json!({
                    "contacts": [],
                    "pending": true,
                    "task_id": task_id,
                    "company": company,
                    "costs": costs.to_value(),
                })));
            }
            PollOutcome::DependencyError(value) => {
                return Ok(ToolOutcome::error(json!({
                    "contacts": [],
                    "pending": true,
                    "task_id": task_id,
                    "result": value,
                    "costs": costs.to_value(),
                })));
            }
        }
    }
    let task = finished.expect("finished task");
    if task_state(&task) != Some("finished") {
        return Ok(failed_task_outcome(
            &task,
            &task_id,
            &costs,
            company.as_deref(),
        ));
    }
    let mut contacts = contacts_from_task(&task, company.as_deref(), limit);

    if enrich && !contacts.is_empty() {
        let mut pending = Vec::new();
        for (index, contact) in contacts.iter_mut().enumerate() {
            let linkedin = contact
                .get("linkedin_url")
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty())
                .map(str::to_string);
            let Some(linkedin) = linkedin else {
                continue;
            };
            let mut reveal_args = Map::new();
            reveal_args.insert("linkedin_url".to_string(), json!(linkedin));
            if let Some(name) = contact.get("name").and_then(Value::as_str) {
                reveal_args.insert("name".to_string(), json!(name));
            }
            reveal_args.insert("reveal_email".to_string(), json!(true));
            let reveal_submit = deps
                .call_tool(
                    HIREBASE_DEP,
                    "hirebase_contacts",
                    Value::Object(reveal_args),
                )
                .await?;
            costs.add_tool(HIREBASE_DEP, "hirebase_contacts", reveal_submit.usd);
            if reveal_submit.is_error {
                if let Some(map) = contact.as_object_mut() {
                    map.insert(
                        "enrich_error".to_string(),
                        json!({"message": reveal_submit.value}),
                    );
                }
                continue;
            }
            let reveal_task = reveal_submit.value;
            let Some(reveal_id) = reveal_task
                .get("id")
                .or_else(|| reveal_task.get("task_id"))
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let outcome = if task_terminal(task_state(&reveal_task)) {
                PollOutcome::Terminal(reveal_task)
            } else {
                poll_task(
                    deps,
                    &reveal_id,
                    remaining_wait(deps.now_ms(), started, wait_ms),
                    &mut costs,
                )
                .await?
            };
            match outcome {
                PollOutcome::Terminal(reveal) if task_state(&reveal) == Some("finished") => {
                    let result = reveal.get("result").cloned().unwrap_or(Value::Null);
                    apply_reveal(contact, &result);
                }
                PollOutcome::Terminal(reveal) if task_state(&reveal) == Some("failed") => {
                    if let Some(map) = contact.as_object_mut() {
                        map.insert(
                            "enrich_error".to_string(),
                            json!({
                                "code": reveal.get("error_code").cloned().unwrap_or(Value::Null),
                                "message": reveal.get("error").cloned().unwrap_or(Value::Null),
                            }),
                        );
                    }
                }
                PollOutcome::Terminal(_) | PollOutcome::Pending(_) => {
                    pending.push(json!({"task_id": reveal_id, "contact_index": index}));
                }
                PollOutcome::DependencyError(value) => {
                    pending.push(json!({"task_id": reveal_id, "contact_index": index}));
                    let _ = value;
                }
            }
        }
        if !pending.is_empty() {
            let next_task = pending[0]["task_id"].clone();
            let mut groups = load_pending_groups(dir);
            groups.push(json!({
                "pending": pending,
                "contacts": contacts,
                "company": company,
            }));
            save_pending_groups(dir, &groups)?;
            return Ok(ToolOutcome::ok(json!({
                "contacts": contacts,
                "pending": true,
                "task_id": next_task,
                "company": company,
                "costs": costs.to_value(),
            })));
        }
    }

    Ok(ToolOutcome::ok(json!({
        "contacts": contacts,
        "pending": false,
        "task_id": task_id,
        "company": company,
        "costs": costs.to_value(),
    })))
}

// ---------------------------------------------------------------------------------------
// jobs_match
// ---------------------------------------------------------------------------------------

fn job_requirements(job: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(items) = job.get("requirements").and_then(Value::as_array) {
        for item in items {
            if let Some(text) = item.as_str().map(str::trim).filter(|text| !text.is_empty()) {
                out.push(text.to_string());
            } else if let Some(text) = item
                .as_object()
                .and_then(|map| map.get("text").or_else(|| map.get("description")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                out.push(text.to_string());
            }
        }
    }
    if out.is_empty()
        && let Some(summary) = job
            .get("requirements_summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    {
        for line in summary.split(['\n', ';', '•']) {
            let text = line.trim().trim_start_matches(['-', '*', ' ']).trim();
            if !text.is_empty() {
                out.push(text.to_string());
            }
        }
    }
    if out.is_empty()
        && let Some(skills) = job.get("skills").and_then(Value::as_array)
    {
        for skill in skills {
            if let Some(text) = skill
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                out.push(text.to_string());
            }
        }
    }
    out.truncate(4);
    out
}

fn normalized_job(raw: &Value, index: usize) -> Value {
    let id = raw
        .get("_id")
        .or_else(|| raw.get("job_id"))
        .or_else(|| raw.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("job-{index}"));
    let title = raw
        .get("job_title")
        .or_else(|| raw.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let company = raw
        .get("company_name")
        .or_else(|| raw.get("company"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let description = job_description(raw);
    json!({
        "id": id,
        "title": title,
        "company": company,
        "description": truncate_chars(&description, MATCH_DESCRIPTION_CHARS),
        "requirements": job_requirements(raw),
    })
}

struct MatchJob {
    id: String,
    title: String,
    company: String,
    requirements: Vec<String>,
}

fn score_question(job: &MatchJob) -> Value {
    json!({
        "id": format!("fit_{}", job.id),
        "type": "score",
        "prompt": format!(
            "How well does the resume fit this job? Role: {}. Company: {}.",
            job.title, job.company
        ),
        "criteria": ["no fit", "weak", "partial", "strong", "excellent"],
    })
}

fn must_have_question(job: &MatchJob, number: usize, requirement: &str) -> Value {
    json!({
        "id": format!("must_{}_{number}", job.id),
        "type": "noul",
        "prompt": format!("Does the resume satisfy this requirement: {requirement}?"),
        "criteria": {
            "true": "The resume gives concrete evidence that the requirement is met",
            "false": "The resume does not give evidence that the requirement is met"
        },
    })
}

fn job_object_id(job: &Value) -> Option<String> {
    job.get("_id")
        .or_else(|| job.get("job_id"))
        .or_else(|| job.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// An object has usable job text when it carries a non-empty description and a
/// requirements-bearing field (open_role emits both `description` and `requirements`).
fn job_has_text(job: &Value) -> bool {
    let has_description = job
        .get("description")
        .or_else(|| job.get("description_markdown"))
        .or_else(|| job.get("description_raw"))
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty());
    let has_requirements = job.get("requirements").is_some()
        || job.get("requirements_summary").is_some()
        || job.get("skills").is_some();
    has_description && has_requirements
}

async fn jobs_match<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let resume_text = match raw_string_arg(args, "resume")? {
        Some(text) => text,
        None => read_data_file(dir, RESUME_FILE)
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                invalid("no resume: pass `resume` or save one with jobs_create_resume first")
            })?,
    };
    let model = nonempty_string_arg(args, "model")?.unwrap_or_else(|| "jev-latest".to_string());
    let include_must_haves = bool_arg(args, "include_must_haves", true)?;
    let job_ids = string_list_arg(args, "job_ids")?;
    let jobs_arg = match args.get("jobs") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(items.clone()),
        Some(_) => return Err(invalid("`jobs` must be an array of objects")),
    };
    if job_ids.as_ref().is_none_or(Vec::is_empty) && jobs_arg.as_ref().is_none_or(Vec::is_empty) {
        return Err(invalid("provide `job_ids` or `jobs` (1-8 jobs)"));
    }
    let requested_jobs =
        job_ids.as_ref().map_or(0, Vec::len) + jobs_arg.as_ref().map_or(0, Vec::len);
    if requested_jobs > MAX_MATCH_JOBS {
        return Err(invalid(format!(
            "at most {MAX_MATCH_JOBS} jobs per jobs_match call, got {requested_jobs}"
        )));
    }
    let mut costs = Costs::default();
    let mut raw_jobs: Vec<Value> = Vec::new();
    let mut refetched_job_ids: Vec<String> = Vec::new();
    if let Some(jobs) = jobs_arg {
        for (index, job) in jobs.into_iter().enumerate() {
            if job_has_text(&job) {
                raw_jobs.push(job);
                continue;
            }
            let Some(job_id) = job_object_id(&job) else {
                return Err(invalid(format!(
                    "`jobs[{index}]` has no job text (description/requirements) and no job_id to refetch; pass a role object from jobs_find_companies or `job_ids`"
                )));
            };
            let response = deps
                .call_tool(
                    HIREBASE_DEP,
                    "hirebase_get_job",
                    json!({"job_id": job_id, "return_markdown_description": true}),
                )
                .await?;
            costs.add_tool(HIREBASE_DEP, "hirebase_get_job", response.usd);
            if response.is_error {
                return Ok(ToolOutcome::error(json!({
                    "matches": [],
                    "model": model,
                    "result": response.value,
                    "costs": costs.to_value(),
                })));
            }
            refetched_job_ids.push(job_id);
            raw_jobs.push(response.value);
        }
    }
    if let Some(job_ids) = job_ids {
        for job_id in job_ids {
            let job_id = job_id.trim().to_string();
            if job_id.is_empty() {
                return Err(invalid("`job_ids` must contain non-empty strings"));
            }
            let response = deps
                .call_tool(
                    HIREBASE_DEP,
                    "hirebase_get_job",
                    json!({"job_id": job_id, "return_markdown_description": true}),
                )
                .await?;
            costs.add_tool(HIREBASE_DEP, "hirebase_get_job", response.usd);
            if response.is_error {
                return Ok(ToolOutcome::error(json!({
                    "matches": [],
                    "model": model,
                    "result": response.value,
                    "costs": costs.to_value(),
                })));
            }
            raw_jobs.push(response.value);
        }
    }
    if !refetched_job_ids.is_empty() {
        costs.add_note(format!(
            "{} job object(s) lacked job text and were refetched with hirebase_get_job ($0.005 each)",
            refetched_job_ids.len()
        ));
    }
    let mut seen = Vec::new();
    let mut match_jobs: Vec<MatchJob> = Vec::new();
    let mut state_jobs: Vec<Value> = Vec::new();
    for (index, raw) in raw_jobs.iter().enumerate() {
        let normalized = normalized_job(raw, index);
        let id = normalized["id"].as_str().unwrap_or_default().to_string();
        if seen.contains(&id) {
            continue;
        }
        seen.push(id.clone());
        let requirements: Vec<String> = normalized["requirements"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        match_jobs.push(MatchJob {
            id,
            title: normalized["title"].as_str().unwrap_or("").to_string(),
            company: normalized["company"].as_str().unwrap_or("").to_string(),
            requirements,
        });
        state_jobs.push(normalized);
    }
    if match_jobs.is_empty() {
        return Err(invalid("provide `job_ids` or `jobs` (1-8 jobs)"));
    }
    if match_jobs.len() > MAX_MATCH_JOBS {
        return Err(invalid(format!(
            "at most {MAX_MATCH_JOBS} jobs per jobs_match call, got {}",
            match_jobs.len()
        )));
    }
    let mut questions = Vec::new();
    for job in &match_jobs {
        questions.push(score_question(job));
        if include_must_haves {
            for (index, requirement) in job.requirements.iter().enumerate() {
                questions.push(must_have_question(job, index + 1, requirement));
            }
        }
    }
    let state = json!({
        "resume": truncate_chars(&resume_text, 24_000),
        "jobs": state_jobs,
    });
    let payload = json!({
        "schema": DECISION_REQUEST_SCHEMA,
        "model": model,
        "state": state,
        "questions": questions,
    });
    let response = deps.call_decision(JEV_DEP, &model, payload).await?;
    let usage = response.get("usage").cloned().unwrap_or(Value::Null);
    let input_tokens = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    costs.add_jev_estimate(&model, input_tokens);
    let answers = response
        .get("answers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let answer_for = |question_id: &str| -> Option<Value> {
        answers
            .iter()
            .find(|answer| answer.get("question_id").and_then(Value::as_str) == Some(question_id))
            .cloned()
    };
    let mut matches: Vec<Value> = Vec::new();
    for (index, job) in match_jobs.iter().enumerate() {
        let fit = answer_for(&format!("fit_{}", job.id));
        let score = fit
            .as_ref()
            .and_then(|answer| answer.get("score"))
            .cloned()
            .unwrap_or(Value::Null);
        let confidence = fit
            .as_ref()
            .and_then(|answer| answer.get("confidence"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let legend = fit
            .as_ref()
            .and_then(|answer| answer.get("legend"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let probabilities = fit
            .as_ref()
            .and_then(|answer| answer.get("probabilities"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut must_haves = Vec::new();
        if include_must_haves {
            for (number, requirement) in job.requirements.iter().enumerate() {
                let answer = answer_for(&format!("must_{}_{}", job.id, number + 1));
                let probability = answer
                    .as_ref()
                    .and_then(|answer| answer.get("noul"))
                    .cloned()
                    .unwrap_or(Value::Null);
                must_haves.push(json!({
                    "requirement": requirement,
                    "probability": probability,
                }));
            }
        }
        matches.push(json!({
            "job_id": job.id,
            "score": score,
            "confidence": confidence,
            "legend": legend,
            "probabilities": probabilities,
            "must_haves": must_haves,
            "rank": 0,
            "_input_index": index,
        }));
    }
    matches.sort_by(|a, b| {
        let score_a = a["score"].as_f64().unwrap_or(f64::NEG_INFINITY);
        let score_b = b["score"].as_f64().unwrap_or(f64::NEG_INFINITY);
        let confidence_a = a["confidence"].as_f64().unwrap_or(0.0);
        let confidence_b = b["confidence"].as_f64().unwrap_or(0.0);
        let index_a = a["_input_index"].as_u64().unwrap_or(0);
        let index_b = b["_input_index"].as_u64().unwrap_or(0);
        score_b
            .partial_cmp(&score_a)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                confidence_b
                    .partial_cmp(&confidence_a)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| index_a.cmp(&index_b))
    });
    for (rank, matched) in matches.iter_mut().enumerate() {
        matched["rank"] = json!(rank + 1);
        if let Some(map) = matched.as_object_mut() {
            map.remove("_input_index");
        }
    }
    Ok(ToolOutcome::ok(json!({
        "matches": matches,
        "model": model,
        "usage": usage,
        "refetched_job_ids": refetched_job_ids,
        "costs": costs.to_value(),
    })))
}

// ---------------------------------------------------------------------------------------
// jobs_send_resume
// ---------------------------------------------------------------------------------------

struct Attachment {
    filename: String,
    content_type: String,
    data_base64: String,
    bytes: usize,
    raw_bytes: Vec<u8>,
}

fn parse_recipients(args: &Map<String, Value>) -> Result<(Value, Vec<String>), ProviderError> {
    let original = args
        .get("to")
        .ok_or_else(|| invalid("`to` is required"))?
        .clone();
    let recipients: Vec<String> = match &original {
        Value::String(text) => vec![text.trim().to_string()],
        Value::Array(items) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(|text| text.trim().to_string())
                    .ok_or_else(|| invalid("`to` must be a string or an array of strings"))
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(invalid("`to` must be a string or an array of strings")),
    };
    if recipients.is_empty() {
        return Err(invalid("`to` must name at least one recipient"));
    }
    if recipients.len() > MAX_RECIPIENTS {
        return Err(invalid(format!(
            "`to` accepts at most {MAX_RECIPIENTS} recipients"
        )));
    }
    for recipient in &recipients {
        if !valid_email(recipient) {
            return Err(invalid(format!(
                "`to` recipient `{recipient}` is not a valid email address (expected local@domain.tld)"
            )));
        }
    }
    Ok((original, recipients))
}

/// `local@domain.tld` syntax check for recipients and `reply_to` (D207).
fn valid_email(address: &str) -> bool {
    if address.is_empty()
        || address.len() > 254
        || address.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    if domain.contains('@')
        || local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c))
    {
        return false;
    }
    if domain.is_empty() || domain.len() > 253 || !domain.contains('.') {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return false;
        }
    }
    let tld = labels.last().copied().unwrap_or("");
    tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
}

fn parse_attachment(
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<Option<Attachment>, ProviderError> {
    let Some(attachment) = args.get("attachment") else {
        return Ok(None);
    };
    if attachment.is_null() {
        return Ok(None);
    }
    let Some(map) = attachment.as_object() else {
        return Err(invalid("`attachment` must be an object"));
    };
    let is_resume = map.get("resume").and_then(Value::as_bool).unwrap_or(false);
    if is_resume {
        if map.contains_key("data_base64") || map.contains_key("filename") {
            return Err(invalid(
                "`attachment` must be either {resume:true, format?} or {filename, content_type?, data_base64}, not both",
            ));
        }
        let format = map
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("markdown");
        if !matches!(format, "markdown" | "text") {
            return Err(invalid("`attachment.format` must be markdown or text"));
        }
        let resume_text = read_data_file(dir, RESUME_FILE)
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| {
                invalid(
                    "no saved resume in /data/resume.md; save one with jobs_create_resume first",
                )
            })?;
        let (content, content_type, extension) = if format == "text" {
            (resume::plain_text(&resume_text), "text/plain", "txt")
        } else {
            (resume_text, "text/markdown", "md")
        };
        if content.len() > MAX_ATTACHMENT_BYTES {
            return Err(invalid(
                "resume attachment exceeds the 1 MB Atomic Mail limit",
            ));
        }
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
        let filename = format!("resume.{extension}");
        return Ok(Some(Attachment {
            filename,
            content_type: content_type.to_string(),
            data_base64,
            bytes: content.len(),
            raw_bytes: content.into_bytes(),
        }));
    }
    let filename = map
        .get("filename")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid("`attachment.filename` is required"))?
        .to_string();
    let data_base64 = map
        .get("data_base64")
        .and_then(Value::as_str)
        .filter(|data| !data.trim().is_empty())
        .ok_or_else(|| invalid("`attachment.data_base64` is required"))?
        .to_string();
    let content_type = map
        .get("content_type")
        .and_then(Value::as_str)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "application/octet-stream".to_string());
    for key in map.keys() {
        if !matches!(key.as_str(), "filename" | "content_type" | "data_base64") {
            return Err(invalid(format!("unknown `attachment` field `{key}`")));
        }
    }
    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.split_whitespace().collect::<String>())
        .map_err(|error| {
            invalid(format!(
                "`attachment.data_base64` is not valid base64: {error}"
            ))
        })?;
    if raw_bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(invalid(
            "attachment exceeds the 1 MB Atomic Mail attachment limit",
        ));
    }
    Ok(Some(Attachment {
        filename,
        content_type,
        data_base64,
        bytes: raw_bytes.len(),
        raw_bytes,
    }))
}

fn load_applications(dir: &Path) -> Vec<Value> {
    let Some(text) = read_data_file(dir, APPLICATIONS_FILE) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

fn append_application(dir: &Path, record: &Value) -> Result<(), ProviderError> {
    ensure_dir(dir)?;
    let existing = read_data_file(dir, APPLICATIONS_FILE).unwrap_or_default();
    let mut content = existing;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(
        &serde_json::to_string(record)
            .map_err(|error| internal(format!("serialize application: {error}")))?,
    );
    content.push('\n');
    write_bytes_atomic(dir, APPLICATIONS_FILE, content.as_bytes())
}

fn same_target(previous: &Value, job_id: Option<&str>, company: Option<&str>) -> bool {
    match (job_id, company) {
        (Some(job_id), _) => previous.get("job_id").and_then(Value::as_str) == Some(job_id),
        (None, Some(company)) => previous
            .get("company")
            .and_then(Value::as_str)
            .is_some_and(|prev| prev.trim().eq_ignore_ascii_case(company.trim())),
        (None, None) => {
            previous.get("job_id").is_none_or(Value::is_null)
                && previous.get("company").is_none_or(Value::is_null)
        }
    }
}

fn same_recipients(previous: &Value, recipients: &[String]) -> bool {
    let previous_list: Vec<String> = match previous.get("to") {
        Some(Value::String(text)) => vec![text.to_ascii_lowercase()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_ascii_lowercase)
            .collect(),
        _ => Vec::new(),
    };
    let mut a = previous_list;
    let mut b: Vec<String> = recipients.iter().map(|r| r.to_ascii_lowercase()).collect();
    a.sort();
    b.sort();
    a == b
}

const PENDING_SEND_FILE: &str = ".pending-send.json";
/// A preview_hash is bound to the previewed content for 30 minutes (S-02).
const PREVIEW_TTL_MS: u64 = 30 * 60 * 1000;

fn canonical_recipients(to_value: &Value) -> Value {
    match to_value {
        Value::String(text) => json!([text.to_ascii_lowercase()]),
        Value::Array(items) => {
            let mut list: Vec<String> = items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_ascii_lowercase)
                .collect();
            list.sort();
            json!(list)
        }
        other => other.clone(),
    }
}

/// Digest binding a `jobs_send_resume` confirmation to its preview (S-02) over `to`,
/// `subject`, `body`, attachment/resume hash, `job_id` and `company`.
fn send_resume_preview_hash(
    to_value: &Value,
    subject: &str,
    body: &str,
    attachment: Option<&Attachment>,
    resume_hash: &str,
    job_id: Option<&str>,
    company: Option<&str>,
) -> String {
    let canonical = json!({
        "to": canonical_recipients(to_value),
        "subject": subject,
        "body": body,
        "resume_hash": resume_hash,
        "attachment": attachment.map(|attachment| json!({
            "filename": attachment.filename,
            "bytes": attachment.bytes,
        })),
        "job_id": job_id,
        "company": company,
    });
    sha256_hex(canonical.to_string().as_bytes())
}

async fn jobs_send_resume<D: Deps>(
    deps: &D,
    dir: &Path,
    args: &Map<String, Value>,
) -> Result<ToolOutcome, ProviderError> {
    let (to_value, recipients) = parse_recipients(args)?;
    let subject = required_string(args, "subject")?;
    let body = match args.get("body") {
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err(invalid("`body` must be a string")),
        None => return Err(invalid("`body` is required")),
    };
    let job_id = nonempty_string_arg(args, "job_id")?;
    let company = nonempty_string_arg(args, "company")?;
    let confirm = bool_arg(args, "confirm", false)?;
    let resend = bool_arg(args, "resend", false)?;
    let reply_to = nonempty_string_arg(args, "reply_to")?;
    if let Some(reply_to) = &reply_to
        && !valid_email(reply_to)
    {
        return Err(invalid(format!(
            "`reply_to` `{reply_to}` is not a valid email address (expected local@domain.tld)"
        )));
    }
    let attachment = parse_attachment(dir, args)?;

    let resume_hash = match &attachment {
        Some(attachment) => sha256_hex(&attachment.raw_bytes),
        None => match read_data_file(dir, RESUME_FILE) {
            Some(text) => sha256_hex(text.as_bytes()),
            None => sha256_hex(b""),
        },
    };

    let preview_hash = send_resume_preview_hash(
        &to_value,
        &subject,
        &body,
        attachment.as_ref(),
        &resume_hash,
        job_id.as_deref(),
        company.as_deref(),
    );
    let now = deps.now_ms();
    if !confirm {
        write_bytes_atomic(
            dir,
            PENDING_SEND_FILE,
            json!({"preview_hash": preview_hash, "created_at": now})
                .to_string()
                .as_bytes(),
        )?;
        let mut preview = Map::new();
        preview.insert("to".to_string(), to_value.clone());
        preview.insert("subject".to_string(), Value::String(subject));
        preview.insert("body".to_string(), Value::String(body));
        preview.insert(
            "attachment".to_string(),
            match &attachment {
                Some(attachment) => json!({
                    "filename": attachment.filename,
                    "bytes": attachment.bytes,
                }),
                None => Value::Null,
            },
        );
        preview.insert(
            "resume_hash".to_string(),
            Value::String(resume_hash.clone()),
        );
        if let Some(job_id) = &job_id {
            preview.insert("job_id".to_string(), Value::String(job_id.clone()));
        }
        if let Some(company) = &company {
            preview.insert("company".to_string(), Value::String(company.clone()));
        }
        let mut warnings: Vec<String> = Vec::new();
        if attachment.is_none() {
            warnings.push(
                "no attachment: the email will be sent without a resume; pass attachment:{\"resume\":true} to attach /data/resume.md or an explicit attachment".to_string(),
            );
        }
        return Ok(ToolOutcome::ok(json!({
            "sent": false,
            "needs_confirmation": true,
            "preview_hash": preview_hash,
            "preview": preview,
            "warnings": warnings,
            "message": "show this to the user and call again with confirm:true and the returned preview_hash",
        })));
    }

    // S-02: `confirm:true` must carry the `preview_hash` of a fresh preview of the exact
    // same content; a bare `confirm:true` or a content mismatch is rejected.
    let Some(provided_hash) = nonempty_string_arg(args, "preview_hash")? else {
        return Err(invalid(
            "confirm:true requires `preview_hash` from the preview call; call again without confirm to get a fresh preview and its preview_hash",
        ));
    };
    if provided_hash != preview_hash {
        return Err(invalid(
            "preview_hash does not match the current to/subject/body/attachment/job_id/company; call again without confirm to get a fresh preview and its preview_hash",
        ));
    }
    let stored = read_data_file(dir, PENDING_SEND_FILE)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    match stored {
        Some(stored)
            if stored.get("preview_hash").and_then(Value::as_str)
                == Some(preview_hash.as_str()) =>
        {
            let created_at = stored
                .get("created_at")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if now.saturating_sub(created_at) > PREVIEW_TTL_MS {
                return Err(invalid(
                    "preview_hash is stale (the preview is older than 30 minutes); call again without confirm for a fresh preview",
                ));
            }
        }
        _ => {
            return Err(invalid(
                "confirm:true requires a preview first: no matching pending preview was found; call again without confirm to get a fresh preview and its preview_hash",
            ));
        }
    }
    let applications = load_applications(dir);
    if let Some(previous) = applications.iter().rev().find(|previous| {
        same_target(previous, job_id.as_deref(), company.as_deref())
            && previous.get("resume_hash").and_then(Value::as_str) == Some(resume_hash.as_str())
            && same_recipients(previous, &recipients)
            && previous
                .get("sent_at")
                .and_then(Value::as_u64)
                .is_some_and(|sent_at| now.saturating_sub(sent_at) < DUPLICATE_WINDOW_MS)
    }) && !resend
    {
        return Ok(ToolOutcome::error(json!({
            "duplicate": true,
            "previous": previous,
            "message": "already sent to this recipient for this target with the same resume within 24 hours; call again with resend:true to send anyway",
        })));
    }

    let mut mail_args = Map::new();
    mail_args.insert("to".to_string(), to_value.clone());
    mail_args.insert("subject".to_string(), Value::String(subject.clone()));
    mail_args.insert("body".to_string(), Value::String(body.clone()));
    if let Some(reply_to) = &reply_to {
        mail_args.insert("reply_to".to_string(), Value::String(reply_to.clone()));
    }
    let filename = match &attachment {
        Some(attachment) => {
            mail_args.insert(
                "attachments".to_string(),
                json!([{
                    "filename": attachment.filename,
                    "content_type": attachment.content_type,
                    "data_base64": attachment.data_base64,
                }]),
            );
            Some(attachment.filename.clone())
        }
        None => None,
    };
    let mut costs = Costs::default();
    let response = deps
        .call_tool(ATOMIC_MAIL_DEP, "mail_send_email", Value::Object(mail_args))
        .await?;
    costs.add_tool(ATOMIC_MAIL_DEP, "mail_send_email", response.usd);
    if response.is_error {
        return Ok(ToolOutcome::error(json!({
            "sent": false,
            "to": to_value,
            "subject": subject,
            "result": response.value,
            "costs": costs.to_value(),
        })));
    }
    let message_id = response
        .value
        .get("message_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut record = Map::new();
    if let Some(job_id) = &job_id {
        record.insert("job_id".to_string(), Value::String(job_id.clone()));
    }
    if let Some(company) = &company {
        record.insert("company".to_string(), Value::String(company.clone()));
    }
    record.insert("to".to_string(), to_value.clone());
    record.insert("subject".to_string(), Value::String(subject.clone()));
    record.insert("resume_hash".to_string(), Value::String(resume_hash));
    record.insert(
        "filename".to_string(),
        filename.map(Value::String).unwrap_or(Value::Null),
    );
    record.insert("sent_at".to_string(), json!(now));
    record.insert("result".to_string(), response.value.clone());
    append_application(dir, &Value::Object(record))?;

    let mut out = json!({
        "sent": true,
        "to": to_value,
        "subject": subject,
        "result": response.value,
        "costs": costs.to_value(),
    });
    if let Some(message_id) = message_id {
        out["message_id"] = Value::String(message_id);
    }
    Ok(ToolOutcome::ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    fn block_on<F: Future>(future: F) -> F::Output {
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        let mut future = pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[derive(Default)]
    struct Stub {
        tool_calls: RefCell<Vec<(String, String, Value)>>,
        decisions: RefCell<Vec<(String, String, Value)>>,
        tool_responses: RefCell<VecDeque<Result<DependencyResponse, ProviderError>>>,
        decision_responses: RefCell<VecDeque<Result<Value, ProviderError>>>,
        clock: Cell<u64>,
        sleeps: RefCell<Vec<u64>>,
    }

    impl Stub {
        fn tool(&self, response: DependencyResponse) {
            self.tool_responses.borrow_mut().push_back(Ok(response));
        }

        fn tool_error(&self, error: ProviderError) {
            self.tool_responses.borrow_mut().push_back(Err(error));
        }

        fn decision(&self, response: Value) {
            self.decision_responses.borrow_mut().push_back(Ok(response));
        }

        fn calls(&self) -> Vec<(String, String, Value)> {
            self.tool_calls.borrow().clone()
        }

        fn decision_calls(&self) -> Vec<(String, String, Value)> {
            self.decisions.borrow().clone()
        }
    }

    impl Deps for Stub {
        fn now_ms(&self) -> u64 {
            self.clock.get()
        }

        async fn sleep_ms(&self, ms: u64) {
            self.sleeps.borrow_mut().push(ms);
            self.clock.set(self.clock.get().saturating_add(ms));
        }

        async fn call_tool(
            &self,
            plugin: &str,
            entry: &str,
            arguments: Value,
        ) -> Result<DependencyResponse, ProviderError> {
            self.tool_calls
                .borrow_mut()
                .push((plugin.to_string(), entry.to_string(), arguments));
            self.tool_responses
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Err(provider_error(500, "test", "unexpected dependency call")))
        }

        async fn call_decision(
            &self,
            plugin: &str,
            model: &str,
            payload: Value,
        ) -> Result<Value, ProviderError> {
            self.decisions
                .borrow_mut()
                .push((plugin.to_string(), model.to_string(), payload));
            self.decision_responses
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Err(provider_error(500, "test", "unexpected decision call")))
        }
    }

    fn ok_response(value: Value, usd: f64) -> DependencyResponse {
        DependencyResponse {
            value,
            is_error: false,
            usd,
        }
    }

    fn error_response(value: Value) -> DependencyResponse {
        DependencyResponse {
            value,
            is_error: true,
            usd: 0.0,
        }
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-jobs-tools-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn good_resume() -> &'static str {
        "Ada Lovelace\nada@example.com | +44 20 7946 0958\n\n## Summary\n\
         Mathematician building analytical engines.\n\n## Experience\n\
         - Built a calculation pipeline for 12 test programs, cutting manual work by 40% (Jan 2020 – Mar 2022)\n\n\
         ## Skills\nRust, Python, Algorithms\n\n## Education\n\
         BA Mathematics, University of London (Sep 2016 – Jun 2019)\n"
    }

    fn parse_outcome(outcome: &ToolOutcome) -> Value {
        let bytes = opaque_response(outcome).expect("opaque response");
        let envelope: Value = serde_json::from_slice(&bytes).expect("envelope");
        assert_eq!(envelope["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(envelope["usage"]["measures"]["calls"], 1);
        assert_eq!(
            envelope["is_error"].as_bool().expect("is_error"),
            outcome.is_error
        );
        serde_json::from_str(envelope["content"][0]["text"].as_str().expect("text"))
            .expect("payload json")
    }

    #[test]
    fn opaque_response_always_reports_one_call_and_round_trips() {
        let ok = ToolOutcome::ok(json!({"ok": 1}));
        assert_eq!(parse_outcome(&ok), json!({"ok": 1}));
        let err = ToolOutcome::error(json!({"error": "preview"}));
        assert!(err.is_error);
        assert_eq!(parse_outcome(&err), json!({"error": "preview"}));
    }

    #[test]
    fn unknown_entry_is_an_invalid_request() {
        let stub = Stub::default();
        let dir = temp_dir("unknown");
        let error = block_on(dispatch(&stub, &dir, "jobs_nope", Map::new())).expect_err("unknown");
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_request")
        );
    }

    #[test]
    fn profile_get_set_reset_ingest_and_apply_flow() {
        let stub = Stub::default();
        let dir = temp_dir("profile");
        let get = block_on(dispatch(&stub, &dir, "jobs_profile", Map::new())).expect("get");
        let value = parse_outcome(&get);
        assert_eq!(value["complete"], false);
        assert_eq!(value["next_question"], "What is your full name?");

        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "set", "patch": {"nickname": "Ada"}})),
        ))
        .expect_err("bad patch");
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_request")
        );
        assert!(error.message.contains("unknown profile field"));

        let set = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({
                "action": "set",
                "patch": {
                    "full_name": "Ada Lovelace",
                    "skills": ["Rust"],
                    "preferences": {"target_titles": ["Engineer"]}
                }
            })),
        ))
        .expect("set");
        let value = parse_outcome(&set);
        assert_eq!(value["profile"]["full_name"], "Ada Lovelace");
        assert_eq!(
            value["profile"]["preferences"]["target_titles"],
            json!(["Engineer"])
        );

        // No consent: privacy prompt, no Hirebase call.
        let consent = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "ingest", "text": "old resume"})),
        ))
        .expect("ingest");
        assert!(consent.is_error);
        assert_eq!(parse_outcome(&consent)["error"], "consent_required");
        assert!(stub.calls().is_empty());

        // Ingest with consent calls hirebase_embed_resume and stores suggestions only.
        stub.tool(ok_response(
            json!({
                "resume": {
                    "personal_information": {"email": "ada@example.com", "phone": "+44 20 7946 0958"},
                    "summary_or_objective": "Mathematician.",
                    "skills": ["Rust", "Algorithms"],
                    "work_experience": [{"title": "Analyst"}],
                    "education": [{"degree": "BA"}]
                },
                "embedding": [0.1, 0.2]
            }),
            0.002,
        ));
        let ingested = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "ingest", "text": "old resume", "consent_upload": true})),
        ))
        .expect("ingest");
        assert!(!ingested.is_error);
        let value = parse_outcome(&ingested);
        assert_eq!(value["applied"], false);
        assert_eq!(value["parsed"]["email"], "ada@example.com");
        assert_eq!(value["costs"]["total_usd"], 0.002);
        let calls = stub.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, HIREBASE_DEP);
        assert_eq!(calls[0].1, "hirebase_embed_resume");
        assert_eq!(calls[0].2, json!({"text": "old resume"}));
        // The persisted profile is unchanged until apply.
        let after_get = parse_outcome(
            &block_on(dispatch(&stub, &dir, "jobs_profile", Map::new())).expect("get"),
        );
        assert!(after_get["profile"]["email"].is_null());

        let applied = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "set", "apply": true, "patch": {"full_name": "Ada L."}})),
        ))
        .expect("apply");
        let value = parse_outcome(&applied);
        assert_eq!(value["profile"]["email"], "ada@example.com");
        assert_eq!(value["profile"]["full_name"], "Ada L.");
        assert_eq!(value["profile"]["skills"], json!(["Rust", "Algorithms"]));

        // A second apply has no pending suggestions.
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "set", "apply": true})),
        ))
        .expect_err("no suggestions");
        assert_eq!(error.code, "invalid_request");

        let reset = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_profile",
                object(json!({"action": "reset"})),
            ))
            .expect("reset"),
        );
        assert!(reset["profile"]["full_name"].is_null());

        // Ingest validation: bad mime type, both text+file, oversize file.
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({
                "action": "ingest", "consent_upload": true,
                "file_base64": "aGk=", "filename": "cv.zip", "mime_type": "application/zip"
            })),
        ))
        .expect_err("mime");
        assert_eq!(error.code, "invalid_request");
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({
                "action": "ingest", "consent_upload": true,
                "text": "x", "file_base64": "aGk=", "filename": "cv.docx",
                "mime_type": "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            })),
        ))
        .expect_err("both");
        assert_eq!(error.code, "invalid_request");
        let big = base64::engine::general_purpose::STANDARD
            .encode(vec![b'a'; MAX_RESUME_UPLOAD_BYTES + 1]);
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({
                "action": "ingest", "consent_upload": true,
                "file_base64": big, "filename": "cv.pdf", "mime_type": "application/pdf"
            })),
        ))
        .expect_err("big");
        assert!(error.message.contains("5 MB"));
    }

    #[test]
    fn resume_brief_validate_save_get_and_embed() {
        let stub = Stub::default();
        let dir = temp_dir("resume");
        let brief = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_create_resume",
                object(json!({"action": "brief", "target_role": "Engineer", "job_id": "job1"})),
            ))
            .expect("brief"),
        );
        assert_eq!(brief["target"]["role"], "Engineer");
        assert_eq!(
            brief["required_sections"]
                .as_array()
                .expect("sections")
                .len(),
            5
        );
        assert_eq!(
            brief["anti_slop"]["banned_phrases"]
                .as_array()
                .expect("banned")
                .len(),
            11
        );

        let validated = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_create_resume",
                object(json!({"action": "validate", "resume": good_resume()})),
            ))
            .expect("validate"),
        );
        assert_eq!(validated["ok"], true);
        assert!(
            validated["warnings"]
                .as_array()
                .expect("warnings")
                .is_empty()
        );

        let bad = "Summary\nI am a passionate engineer.\n";
        let validated = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_create_resume",
                object(json!({"action": "validate", "resume": bad})),
            ))
            .expect("validate"),
        );
        assert_eq!(validated["ok"], false);
        let codes: Vec<&str> = validated["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .filter_map(|warning| warning["code"].as_str())
            .collect();
        assert!(codes.contains(&"banned_phrase"));
        assert!(codes.contains(&"first_person"));

        let saved_bad = block_on(dispatch(
            &stub,
            &dir,
            "jobs_create_resume",
            object(json!({"action": "save", "resume": bad})),
        ))
        .expect("save bad");
        assert!(saved_bad.is_error);
        assert_eq!(parse_outcome(&saved_bad)["saved"], false);
        assert!(!dir.join(RESUME_FILE).exists());

        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_create_resume",
            object(json!({"action": "save", "resume": good_resume(), "job_id": "../escape"})),
        ))
        .expect_err("job id");
        assert_eq!(error.code, "invalid_request");

        let saved = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_create_resume",
                object(json!({"action": "save", "resume": good_resume(), "job_id": "job1"})),
            ))
            .expect("save"),
        );
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["saved"], true);
        assert_eq!(saved["path"], "/data/resume.md");
        assert_eq!(saved["job_path"], "/data/resumes/job1.md");
        assert_eq!(
            std::fs::read_to_string(dir.join("resumes/job1.md")).expect("job resume"),
            good_resume()
        );
        assert!(!dir.join("resume.md.tmp").exists());

        let got = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_create_resume",
                object(json!({"action": "get"})),
            ))
            .expect("get"),
        );
        assert_eq!(got["resume"], good_resume());
        assert_eq!(got["saved"], true);

        // Embed requires consent and a Hirebase call.
        let dir2 = temp_dir("resume-embed");
        let consent = block_on(dispatch(
            &stub,
            &dir2,
            "jobs_create_resume",
            object(json!({"action": "save", "resume": good_resume(), "embed": true})),
        ))
        .expect("consent");
        assert!(consent.is_error);
        assert_eq!(parse_outcome(&consent)["error"], "consent_required");
        assert!(!dir2.join(RESUME_FILE).exists());

        stub.tool(ok_response(
            json!({"resume": {"summary_or_objective": "x"}, "embedding": [0.1, 0.2]}),
            0.002,
        ));
        let embedded = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir2,
                "jobs_create_resume",
                object(json!({
                    "action": "save", "resume": good_resume(),
                    "embed": true, "consent_upload": true
                })),
            ))
            .expect("embed"),
        );
        assert_eq!(embedded["embedded"], true);
        assert_eq!(embedded["costs"]["total_usd"], 0.002);
        let calls = stub.calls();
        assert_eq!(calls.last().expect("call").1, "hirebase_embed_resume");
        let embedding: Value = serde_json::from_str(
            &std::fs::read_to_string(dir2.join(RESUME_EMBEDDING_FILE)).expect("embedding file"),
        )
        .expect("json");
        assert_eq!(embedding["embedding"], json!([0.1, 0.2]));
    }

    #[test]
    fn find_companies_maps_filters_groups_and_tracks_costs() {
        let stub = Stub::default();
        let dir = temp_dir("find-estimate");
        let filter_args = json!({
            "estimate": true,
            "limit": 7,
            "filters": {
                "locations": [{"country": "Germany"}, {"city": "Berlin"}],
                "work_arrangement": "Remote",
                "seniority": ["Senior", "mid"],
                "industry": "Software",
                "job_category": ["Engineering Jobs"],
                "salary_min": 120000,
                "days_ago": 30
            }
        });
        stub.tool(ok_response(
            json!({"cost": 7, "would_bill": 7, "usd": 0.035, "limit": 7, "matching_jobs": null, "note": "x"}),
            0.0,
        ));
        let estimate = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(filter_args),
            ))
            .expect("estimate"),
        );
        assert!(
            estimate["companies"]
                .as_array()
                .expect("companies")
                .is_empty()
        );
        assert_eq!(estimate["estimate"]["would_bill"], 7);
        assert!(estimate["total_matches"].is_null());
        assert_eq!(estimate["costs"]["total_usd"], 0.0);
        let calls = stub.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "hirebase_estimate");
        assert_eq!(
            calls[0].2,
            json!({
                "geo_locations": [{"country": "Germany"}, {"city": "Berlin"}],
                "location_types": ["Remote"],
                "experience": ["Senior", "Mid"],
                "industry": ["Software"],
                "job_category": ["Engineering Jobs"],
                "salary": {"min": 120000},
                "days_ago": 30,
                "limit": 7
            })
        );

        // Estimate with limit 0 returns the total match count; a capped estimate surfaces
        // matching_jobs as total_matches when Hirebase knows it.
        stub.tool(ok_response(
            json!({"cost": 0, "would_bill": 0, "usd": 0.0, "limit": 0, "matching_jobs": 42, "note": "total"}),
            0.0,
        ));
        let total = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(json!({"estimate": true, "limit": 0, "filters": {"work_arrangement": "Remote"}})),
            ))
            .expect("estimate total"),
        );
        assert_eq!(total["total_matches"], 42);
        assert_eq!(total["estimate"]["matching_jobs"], 42);
        let calls = stub.calls();
        assert_eq!(calls[1].2["limit"], 0);
        stub.tool(ok_response(
            json!({"cost": 3, "would_bill": 3, "usd": 0.015, "limit": 7, "matching_jobs": 3, "note": "x"}),
            0.0,
        ));
        let known = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(json!({"estimate": true, "limit": 7, "filters": {"work_arrangement": "Remote"}})),
            ))
            .expect("estimate known"),
        );
        assert_eq!(known["total_matches"], 3);

        // Grouping and open_role mapping from neural search.
        stub.tool(ok_response(
            json!({
                "jobs": [
                    {"_id": "j1", "job_title": "Backend Engineer", "company_name": "Acme", "location_raw": "Berlin", "location_type": "Remote", "salary_range": {"min": 100000}, "application_link": "https://acme.test/j1", "date_posted": "2026-12-01", "description": "Build Rust services.", "requirements_summary": "Rust; PostgreSQL"},
                    {"_id": "j2", "job_title": "Platform Engineer", "company_name": "Acme", "location_raw": null, "location_type": "Hybrid", "salary_range": null, "application_link": "https://acme.test/j2", "date_posted": "2026-12-02"},
                    {"_id": "j3", "job_title": "Rust Engineer", "company_name": "Beta", "location_raw": "Munich", "location_type": "In-Person", "salary_range": null, "application_link": "https://beta.test/j3", "date_posted": "2026-12-03"}
                ]
            }),
            0.015,
        ));
        let found = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(json!({
                    "query": "backend rust engineer",
                    "filters": {"work_arrangement": "Remote"},
                    "limit": 3
                })),
            ))
            .expect("neural"),
        );
        assert_eq!(found["costs"]["total_usd"], 0.015);
        let companies = found["companies"].as_array().expect("companies");
        assert_eq!(companies.len(), 2);
        assert_eq!(companies[0]["name"], "Acme");
        assert_eq!(companies[0]["job_count"], 2);
        assert_eq!(companies[0]["open_roles"][0]["job_id"], "j1");
        assert_eq!(companies[0]["open_roles"][0]["location_raw"], "Berlin");
        assert_eq!(
            companies[0]["open_roles"][0]["description"],
            "Build Rust services."
        );
        assert_eq!(
            companies[0]["open_roles"][0]["requirements"],
            json!(["Rust", "PostgreSQL"])
        );
        assert!(
            companies[0]["open_roles"][1]["description"]
                .as_str()
                .is_none()
        );
        assert_eq!(companies[0]["open_roles"][1]["requirements"], json!([]));
        assert_eq!(
            companies[0]["open_roles"][1]["job_title"],
            "Platform Engineer"
        );
        assert_eq!(companies[1]["name"], "Beta");
        let calls = stub.calls();
        assert_eq!(calls[3].1, "hirebase_neural_search");
        assert_eq!(
            calls[3].2,
            json!({
                "vector": {"query": "backend rust engineer"},
                "limit": 3,
                "lexical": {"location_types": ["Remote"]}
            })
        );

        // Filters only -> hirebase_search_jobs; profiles fetched per company.
        stub.tool(ok_response(
            json!({"jobs": [{"_id": "j1", "job_title": "Backend", "company_name": "Acme"}]}),
            0.005,
        ));
        stub.tool(ok_response(
            json!({"companies": [{"company_name": "Acme", "company_slug": "acme"}]}),
            0.01,
        ));
        let with_profile = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(json!({
                    "filters": {"days_ago": 7},
                    "limit": 5,
                    "include_company_profiles": true
                })),
            ))
            .expect("search"),
        );
        assert_eq!(
            with_profile["companies"][0]["profile"]["company_slug"],
            "acme"
        );
        assert_eq!(with_profile["costs"]["total_usd"], 0.015);
        let calls = stub.calls();
        assert_eq!(calls[4].1, "hirebase_search_jobs");
        assert_eq!(calls[5].1, "hirebase_search_companies");
        assert_eq!(calls[5].2["company_name"], "Acme");

        // use_resume uses the saved resume as the vector query when no embedding exists.
        std::fs::write(dir.join(RESUME_FILE), good_resume()).expect("resume");
        stub.tool(ok_response(json!({"jobs": []}), 0.0));
        let _ = block_on(dispatch(
            &stub,
            &dir,
            "jobs_find_companies",
            object(json!({"use_resume": true, "limit": 2})),
        ))
        .expect("use_resume");
        let calls = stub.calls();
        let vector = &calls[6].2["vector"];
        assert!(
            vector["query"]
                .as_str()
                .expect("query")
                .contains("Ada Lovelace")
        );

        // With a saved embedding, vectors are used instead of the text query.
        std::fs::write(
            dir.join(RESUME_EMBEDDING_FILE),
            r#"{"embedding":[0.1,0.2]}"#,
        )
        .expect("embedding");
        stub.tool(ok_response(json!({"jobs": []}), 0.0));
        let _ = block_on(dispatch(
            &stub,
            &dir,
            "jobs_find_companies",
            object(json!({"use_resume": true, "limit": 2})),
        ))
        .expect("use_resume embedding");
        let calls = stub.calls();
        assert_eq!(calls[7].2["vector"], json!({"vectors": [[0.1, 0.2]]}));

        // Validation errors.
        for bad in [
            json!({"estimate": true, "filters": {"work_arrangement": "Anywhere"}}),
            json!({"estimate": true, "filters": {"seniority": "Principal"}}),
            json!({"estimate": true, "filters": {"bogus": 1}}),
            json!({"estimate": true, "limit": 26}),
            json!({"limit": 0, "filters": {"work_arrangement": "Remote"}}),
            json!({}),
        ] {
            let error = block_on(dispatch(&stub, &dir, "jobs_find_companies", object(bad)))
                .expect_err("invalid");
            assert_eq!(
                (error.status, error.code.as_str()),
                (400, "invalid_request")
            );
        }
    }

    #[test]
    fn contacts_polling_pending_resume_enrich_and_failure() {
        let stub = Stub::default();
        let dir = temp_dir("contacts");
        // Roles mapping.
        assert_eq!(
            map_roles(&["hiring_manager".to_string(), "recruiting".to_string()]).expect("roles"),
            (
                vec!["hiring_manager".to_string()],
                vec!["recruiting".to_string()]
            )
        );
        assert_eq!(
            map_roles(&["function:legal".to_string()]).expect("roles"),
            (Vec::<String>::new(), vec!["legal".to_string()])
        );
        assert!(map_roles(&["bogus".to_string()]).is_err());

        // Immediate finished extraction.
        stub.tool(ok_response(
            json!({"id": "t1", "type": "contacts_extraction", "state": "queued"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({
                "id": "t1",
                "type": "contacts_extraction",
                "state": "finished",
                "result": {
                    "contacts": [
                        {"name": "Jane Doe", "role": "Director of Engineering", "profile_url": "https://linkedin.com/in/jane", "relationship": "hiring_manager", "reason": "Leads the team"},
                        {"name": "Bob HR", "role": "HR Business Partner", "profile_url": null, "relationship": "hr"}
                    ],
                    "reveals": {"email": 0, "phone": 0}
                }
            }),
            0.0,
        ));
        let finished = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({
                    "job_id": "job1",
                    "company": "Acme",
                    "roles": ["hiring_manager", "hr"],
                    "limit": 1
                })),
            ))
            .expect("contacts"),
        );
        assert_eq!(finished["pending"], false);
        assert_eq!(finished["contacts"].as_array().expect("contacts").len(), 1);
        assert_eq!(finished["contacts"][0]["name"], "Jane Doe");
        assert_eq!(finished["contacts"][0]["title"], "Director of Engineering");
        assert_eq!(finished["contacts"][0]["company"], "Acme");
        assert_eq!(
            finished["contacts"][0]["linkedin_url"],
            "https://linkedin.com/in/jane"
        );
        let calls = stub.calls();
        assert_eq!(calls[0].1, "hirebase_contacts");
        assert_eq!(
            calls[0].2,
            json!({"job_id": "job1", "relationships": ["hiring_manager", "hr"]})
        );
        assert_eq!(calls[1].1, "hirebase_task_status");

        // Pending, then resumed by task_id.
        stub.tool(ok_response(
            json!({"id": "t2", "type": "contacts_extraction", "state": "queued"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "t2", "type": "contacts_extraction", "state": "processing"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "t2", "type": "contacts_extraction", "state": "processing"}),
            0.0,
        ));
        let pending = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"job_id": "job2", "wait_ms": 500})),
            ))
            .expect("pending"),
        );
        assert_eq!(pending["pending"], true);
        assert_eq!(pending["task_id"], "t2");
        assert!(pending["contacts"].as_array().expect("contacts").is_empty());

        stub.tool(ok_response(
            json!({
                "id": "t2",
                "type": "contacts_extraction",
                "state": "finished",
                "result": {"contacts": [{"name": "Resumed", "role": "CTO", "profile_url": null}]}
            }),
            0.0,
        ));
        let resumed = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"task_id": "t2", "company": "Acme"})),
            ))
            .expect("resume"),
        );
        assert_eq!(resumed["pending"], false);
        assert_eq!(resumed["contacts"][0]["name"], "Resumed");
        assert_eq!(resumed["contacts"][0]["company"], "Acme");

        // Company resolution costs one job and then submits the extraction.
        stub.tool(ok_response(
            json!({"jobs": [{"_id": "job9", "company_name": "Gamma"}]}),
            0.005,
        ));
        stub.tool(ok_response(
            json!({"id": "t3", "type": "contacts_extraction", "state": "finished", "result": {"contacts": []}}),
            0.0,
        ));
        let resolved = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"company": "Gamma"})),
            ))
            .expect("resolve"),
        );
        assert_eq!(resolved["pending"], false);
        assert_eq!(resolved["company"], "Gamma");
        assert_eq!(resolved["costs"]["total_usd"], 0.005);
        let calls = stub.calls();
        let last_two = &calls[calls.len() - 2..];
        assert_eq!(last_two[0].1, "hirebase_search_jobs");
        assert_eq!(last_two[1].1, "hirebase_contacts");
        assert_eq!(last_two[1].2, json!({"job_id": "job9"}));

        // Enrich: extraction finished with a LinkedIn profile, reveal task finishes.
        stub.tool(ok_response(
            json!({"id": "t4", "type": "contacts_extraction", "state": "finished", "result": {"contacts": [{"name": "Jane", "role": "Director", "profile_url": "https://linkedin.com/in/jane"}]}}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "e1", "type": "enrich_contact", "state": "queued"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "e1", "type": "enrich_contact", "state": "finished", "result": {"email": "jane@acme.test", "email_status": "verified", "profile_url": "https://linkedin.com/in/jane"}}),
            0.0,
        ));
        let enriched = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"job_id": "job5", "enrich": true})),
            ))
            .expect("enrich"),
        );
        assert_eq!(enriched["pending"], false);
        assert_eq!(enriched["contacts"][0]["email"], "jane@acme.test");
        assert_eq!(enriched["contacts"][0]["email_status"], "verified");
        let calls = stub.calls();
        let reveal = calls
            .iter()
            .rev()
            .find(|call| call.1 == "hirebase_contacts")
            .expect("reveal call");
        assert_eq!(reveal.2["linkedin_url"], "https://linkedin.com/in/jane");
        assert_eq!(reveal.2["reveal_email"], true);

        // Enrich pending: returns pending task_id, persists the group, resumes later.
        stub.tool(ok_response(
            json!({"id": "t5", "type": "contacts_extraction", "state": "finished", "result": {"contacts": [{"name": "Jane", "role": "Director", "profile_url": "https://linkedin.com/in/jane"}]}}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "e2", "type": "enrich_contact", "state": "queued"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "e2", "type": "enrich_contact", "state": "processing"}),
            0.0,
        ));
        stub.tool(ok_response(
            json!({"id": "e2", "type": "enrich_contact", "state": "processing"}),
            0.0,
        ));
        let pending_enrich = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"job_id": "job6", "enrich": true, "wait_ms": 300})),
            ))
            .expect("pending enrich"),
        );
        assert_eq!(pending_enrich["pending"], true);
        assert_eq!(pending_enrich["task_id"], "e2");
        assert!(dir.join(CONTACTS_PENDING_FILE).exists());

        stub.tool(ok_response(
            json!({"id": "e2", "type": "enrich_contact", "state": "finished", "result": {"email": "jane@acme.test"}}),
            0.0,
        ));
        let enrich_resumed = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_get_contacts",
                object(json!({"task_id": "e2"})),
            ))
            .expect("resume enrich"),
        );
        assert_eq!(enrich_resumed["pending"], false);
        assert_eq!(enrich_resumed["contacts"][0]["email"], "jane@acme.test");
        assert!(!dir.join(CONTACTS_PENDING_FILE).exists());

        // Failed extraction is an is_error result with the task error code.
        stub.tool(ok_response(
            json!({"id": "t6", "type": "contacts_extraction", "state": "failed", "error_code": "no_contacts_found", "error": "none", "retryable": false, "result": null}),
            0.0,
        ));
        let failed = block_on(dispatch(
            &stub,
            &dir,
            "jobs_get_contacts",
            object(json!({"job_id": "job7"})),
        ))
        .expect("failed");
        assert!(failed.is_error);
        let value = parse_outcome(&failed);
        assert_eq!(value["contacts"], json!([]));
        assert_eq!(value["error"]["code"], "no_contacts_found");

        // Validate wait_ms and missing identifiers.
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_get_contacts",
            object(json!({"job_id": "job1", "wait_ms": 60000})),
        ))
        .expect_err("wait");
        assert_eq!(error.code, "invalid_request");
        let error =
            block_on(dispatch(&stub, &dir, "jobs_get_contacts", Map::new())).expect_err("no id");
        assert_eq!(error.code, "invalid_request");
    }

    #[test]
    fn match_builds_one_decision_request_and_ranks() {
        let stub = Stub::default();
        let dir = temp_dir("match");
        std::fs::write(dir.join(RESUME_FILE), good_resume()).expect("resume");
        let jobs = json!([
            {
                "_id": "j1",
                "job_title": "Backend Engineer",
                "company_name": "Acme",
                "description": "Build Rust services.",
                "requirements_summary": "Rust; Distributed systems; PostgreSQL"
            },
            {
                "job_id": "j2",
                "title": "Platform Engineer",
                "company": "Beta",
                "description_markdown": "Platform work.",
                "requirements": ["Kubernetes"]
            }
        ]);
        stub.decision(json!({
            "schema": "atomic-router.decision.response/v1",
            "answers": [
                {"question_id": "fit_j1", "type": "score", "score": 2.0, "confidence": 0.9, "legend": {"0": "no fit"}, "probabilities": {"2": 0.8}},
                {"question_id": "fit_j2", "type": "score", "score": 3.0, "confidence": 0.5, "legend": {}, "probabilities": {}},
                {"question_id": "must_j1_1", "type": "noul", "noul": 0.95},
                {"question_id": "must_j1_2", "type": "noul", "noul": 0.4},
                {"question_id": "must_j1_3", "type": "noul", "noul": 0.2},
                {"question_id": "must_j2_1", "type": "noul", "noul": 0.7}
            ],
            "usage": {"input_tokens": 1000, "output_tokens": 0, "cached_input_tokens": 0, "measures": {"requests": 1}}
        }));
        let outcome = block_on(dispatch(
            &stub,
            &dir,
            "jobs_match",
            object(json!({"jobs": jobs})),
        ))
        .expect("match");
        assert!(!outcome.is_error);
        let value = parse_outcome(&outcome);
        assert_eq!(value["model"], "jev-latest");
        let matches = value["matches"].as_array().expect("matches");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0]["job_id"], "j2");
        assert_eq!(matches[0]["rank"], 1);
        assert_eq!(matches[0]["score"], 3.0);
        assert_eq!(matches[1]["job_id"], "j1");
        assert_eq!(matches[1]["rank"], 2);
        assert_eq!(matches[1]["must_haves"][0]["requirement"], "Rust");
        assert_eq!(matches[1]["must_haves"][0]["probability"], 0.95);
        assert_eq!(matches[1]["must_haves"].as_array().expect("must").len(), 3);
        assert_eq!(value["costs"]["total_usd"], 0.000042);
        assert_eq!(value["costs"]["items"][0]["estimated"], true);

        let decisions = stub.decision_calls();
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].0, JEV_DEP);
        assert_eq!(decisions[0].1, "jev-latest");
        let request = &decisions[0].2;
        assert_eq!(request["schema"], DECISION_REQUEST_SCHEMA);
        assert_eq!(request["model"], "jev-latest");
        assert_eq!(
            request["state"]["resume"].as_str().expect("resume"),
            good_resume().trim()
        );
        assert_eq!(request["state"]["jobs"][0]["id"], "j1");
        assert_eq!(request["state"]["jobs"][0]["requirements"][0], "Rust");
        let questions = request["questions"].as_array().expect("questions");
        assert_eq!(questions.len(), 2 + 3 + 1);
        assert_eq!(
            questions[0],
            json!({
                "id": "fit_j1",
                "type": "score",
                "prompt": "How well does the resume fit this job? Role: Backend Engineer. Company: Acme.",
                "criteria": ["no fit", "weak", "partial", "strong", "excellent"]
            })
        );
        assert_eq!(questions[1]["id"], "must_j1_1");
        assert_eq!(questions[1]["type"], "noul");
        assert_eq!(
            questions[1]["prompt"],
            "Does the resume satisfy this requirement: Rust?"
        );

        // job_ids are fetched through hirebase_get_job and billed in costs.
        stub.tool(ok_response(
            json!({"_id": "j9", "job_title": "Rust Engineer", "company_name": "Gamma", "description": "x"}),
            0.005,
        ));
        stub.decision(json!({
            "schema": "atomic-router.decision.response/v1",
            "answers": [{"question_id": "fit_j9", "type": "score", "score": 4, "confidence": 0.8}],
            "usage": {"input_tokens": 500, "output_tokens": 0}
        }));
        let fetched = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_match",
                object(json!({"job_ids": ["j9"], "include_must_haves": false})),
            ))
            .expect("fetch"),
        );
        assert_eq!(fetched["matches"][0]["rank"], 1);
        assert!(
            fetched["matches"][0]["must_haves"]
                .as_array()
                .expect("must")
                .is_empty()
        );
        assert_eq!(fetched["costs"]["total_usd"], 0.005 + 0.000021);
        let calls = stub.calls();
        assert_eq!(calls[0].1, "hirebase_get_job");
        assert_eq!(calls[0].2["job_id"], "j9");
        let decisions = stub.decision_calls();
        assert_eq!(decisions[1].2["questions"].as_array().expect("q").len(), 1);

        // Validation: missing resume, > 8 jobs, no jobs, dedupe.
        let empty_dir = temp_dir("match-empty");
        let error = block_on(dispatch(
            &stub,
            &empty_dir,
            "jobs_match",
            object(json!({"jobs": [{"_id": "x"}]})),
        ))
        .expect_err("no resume");
        assert_eq!(error.code, "invalid_request");
        let nine: Vec<Value> = (0..9).map(|i| json!({"_id": format!("j{i}")})).collect();
        let error = block_on(dispatch(
            &stub,
            &empty_dir,
            "jobs_match",
            object(json!({"resume": "r", "jobs": nine})),
        ))
        .expect_err("too many");
        assert!(error.message.contains("at most 8"));
        let error = block_on(dispatch(
            &stub,
            &empty_dir,
            "jobs_match",
            object(json!({"resume": "r"})),
        ))
        .expect_err("none");
        assert_eq!(error.code, "invalid_request");
    }

    #[test]
    fn send_preview_confirm_duplicate_and_resend() {
        let stub = Stub::default();
        let dir = temp_dir("send");
        std::fs::write(dir.join(RESUME_FILE), good_resume()).expect("resume");
        let send_args = json!({
            "to": "jobs@example.com",
            "subject": "Application: Backend Engineer",
            "body": "Hi, attached is my resume.",
            "attachment": {"resume": true},
            "job_id": "j1",
            "company": "Acme"
        });

        // Without confirm: nothing is sent; the preview is a normal (non-error) result.
        let preview_outcome = block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            object(send_args.clone()),
        ))
        .expect("preview");
        assert!(!preview_outcome.is_error);
        let preview = parse_outcome(&preview_outcome);
        assert_eq!(preview["sent"], false);
        assert_eq!(preview["needs_confirmation"], true);
        assert_eq!(preview["warnings"], json!([]));
        assert_eq!(
            preview["message"],
            "show this to the user and call again with confirm:true and the returned preview_hash"
        );
        let preview_hash = preview["preview_hash"]
            .as_str()
            .expect("preview_hash")
            .to_string();
        assert_eq!(preview_hash.len(), 64);
        assert_eq!(preview["preview"]["to"], "jobs@example.com");
        assert_eq!(
            preview["preview"]["subject"],
            "Application: Backend Engineer"
        );
        assert_eq!(preview["preview"]["attachment"]["filename"], "resume.md");
        assert_eq!(
            preview["preview"]["attachment"]["bytes"],
            good_resume().len()
        );
        assert_eq!(
            preview["preview"]["resume_hash"]
                .as_str()
                .expect("hash")
                .len(),
            64
        );
        assert_eq!(preview["preview"]["job_id"], "j1");
        assert!(stub.calls().is_empty());
        assert!(!dir.join(APPLICATIONS_FILE).exists());

        // Confirm: sends through Atomic Mail with the attachment and appends JSONL.
        stub.tool(ok_response(
            json!({"status": "sent", "message_id": "m1", "to": ["jobs@example.com"]}),
            0.0,
        ));
        let mut confirm_args = object(send_args.clone());
        confirm_args.insert("confirm".to_string(), json!(true));
        confirm_args.insert("preview_hash".to_string(), json!(preview_hash));
        let sent = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                confirm_args.clone(),
            ))
            .expect("send"),
        );
        assert_eq!(sent["sent"], true);
        assert_eq!(sent["message_id"], "m1");
        assert_eq!(sent["to"], "jobs@example.com");
        let calls = stub.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, ATOMIC_MAIL_DEP);
        assert_eq!(calls[0].1, "mail_send_email");
        assert_eq!(calls[0].2["to"], "jobs@example.com");
        assert_eq!(calls[0].2["subject"], "Application: Backend Engineer");
        assert_eq!(calls[0].2["body"], "Hi, attached is my resume.");
        let attachment = &calls[0].2["attachments"][0];
        assert_eq!(attachment["filename"], "resume.md");
        assert_eq!(attachment["content_type"], "text/markdown");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(attachment["data_base64"].as_str().expect("base64"))
            .expect("decode");
        assert_eq!(decoded, good_resume().as_bytes());
        let lines: Vec<Value> = std::fs::read_to_string(dir.join(APPLICATIONS_FILE))
            .expect("applications")
            .lines()
            .map(|line| serde_json::from_str(line).expect("json"))
            .collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["job_id"], "j1");
        assert_eq!(lines[0]["to"], "jobs@example.com");
        assert_eq!(lines[0]["filename"], "resume.md");
        assert_eq!(lines[0]["result"]["message_id"], "m1");
        assert_eq!(lines[0]["sent_at"], 0);

        // Duplicate within 24 h: no new send, previous returned.
        let duplicate = block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            confirm_args.clone(),
        ))
        .expect("duplicate");
        assert!(duplicate.is_error);
        let value = parse_outcome(&duplicate);
        assert_eq!(value["duplicate"], true);
        assert_eq!(value["previous"]["result"]["message_id"], "m1");
        assert_eq!(stub.calls().len(), 1);

        // resend:true bypasses the duplicate guard.
        stub.tool(ok_response(
            json!({"status": "sent", "message_id": "m2", "to": ["jobs@example.com"]}),
            0.0,
        ));
        let mut resend_args = confirm_args.clone();
        resend_args.insert("resend".to_string(), json!(true));
        let sent = parse_outcome(
            &block_on(dispatch(&stub, &dir, "jobs_send_resume", resend_args)).expect("resend"),
        );
        assert_eq!(sent["sent"], true);
        assert_eq!(sent["message_id"], "m2");
        assert_eq!(
            std::fs::read_to_string(dir.join(APPLICATIONS_FILE))
                .expect("applications")
                .lines()
                .count(),
            2
        );

        // After 24 h the same send is allowed without resend (with a fresh preview,
        // because the earlier preview is older than the 30-minute TTL).
        stub.clock.set(24 * 60 * 60 * 1000 + 1);
        let fresh = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(send_args.clone()),
            ))
            .expect("fresh preview"),
        );
        confirm_args.insert("preview_hash".to_string(), fresh["preview_hash"].clone());
        stub.tool(ok_response(
            json!({"status": "sent", "message_id": "m3", "to": ["jobs@example.com"]}),
            0.0,
        ));
        let sent = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                confirm_args.clone(),
            ))
            .expect("after window"),
        );
        assert_eq!(sent["message_id"], "m3");

        // A different recipient is not a duplicate.
        stub.tool(ok_response(
            json!({"status": "sent", "message_id": "m4", "to": ["other@example.com"]}),
            0.0,
        ));
        let mut other = confirm_args.clone();
        other.insert("to".to_string(), json!(["other@example.com"]));
        let other_preview = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({
                    "to": ["other@example.com"],
                    "subject": "Application: Backend Engineer",
                    "body": "Hi, attached is my resume.",
                    "attachment": {"resume": true},
                    "job_id": "j1",
                    "company": "Acme"
                })),
            ))
            .expect("other preview"),
        );
        other.insert(
            "preview_hash".to_string(),
            other_preview["preview_hash"].clone(),
        );
        let sent = parse_outcome(
            &block_on(dispatch(&stub, &dir, "jobs_send_resume", other)).expect("other recipient"),
        );
        assert_eq!(sent["message_id"], "m4");

        // Failed mail is not appended.
        stub.tool(error_response(
            json!({"content": [{"type": "text", "text": "nope"}]}),
        ));
        let mut failing = confirm_args.clone();
        failing.insert("job_id".to_string(), json!("j2"));
        let failing_preview = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({
                    "to": "jobs@example.com",
                    "subject": "Application: Backend Engineer",
                    "body": "Hi, attached is my resume.",
                    "attachment": {"resume": true},
                    "job_id": "j2",
                    "company": "Acme"
                })),
            ))
            .expect("failing preview"),
        );
        failing.insert(
            "preview_hash".to_string(),
            failing_preview["preview_hash"].clone(),
        );
        let failed =
            block_on(dispatch(&stub, &dir, "jobs_send_resume", failing)).expect("failed mail");
        assert!(failed.is_error);
        assert_eq!(parse_outcome(&failed)["sent"], false);
        assert_eq!(
            std::fs::read_to_string(dir.join(APPLICATIONS_FILE))
                .expect("applications")
                .lines()
                .count(),
            4
        );

        // S-02: a bare confirm:true without preview_hash is rejected before sending.
        let mut bare_confirm = object(send_args.clone());
        bare_confirm.insert("confirm".to_string(), json!(true));
        let error = block_on(dispatch(&stub, &dir, "jobs_send_resume", bare_confirm))
            .expect_err("bare confirm");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("preview_hash"), "{}", error.message);

        // S-02: a preview_hash for content A cannot confirm content B.
        let preview_a = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({"to": "mismatch@example.com", "subject": "Hi", "body": "v1"})),
            ))
            .expect("preview A"),
        );
        let mut mismatch = object(json!({
            "to": "mismatch@example.com",
            "subject": "Hi",
            "body": "v2",
            "confirm": true,
            "preview_hash": preview_a["preview_hash"].clone(),
        }));
        mismatch.insert("confirm".to_string(), json!(true));
        let error =
            block_on(dispatch(&stub, &dir, "jobs_send_resume", mismatch)).expect_err("mismatch");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("preview_hash"), "{}", error.message);

        // S-02: a preview older than 30 minutes is stale.
        stub.clock.set(stub.clock.get() + 31 * 60 * 1000);
        let stale_preview = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({"to": "stale@example.com", "subject": "Hi", "body": "B"})),
            ))
            .expect("stale preview"),
        );
        stub.clock.set(stub.clock.get() + 31 * 60 * 1000);
        let mut stale = object(json!({
            "to": "stale@example.com",
            "subject": "Hi",
            "body": "B",
            "confirm": true,
            "preview_hash": stale_preview["preview_hash"].clone(),
        }));
        stale.insert("confirm".to_string(), json!(true));
        let error = block_on(dispatch(&stub, &dir, "jobs_send_resume", stale)).expect_err("stale");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("stale"), "{}", error.message);

        // Attachment validation: explicit base64 and 1 MB limit; recipient validation.
        let explicit = json!({
            "to": ["a@example.com", "b@example.com"],
            "subject": "Hi",
            "body": "Body",
            "attachment": {"filename": "cv.txt", "data_base64": "aGVsbG8="}
        });
        let preview = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(explicit.clone()),
            ))
            .expect("explicit preview"),
        );
        assert_eq!(preview["preview"]["attachment"]["filename"], "cv.txt");
        assert_eq!(preview["preview"]["attachment"]["bytes"], 5);
        assert_eq!(
            preview["preview"]["to"],
            json!(["a@example.com", "b@example.com"])
        );

        let too_big =
            base64::engine::general_purpose::STANDARD.encode(vec![b'a'; MAX_ATTACHMENT_BYTES + 1]);
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            object(json!({
                "to": "a@example.com", "subject": "Hi", "body": "B",
                "attachment": {"filename": "big.bin", "data_base64": too_big}
            })),
        ))
        .expect_err("too big");
        assert!(error.message.contains("1 MB"));
        for bad_email in [
            "not-an-email",
            "test-agent@atomicmail",
            "a@b",
            "a@b..com",
            "a @b.com",
        ] {
            let error = block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({
                    "to": bad_email, "subject": "Hi", "body": "B"
                })),
            ))
            .expect_err("email");
            assert_eq!(error.code, "invalid_request");
            assert!(
                error.message.contains("local@domain.tld"),
                "{}",
                error.message
            );
        }
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            object(json!({
                "to": "a@example.com", "reply_to": "nope@x", "subject": "Hi", "body": "B"
            })),
        ))
        .expect_err("reply_to");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("reply_to"));

        // A preview with no attachment warns and leaves attachment null.
        let bare = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({"to": "a@example.com", "subject": "Hi", "body": "B"})),
            ))
            .expect("bare preview"),
        );
        assert_eq!(bare["sent"], false);
        assert_eq!(bare["needs_confirmation"], true);
        assert!(bare["preview"]["attachment"].is_null());
        assert!(
            bare["warnings"][0]
                .as_str()
                .expect("warning")
                .contains("no attachment")
        );
        let many: Vec<String> = (0..51).map(|i| format!("u{i}@example.com")).collect();
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            object(json!({"to": many, "subject": "Hi", "body": "B"})),
        ))
        .expect_err("too many");
        assert!(error.message.contains("50"));
    }

    #[test]
    fn atomic_data_writes_leave_no_temp_files_and_overwrite() {
        let dir = temp_dir("atomic");
        write_bytes_atomic(&dir, "a/b.txt", b"one").expect("write");
        write_bytes_atomic(&dir, "a/b.txt", b"two").expect("overwrite");
        assert_eq!(std::fs::read(dir.join("a/b.txt")).expect("read"), b"two");
        assert!(!dir.join("a/b.txt.tmp").exists());
        assert!(!dir.join("b.txt.tmp").exists());
        append_application(&dir, &json!({"n": 1})).expect("append");
        append_application(&dir, &json!({"n": 2})).expect("append");
        let parsed = load_applications(&dir);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1]["n"], 2);
        assert!(!dir.join("applications.jsonl.tmp").exists());
        // Application records are not rewritten when corrupt lines exist.
        let mut corrupted = std::fs::read_to_string(dir.join(APPLICATIONS_FILE)).expect("read");
        corrupted.push_str("not json\n");
        std::fs::write(dir.join(APPLICATIONS_FILE), corrupted).expect("corrupt");
        assert_eq!(load_applications(&dir).len(), 2);
    }

    fn match_answers() -> Value {
        json!({
            "schema": "atomic-router.decision.response/v1",
            "answers": [
                {"question_id": "fit_j1", "type": "score", "score": 2.5, "confidence": 0.8, "legend": {"2": "partial"}, "probabilities": {"2": 0.5}},
                {"question_id": "must_j1_1", "type": "noul", "noul": 0.9},
                {"question_id": "must_j1_2", "type": "noul", "noul": 0.3}
            ],
            "usage": {"input_tokens": 1000, "output_tokens": 0}
        })
    }

    #[test]
    fn match_object_input_and_job_ids_score_the_same_job_text() {
        let stub = Stub::default();
        let dir = temp_dir("match-equivalent");
        std::fs::write(dir.join(RESUME_FILE), good_resume()).expect("resume");
        let job = json!({
            "_id": "j1",
            "job_title": "Backend Engineer",
            "company_name": "Acme",
            "description": "Build Rust services and PostgreSQL pipelines.",
            "requirements_summary": "Rust; PostgreSQL"
        });

        // A search result role object carries compact description + requirements.
        stub.tool(ok_response(json!({"jobs": [job.clone()]}), 0.005));
        let found = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_find_companies",
                object(json!({"query": "backend engineer", "limit": 1})),
            ))
            .expect("search"),
        );
        let role = found["companies"][0]["open_roles"][0].clone();
        assert_eq!(role["description"], job["description"]);
        assert_eq!(role["requirements"], json!(["Rust", "PostgreSQL"]));

        // Object path: no refetch, one decision call.
        stub.decision(match_answers());
        let via_object = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_match",
                object(json!({"jobs": [role.clone()]})),
            ))
            .expect("match object"),
        );
        assert_eq!(via_object["refetched_job_ids"], json!([]));
        assert_eq!(via_object["costs"]["total_usd"], 0.000042);
        assert_eq!(
            via_object["costs"]["items"]
                .as_array()
                .expect("items")
                .len(),
            1
        );
        let after_object = stub.calls();
        assert_eq!(after_object.len(), 1, "object path must not refetch");

        // job_ids path: one get_job refetch, same decision state and scores.
        stub.tool(ok_response(job.clone(), 0.005));
        stub.decision(match_answers());
        let via_ids = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_match",
                object(json!({"job_ids": ["j1"]})),
            ))
            .expect("match ids"),
        );
        assert_eq!(
            via_ids["matches"][0]["score"],
            via_object["matches"][0]["score"]
        );
        assert_eq!(
            via_ids["matches"][0]["must_haves"],
            via_object["matches"][0]["must_haves"]
        );
        assert_eq!(via_ids["refetched_job_ids"], json!([]));
        assert_eq!(via_ids["costs"]["total_usd"], 0.005042);
        let decisions = stub.decision_calls();
        assert_eq!(decisions.len(), 2);
        assert_eq!(
            decisions[0].2["state"]["jobs"],
            decisions[1].2["state"]["jobs"]
        );
        assert_eq!(decisions[0].2["questions"], decisions[1].2["questions"]);

        // An object lacking job text is refetched (cost + note + refetched_job_ids).
        stub.tool(ok_response(job.clone(), 0.005));
        stub.decision(match_answers());
        let legacy = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_match",
                object(json!({"jobs": [{"_id": "j1", "job_title": "Backend Engineer", "company_name": "Acme"}]})),
            ))
            .expect("legacy object"),
        );
        assert_eq!(legacy["refetched_job_ids"], json!(["j1"]));
        assert_eq!(legacy["costs"]["total_usd"], 0.005042);
        assert!(
            legacy["costs"]["note"]
                .as_str()
                .expect("note")
                .contains("hirebase_get_job")
        );
        assert_eq!(
            stub.decision_calls()[2].2["state"]["jobs"],
            decisions[0].2["state"]["jobs"]
        );
        let calls = stub.calls();
        assert_eq!(calls.last().expect("last call").1, "hirebase_get_job");

        // An object with neither text nor id cannot be scored.
        let error = block_on(dispatch(
            &stub,
            &dir,
            "jobs_match",
            object(json!({"jobs": [{"job_title": "No id"}]})),
        ))
        .expect_err("no id");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("no job text"));
    }

    #[test]
    fn ingest_falls_back_to_local_text_parse_and_reports_embed_quota() {
        let stub = Stub::default();
        let dir = temp_dir("ingest-quota");
        let quota = || {
            provider_error(
                429,
                "limit_exceeded",
                "You've reached your plan's included usage of 0 for this period. Upgrade at /v2/billing/portal to continue.",
            )
        };
        // Text ingest on a Free plan: local parse, no upload, suggestions saved.
        stub.tool_error(quota());
        let outcome = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "ingest", "text": good_resume(), "consent_upload": true})),
        ))
        .expect("ingest text");
        assert!(!outcome.is_error);
        let value = parse_outcome(&outcome);
        assert_eq!(value["parsed_locally"], true);
        assert_eq!(value["uploaded"], false);
        assert_eq!(value["applied"], false);
        assert_eq!(value["parsed"]["full_name"], "Ada Lovelace");
        assert_eq!(value["parsed"]["email"], "ada@example.com");
        assert_eq!(value["parsed"]["phone"], "+44 20 7946 0958");
        assert_eq!(
            value["parsed"]["skills"],
            json!(["Rust", "Python", "Algorithms"])
        );
        let note = value["note"].as_str().expect("note");
        for needle in [
            "0 resume embeds",
            "m_resume_embeds",
            "https://api.hirebase.org/v2/billing/portal",
            "jobs_profile",
        ] {
            assert!(note.contains(needle), "note missing {needle}: {note}");
        }
        assert_eq!(value["embed_error"]["code"], "limit_exceeded");
        assert_eq!(value["costs"]["total_usd"], 0.0);
        assert!(dir.join("profile_suggestions.json").exists());

        // Suggestions are still applicable with set apply:true.
        let applied = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_profile",
                object(json!({"action": "set", "apply": true})),
            ))
            .expect("apply local"),
        );
        assert_eq!(applied["profile"]["email"], "ada@example.com");

        // File ingest on a Free plan: actionable error with the set alternative.
        stub.tool_error(quota());
        let file = block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({
                "action": "ingest", "consent_upload": true,
                "file_base64": "aGk=", "filename": "cv.pdf", "mime_type": "application/pdf"
            })),
        ))
        .expect("ingest file");
        assert!(file.is_error);
        let value = parse_outcome(&file);
        assert_eq!(value["error"], "embed_failed");
        assert_eq!(value["code"], "limit_exceeded");
        assert!(value["parsed"].is_null());
        assert_eq!(value["applied"], false);
        let message = value["message"].as_str().expect("message");
        for needle in [
            "0 resume embeds",
            "m_resume_embeds",
            "https://api.hirebase.org/v2/billing/portal",
            "jobs_profile",
        ] {
            assert!(
                message.contains(needle),
                "message missing {needle}: {message}"
            );
        }
        assert!(
            value["note"]
                .as_str()
                .expect("note")
                .contains("jobs_profile set")
        );
        let calls = stub.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].1, "hirebase_embed_resume");

        // Resume save embed on a Free plan still saves and explains the failed embed.
        let embed_dir = temp_dir("ingest-embed-quota");
        stub.tool_error(quota());
        let saved = parse_outcome(
            &block_on(dispatch(
                &stub,
                &embed_dir,
                "jobs_create_resume",
                object(json!({
                    "action": "save", "resume": good_resume(),
                    "embed": true, "consent_upload": true
                })),
            ))
            .expect("save embed quota"),
        );
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["saved"], true);
        assert_eq!(saved["embedded"], false);
        assert_eq!(saved["embed_error"]["code"], "limit_exceeded");
        assert!(
            saved["note"]
                .as_str()
                .expect("note")
                .contains("0 resume embeds")
        );
        assert!(!embed_dir.join(RESUME_EMBEDDING_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn data_files_are_0600_inside_0700_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| -> u32 {
            std::fs::metadata(path)
                .unwrap_or_else(|error| panic!("metadata {}: {error}", path.display()))
                .permissions()
                .mode()
                & 0o777
        };
        let stub = Stub::default();
        let dir = temp_dir("perms");
        block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "set", "patch": {"full_name": "Ada Lovelace"}})),
        ))
        .expect("profile");
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("profile.json")), 0o600);
        block_on(dispatch(
            &stub,
            &dir,
            "jobs_create_resume",
            object(json!({"action": "save", "resume": good_resume(), "job_id": "job1"})),
        ))
        .expect("resume");
        assert_eq!(mode(&dir.join(RESUME_FILE)), 0o600);
        assert_eq!(mode(&dir.join("resumes")), 0o700);
        assert_eq!(mode(&dir.join("resumes/job1.md")), 0o600);
        block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "ingest", "text": good_resume(), "consent_upload": true})),
        ))
        .expect("consent prompt");
        stub.tool_error(provider_error(429, "limit_exceeded", "quota"));
        block_on(dispatch(
            &stub,
            &dir,
            "jobs_profile",
            object(json!({"action": "ingest", "text": good_resume(), "consent_upload": true})),
        ))
        .expect("ingest");
        assert_eq!(mode(&dir.join("profile_suggestions.json")), 0o600);
        let preview = parse_outcome(
            &block_on(dispatch(
                &stub,
                &dir,
                "jobs_send_resume",
                object(json!({
                    "to": "a@example.com", "subject": "Hi", "body": "B",
                    "attachment": {"resume": true}
                })),
            ))
            .expect("preview"),
        );
        assert_eq!(mode(&dir.join(PENDING_SEND_FILE)), 0o600);
        stub.tool(ok_response(
            json!({"status": "sent", "message_id": "m1"}),
            0.0,
        ));
        block_on(dispatch(
            &stub,
            &dir,
            "jobs_send_resume",
            object(json!({
                "to": "a@example.com", "subject": "Hi", "body": "B",
                "attachment": {"resume": true}, "confirm": true,
                "preview_hash": preview["preview_hash"].clone()
            })),
        ))
        .expect("send");
        assert_eq!(mode(&dir.join(APPLICATIONS_FILE)), 0o600);
    }
}
