//! Opaque `tool` entries on the Hirebase API (D130).
//!
//! Sixteen entries, kind `tool`:
//! `hirebase_estimate`, `hirebase_usage`, `hirebase_search_jobs`, `hirebase_neural_search`,
//! `hirebase_get_job`, `hirebase_lookup_jobs`, `hirebase_insights`,
//! `hirebase_salary_benchmark`, `hirebase_task_status`, `hirebase_search_companies`,
//! `hirebase_get_company`, `hirebase_company_jobs`, `hirebase_embed_resume`,
//! `hirebase_job_categories`, `hirebase_industries`, `hirebase_contacts`. Every entry has a real
//! `input_schema` and `output_schema`; request `atomic-router.opaque.request/v1`
//! `{arguments}`, response `atomic-router.opaque.response/v1` with the upstream JSON as a
//! text content block, `measures.calls = 1` and `measures.usd` from Hirebase's published
//! per-unit prices ($0.005/job, $0.01/company, $0.01/insights, $0.25/salary benchmark,
//! $0.002/resume embed; 0 for free endpoints). Hirebase error bodies `{detail}` (+
//! `X-Billing-Code` / body `code`) map to `provider-error {status, code, message}`.

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use base64::Engine as _;
use serde_json::{Map, Value, json};

use crate::{
    CallResult, Invocation, OPAQUE_REQUEST_SCHEMA, OPAQUE_RESPONSE_SCHEMA, ProviderError,
    http_fetch, json_bytes, parse_json_body, percent_encode, price_rules, provider_error, truncate,
};

const JOB_USD: f64 = 0.005;
const COMPANY_USD: f64 = 0.01;
const INSIGHTS_USD: f64 = 0.01;
const SALARY_BENCHMARK_USD: f64 = 0.25;
const RESUME_EMBED_USD: f64 = 0.002;

/// Poll budget stays inside the host `tool_run_ms` deadline (60 s default).
const TOOL_POLL_BUDGET_MS: u64 = 40_000;
const DEFAULT_WAIT_MS: u64 = 30_000;
const POLL_START_MS: u64 = 1_000;
const POLL_MAX_MS: u64 = 3_000;

const MAX_RESUME_BYTES: usize = 5 * 1024 * 1024;
const MULTIPART_BOUNDARY: &str = "----atomic-router-hirebase-7f3a9c2e";

// ---------------------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------------------

fn job_filters_object() -> Map<String, Value> {
    let value = json!({
        "job_titles": {"type": "array", "items": {"type": "string"}, "description": "Titles to match (OR'd). Unquoted multi-word matches all words, quoted matches the exact phrase, a '-' prefix excludes."},
        "keywords": {"type": "array", "items": {"type": "string"}, "description": "1-3 word terms matched in description, technologies, skills and benefits; a '-' prefix excludes."},
        "company_keywords": {"type": "array", "items": {"type": "string"}, "description": "Keywords matched in company descriptions, services and products."},
        "location_types": {"type": "array", "items": {"type": "string", "enum": ["Remote", "Hybrid", "In-Person"]}},
        "geo_locations": {"type": "array", "items": {"type": "object", "properties": {"city": {"type": "string"}, "region": {"type": "string"}, "country": {"type": "string"}}, "additionalProperties": true}, "description": "Structured locations; a job matches if any of its locations fit."},
        "geofilter_params": {"type": "object", "properties": {"mode": {"type": "string", "enum": ["auto", "weak", "strict", "box"]}, "radius": {"type": "number"}, "unit": {"type": "string", "enum": ["mi", "km", "degrees"]}}, "additionalProperties": false},
        "experience": {"type": "array", "items": {"type": "string", "enum": ["Entry", "Junior", "Mid", "Senior", "Executive"]}},
        "experience_levels": {"type": "array", "items": {"type": "string"}},
        "yoe": {"type": "object", "properties": {"min": {"type": "number"}, "max": {"type": "number"}}, "additionalProperties": false},
        "include_yoe": {"type": "string", "enum": ["true", "false"]},
        "company_types": {"type": "array", "items": {"type": "string", "enum": ["1-10", "11-50", "51-200", "201-500", "501-1000", "1001-5000", "5001-10000", "10000+"]}, "description": "Hiring company headcount buckets."},
        "funding_types": {"type": "array", "items": {"type": "string"}},
        "total_funding": {"type": "object", "properties": {"min": {"type": "number"}, "max": {"type": "number"}}, "additionalProperties": false},
        "funded_after": {"type": "string", "description": "YYYY-MM-DD"},
        "company_names": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "company_domains": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "company_hq_countries": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "company_tickers": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "date_posted": {"type": "string", "description": "YYYY-MM-DD; jobs posted on or after."},
        "days_ago": {"type": "integer", "minimum": 1, "description": "Jobs posted in the last n days."},
        "month": {"type": "string", "description": "YYYY-MM (accepted but not currently applied)."},
        "date_posted_from": {"type": "string"},
        "date_posted_to": {"type": "string"},
        "ingested_after": {"type": "string", "description": "ISO-8601 datetime; jobs Hirebase first saved at or after."},
        "ingested_before": {"type": "string"},
        "salary": {"type": "object", "properties": {"min": {"type": "number"}, "max": {"type": "number"}}, "additionalProperties": false},
        "include_no_salary": {"type": "string", "enum": ["true", "false"]},
        "currency": {"type": "string", "description": "ISO currency code for the salary filter, e.g. USD."},
        "job_types": {"type": "array", "items": {"type": "string", "enum": ["Full Time", "Part Time", "Contract", "Internship"]}},
        "job_category": {"type": "array", "items": {"type": "string"}},
        "industry": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "sub_industry": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "exclude_industry": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "visa": {"type": "string", "enum": ["true", "false"]},
        "signals": {"type": "array", "items": {"type": "string", "enum": ["reposted", "long_open"]}},
        "technology_slugs": {"type": "array", "items": {"type": "string"}},
        "include_expired": {"type": "string", "enum": ["true", "false"]},
        "hide_seen_jobs": {"type": "string", "enum": ["true", "false"]},
        "hide_recruiting_agencies": {"type": "string", "enum": ["true", "false"]},
        "filter_incomplete_jobs": {"type": "string", "enum": ["true", "false"]},
        "return_raw_description": {"type": "string", "enum": ["true", "false"]},
        "return_markdown_description": {"type": "boolean"},
        "company_slugs": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "job_slug": {"type": "string"},
        "job_board": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "exclude_job_board": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "exclude_companies": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
        "exclude_company_lists": {"type": "array", "items": {"type": "string"}},
        "sort_by": {"type": "string", "enum": ["relevance", "date_posted", "first_ingested", "salary", "yoe"]},
        "sort_order": {"type": "string", "enum": ["asc", "desc"]},
        "page": {"type": "integer", "minimum": 1, "default": 1},
        "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10, "description": "Jobs per page (max 100). Each job returned bills 1 job ($0.005)."},
        "cursor": {"type": "string", "description": "next_cursor from the previous response (same body, without page)."}
    });
    value.as_object().cloned().unwrap_or_default()
}

fn estimate_input() -> Value {
    let mut properties = job_filters_object();
    properties.insert(
        "limit".to_string(),
        json!({"type": "integer", "minimum": 0, "maximum": 100, "default": 10, "description": "Jobs the search would bill: min(limit, total matches). Send 0 for the total match count."}),
    );
    json!({"type": "object", "properties": properties, "additionalProperties": true})
}

fn search_jobs_input() -> Value {
    json!({"type": "object", "properties": job_filters_object(), "additionalProperties": true})
}

fn neural_search_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "vector": {
                "type": "object",
                "description": "Semantic query: send one of query, job_ids, artifact_id or vectors (768-dim), or {} to rank by lexical filters only.",
                "properties": {
                    "query": {"type": "string", "description": "Natural-language query encoded into a vector for similarity matching."},
                    "job_ids": {"type": "array", "items": {"type": "string"}, "description": "More like these: the embeddings of these job _ids are the query."},
                    "artifact_id": {"type": "string", "description": "Embedding artifact id (e.g. an uploaded resume)."},
                    "vectors": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}, "description": "Explicit embedding vectors (each 768 numbers)."},
                    "score_threshold": {"type": "number", "minimum": 0, "maximum": 1, "default": 0, "description": "Minimum similarity score (0-1)."}
                },
                "additionalProperties": false
            },
            "lexical": {
                "type": "object",
                "description": "Traditional filters, same shape as hirebase_search_jobs.",
                "properties": job_filters_object(),
                "additionalProperties": true
            },
            "page": {"type": "integer", "minimum": 1, "default": 1},
            "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10, "description": "Jobs per page; each job returned bills 1 job ($0.005)."}
        },
        "required": ["vector"],
        "additionalProperties": false
    })
}

fn get_job_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "job_id": {"type": "string", "minLength": 1, "description": "The job's MongoDB ObjectId (_id from search, neural search or lookup)."},
            "return_markdown_description": {"type": "boolean", "default": false, "description": "Fill description_markdown with the full original description as clean Markdown."}
        },
        "required": ["job_id"],
        "additionalProperties": false
    })
}

fn lookup_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "urls": {
                "type": "array",
                "minItems": 1,
                "maxItems": 100,
                "items": {"type": "string", "minLength": 1, "maxLength": 2048},
                "description": "1-100 posting URLs (ATS/careers page, Greenhouse/Lever/Ashby/LinkedIn links)."
            }
        },
        "required": ["urls"],
        "additionalProperties": false
    })
}

fn insights_input() -> Value {
    let mut properties = job_filters_object();
    properties.insert(
        "top_companies_limit".to_string(),
        json!({"type": "integer", "minimum": 1, "maximum": 50, "default": 10, "description": "Entries to return in top_companies (1-50)."}),
    );
    json!({"type": "object", "properties": properties, "additionalProperties": true})
}

fn salary_benchmark_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "public_url": {"type": "string", "description": "Public job-posting URL to benchmark; role attributes are extracted from it. Takes precedence over job_title."},
            "job_title": {"type": "string", "description": "Primary job title when no public_url is given."},
            "job_titles": {"type": "array", "items": {"type": "string"}, "description": "Additional titles in the same occupational area."},
            "yoe_range": {"type": "object", "properties": {"min": {"type": "number"}, "max": {"type": "number"}}, "additionalProperties": false},
            "description": {"type": "string", "description": "Job description or notes used to expand the query."},
            "salary_range": {"type": "object", "properties": {"min": {"type": "number"}, "max": {"type": "number"}, "currency": {"type": "string"}, "period": {"type": "string"}}, "additionalProperties": false, "description": "Proposed posted range to rank against the market."},
            "geo_locations": {"type": "array", "items": {"type": "object", "properties": {"city": {"type": "string"}, "region": {"type": "string"}, "country": {"type": "string"}}, "additionalProperties": true}},
            "location_types": {"type": "array", "items": {"type": "string", "enum": ["Remote", "Hybrid", "In-Person"]}},
            "industry": {"type": "array", "items": {"type": "string"}},
            "sub_industry": {"type": "array", "items": {"type": "string"}},
            "experience_levels": {"type": "array", "items": {"type": "string"}},
            "days_ago": {"type": "integer", "minimum": 1, "maximum": 365, "default": 90, "description": "Lookback window in days."},
            "include_expired": {"type": "boolean", "default": true, "description": "Include jobs that closed inside the window."},
            "notify": {"type": "boolean", "default": false, "description": "Email when the report is ready."},
            "wait_ms": {"type": "integer", "minimum": 0, "maximum": 40000, "default": 30000, "description": "Plugin-side: max time to wait for the task to finish before returning the task object (0 returns immediately; poll hirebase_task_status)."}
        },
        "anyOf": [{"required": ["public_url"]}, {"required": ["job_title"]}],
        "additionalProperties": false
    })
}

fn task_status_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "task_id": {"type": "string", "minLength": 1, "description": "Task UUID returned by hirebase_salary_benchmark or another async Hirebase endpoint."}
        },
        "required": ["task_id"],
        "additionalProperties": false
    })
}

fn search_companies_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "company_name": {"type": "string", "description": "Exact or partial company name match."},
            "query": {"type": "string", "description": "Full-text search across company name, description, products/services, tech stack and culture."},
            "keywords": {"type": "array", "items": {"type": "string"}},
            "company_link": {"type": "string"},
            "linkedin_link": {"type": "string"},
            "industries": {"type": "array", "items": {"type": "string"}},
            "subindustries": {"type": "array", "items": {"type": "string"}},
            "company_types": {"type": "array", "items": {"type": "string", "enum": ["1-10", "11-50", "51-200", "201-500", "501-1000", "1001-5000", "5001-10000", "10000+"]}},
            "types": {"type": "array", "items": {"type": "string", "enum": ["Startup", "Enterprise", "Mid-Size", "Small Business", "Non-Profit", "Government", "Franchise", "Academic", "Other"]}},
            "hq_geolocations": {"type": "array", "items": {"type": "object", "properties": {"city": {"type": "string"}, "region": {"type": "string"}, "country": {"type": "string"}}, "additionalProperties": true}},
            "parent_company": {"type": "string"},
            "is_3rd_party_agency": {"type": "boolean"},
            "is_recruiting_agency": {"type": "boolean"},
            "hide_recruiter_agencies": {"type": "boolean", "default": true},
            "funding_types": {"type": "array", "items": {"type": "string"}},
            "technology_slugs": {"type": "array", "items": {"type": "string"}},
            "hiring_job_titles": {"type": "array", "items": {"type": "string"}, "description": "Only companies with an open job whose title matches one of these (up to 25)."},
            "hiring_within_days": {"type": "integer", "minimum": 1, "maximum": 365},
            "hiring_jobs": {"type": "object", "description": "Search Jobs filters for the company's open jobs.", "additionalProperties": true},
            "company_slugs": {"type": "array", "items": {"type": "string"}},
            "include": {"type": "array", "items": {"type": "string", "enum": ["open_jobs", "technologies"]}},
            "sort_by": {"type": "string", "enum": ["hottest", "relevance", "clout", "rated", "size", "newest"]},
            "sort_order": {"type": "string", "enum": ["asc", "desc"]},
            "page": {"type": "integer", "minimum": 1, "default": 1},
            "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10, "description": "Companies per page (max 100); each company returned bills 1 company ($0.01)."}
        },
        "additionalProperties": true
    })
}

fn get_company_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "company_slug": {"type": "string", "minLength": 1, "description": "Company slug from hirebase_search_companies or a job's company_slug."}
        },
        "required": ["company_slug"],
        "additionalProperties": false
    })
}

fn company_jobs_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "company_slug": {"type": "string", "minLength": 1, "description": "Company slug."},
            "page": {"type": "integer", "minimum": 1, "default": 1},
            "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10, "description": "Jobs per page; each job returned bills 1 job ($0.005)."},
            "sort_by": {"type": "string", "enum": ["date_posted", "relevance", "salary", "yoe"], "description": "Accepted but not currently applied by Hirebase."},
            "sort_order": {"type": "string", "enum": ["asc", "desc"]},
            "job_board": {"type": "string", "description": "Source job board, e.g. Greenhouse, Lever, iCIMS, Workable."},
            "job_category": {"type": "string", "description": "Job category, e.g. Engineering Jobs."}
        },
        "required": ["company_slug"],
        "additionalProperties": true
    })
}

fn embed_resume_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "text": {"type": "string", "description": "Plain-text resume content (sent as text/plain). Send exactly one of text or file_base64."},
            "file_base64": {"type": "string", "description": "Base64 resume file (PDF, DOC/DOCX, text or HTML, max 5 MB)."},
            "filename": {"type": "string", "description": "File name for file_base64 (default resume.txt for text; used to infer the MIME type)."},
            "mime_type": {"type": "string", "description": "Part Content-Type: application/pdf, text/plain, text/html or the DOCX/DOC type."}
        },
        "additionalProperties": false
    })
}

fn job_categories_input() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn industries_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "industry": {"type": "string", "description": "Top-level industry to list subindustries for; omit to list top-level industries."}
        },
        "additionalProperties": false
    })
}

fn contacts_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "job_id": {"type": "string", "minLength": 1, "description": "Hirebase job _id: submit contacts_extraction (POST /v2/jobs/contacts)."},
            "linkedin_url": {"type": "string", "minLength": 1, "description": "Contact LinkedIn profile URL: submit enrich_contact (POST /v2/contacts/reveal)."},
            "name": {"type": "string", "description": "Contact name to improve matching (enrich_contact only)."},
            "functions": {"type": "array", "items": {"type": "string", "enum": ["legal", "hr", "recruiting", "executive", "other"]}},
            "relationships": {"type": "array", "items": {"type": "string", "enum": ["hiring_manager", "function_leader", "recruiter", "hr", "executive", "other"]}},
            "exclude": {"type": "object", "properties": {"linkedin_urls": {"type": "array", "items": {"type": "string"}}, "emails": {"type": "array", "items": {"type": "string"}}}, "additionalProperties": false},
            "reveal_email": {"type": "boolean", "description": "Also reveal a work email ($0.05 per email found; default false for job_id, true for linkedin_url)."},
            "reveal_phone": {"type": "boolean", "description": "Also reveal a direct phone ($0.40 per phone found; default false)."}
        },
        "additionalProperties": false
    })
}

fn job_object_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "_id": {"type": "string"},
            "job_title": {"type": "string"},
            "job_title_raw": {"type": "string"},
            "company_name": {"type": "string"},
            "company_slug": {"type": "string"},
            "company_link": {"type": "string"},
            "company_logo": {"type": "string"},
            "company_data": {"type": "object"},
            "description": {"type": "string", "description": "Cleaned HTML summary (typically 500-2000 chars)."},
            "description_raw": {"type": "string"},
            "description_markdown": {"type": ["string", "null"]},
            "application_link": {"type": "string"},
            "job_categories": {"type": "array", "items": {"type": "string"}},
            "job_type": {"type": "string"},
            "location_type": {"type": "string"},
            "location_raw": {"type": "string"},
            "locations": {"type": "array", "items": {"type": "object"}},
            "salary_range": {"type": ["object", "null"], "properties": {"min": {"type": "number"}, "max": {"type": "number"}, "currency": {"type": "string"}, "period": {"type": "string"}}},
            "yoe_range": {"type": ["object", "null"]},
            "experience_level": {"type": ["string", "null"]},
            "education_level": {"type": "string"},
            "requirements_summary": {"type": "string"},
            "skills": {"type": "array", "items": {"type": "string"}},
            "technologies": {"type": "array", "items": {"type": "string"}},
            "benefits": {"type": "array", "items": {"type": "string"}},
            "visa_sponsored": {"type": "boolean"},
            "recruiter_agency": {"type": "boolean"},
            "offers_equity": {"type": "boolean"},
            "date_posted": {"type": "string"},
            "first_ingested": {"type": ["string", "null"]},
            "job_board": {"type": "string"},
            "job_board_link": {"type": "string"},
            "job_slug": {"type": "string"},
            "signals": {"type": "array", "items": {"type": "object"}},
            "ghost_score": {"type": ["integer", "null"]},
            "ghost_reasons": {"type": "array", "items": {"type": "string"}},
            "expired": {"type": ["boolean", "null"]}
        },
        "additionalProperties": true
    })
}

fn search_jobs_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "jobs": {"type": "array", "items": job_object_schema()},
            "total_count": {"type": "integer"},
            "company_count": {"type": "integer"},
            "page": {"type": "integer"},
            "limit": {"type": "integer"},
            "total_pages": {"type": "integer"},
            "next_cursor": {"type": ["string", "null"]},
            "title_fallback": {"type": ["object", "null"]},
            "keyword_fallback": {"type": ["object", "null"]}
        },
        "required": ["jobs", "total_count", "company_count", "page", "limit", "total_pages"],
        "additionalProperties": true
    })
}

fn lookup_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "jobs": {"type": "array", "items": job_object_schema()},
            "matches": {"type": "array", "items": {"type": "object", "properties": {"url": {"type": "string"}, "job_id": {"type": "string"}}, "required": ["url", "job_id"]}},
            "not_found": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["jobs", "matches", "not_found"],
        "additionalProperties": true
    })
}

fn estimate_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "cost": {"type": "number", "description": "Upstream raw field: jobs that would be billed = min(limit, total matches); with limit 0 the total match count."},
            "would_bill": {"type": "number", "description": "Jobs a search with these filters and limit would bill (same as cost — a job count, not dollars)."},
            "usd": {"type": "number", "description": "List-price cost of the billed jobs at $0.005/job (= would_bill * 0.005); a Free allowance may cover it."},
            "limit": {"type": "integer", "description": "Effective limit used: the sent limit, else 10; 0 returns the total match count."},
            "matching_jobs": {"type": ["number", "null"], "description": "Total matching jobs when known (limit 0, or cost < limit); null when capped at limit (total >= limit)."},
            "note": {"type": "string", "description": "Plain reminder of what cost/would_bill/usd/limit/matching_jobs mean."}
        },
        "required": ["cost", "would_bill", "usd", "limit", "matching_jobs", "note"],
        "additionalProperties": true
    })
}

fn usage_input() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn usage_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "billing_source": {"type": "string"},
            "plan_lookup_keys": {"type": "array", "items": {"type": "string"}},
            "subscription_status": {"type": ["string", "null"]},
            "period_start": {"type": ["string", "null"]},
            "period_end": {"type": ["string", "null"]},
            "meters": {
                "type": "array",
                "description": "Per-meter allowance: event_name (m_jobs_api_calls, m_company_api_calls, m_insights_calls, m_salary_benchmarks, m_resume_embeds), display_name, used, included, remaining, overage_used, period, overage_mode, overage_unit, overage_cents_per_unit, estimated_overage_cents, overage_currency.",
                "items": {
                    "type": "object",
                    "properties": {
                        "event_name": {"type": "string"},
                        "display_name": {"type": "string"},
                        "used": {"type": "integer"},
                        "included": {"type": ["integer", "null"]},
                        "remaining": {"type": ["integer", "null"]},
                        "overage_used": {"type": "integer"},
                        "period": {"type": ["string", "null"]},
                        "overage_mode": {"type": ["string", "null"]},
                        "overage_unit": {"type": ["integer", "null"]},
                        "overage_cents_per_unit": {"type": ["integer", "null"]},
                        "estimated_overage_cents": {"type": "integer"},
                        "overage_currency": {"type": "string"}
                    },
                    "required": ["event_name", "display_name", "used"],
                    "additionalProperties": true
                }
            },
            "hiring_manager_free_lookups": {"type": ["object", "null"]}
        },
        "required": ["meters"],
        "additionalProperties": true
    })
}

fn insights_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "headline": {"type": "object", "description": "Top-line KPIs: total_count, sample_size, median_salary, salary_currency, pct_disclosing_salary, pct_remote, top_company, top_technology, dominant_experience_level, new_this_week."},
            "salary": {"type": "object"},
            "salary_by_level": {"type": "array", "items": {"type": "object"}},
            "salary_by_location_type": {"type": "array", "items": {"type": "object"}},
            "level_breakdown": {"type": "array", "items": {"type": "object"}},
            "location_type_split": {"type": "array", "items": {"type": "object"}},
            "job_type_split": {"type": "array", "items": {"type": "object"}},
            "top_locations": {"type": "array", "items": {"type": "object"}},
            "top_companies": {"type": "array", "items": {"type": "object"}},
            "top_technologies": {"type": "array", "items": {"type": "object"}},
            "top_skills": {"type": "array", "items": {"type": "object"}},
            "top_benefits": {"type": "array", "items": {"type": "object"}},
            "education_split": {"type": "array", "items": {"type": "object"}},
            "company_size_split": {"type": "array", "items": {"type": "object"}},
            "industry_split": {"type": "array", "items": {"type": "object"}},
            "subindustry_split": {"type": "array", "items": {"type": "object"}},
            "visa_sponsorship_rate": {"type": "number"},
            "recruiter_agency_rate": {"type": "number"},
            "yoe_median": {"type": "number"},
            "freshness": {"type": "object"},
            "scores": {"type": "object"},
            "scores_by_level": {"type": "object"},
            "cached": {"type": "boolean"},
            "generated_at": {"type": "string"}
        },
        "required": ["headline"],
        "additionalProperties": true
    })
}

fn task_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string"},
            "type": {"type": "string", "description": "Task type: salary_benchmark, contacts_extraction, export_job_data, export_expired_jobs or enrich_contact."},
            "state": {"type": "string", "enum": ["queued", "processing", "finished", "failed", "canceled"]},
            "progress": {"type": "number"},
            "created_at": {"type": "string"},
            "updated_at": {"type": "string"},
            "started_at": {"type": ["string", "null"]},
            "completed_at": {"type": ["string", "null"]},
            "error": {"type": ["string", "null"]},
            "error_code": {"type": ["string", "null"]},
            "retryable": {"type": ["boolean", "null"]},
            "input": {"type": "object"},
            "result": {"type": ["object", "null"], "description": "Task output: for salary_benchmark the report (market salary percentiles, confidence, proposed range, listings) when finished."}
        },
        "required": ["type"],
        "additionalProperties": true
    })
}

fn search_companies_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "companies": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "company_name": {"type": "string"},
                        "company_slug": {"type": "string"},
                        "industries": {"type": "array", "items": {"type": "string"}},
                        "subindustries": {"type": "array", "items": {"type": "string"}},
                        "company_types": {"type": "array"},
                        "open_jobs": {"type": "integer"},
                        "matching_roles": {"type": "integer"}
                    },
                    "required": ["company_name", "company_slug"],
                    "additionalProperties": true
                }
            },
            "total_count": {"type": "integer"},
            "page": {"type": "integer"},
            "limit": {"type": "integer"},
            "total_pages": {"type": "integer"}
        },
        "required": ["companies", "total_count", "page", "limit", "total_pages"],
        "additionalProperties": true
    })
}

fn get_company_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "company": {"type": "object", "description": "Company profile: company_slug, company_name, description_summary, industries, size_range, headquarters, funding_info, stock_info, aliases, parent_company, subsidiaries, ...", "additionalProperties": true},
            "jobs": {"type": "array", "items": job_object_schema()}
        },
        "required": ["company", "jobs"],
        "additionalProperties": true
    })
}

fn company_jobs_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "jobs": {"type": "array", "items": job_object_schema()},
            "job_categories": {"type": "array", "items": {"type": "object"}},
            "total_count": {"type": "integer"},
            "page": {"type": "integer"},
            "limit": {"type": "integer"},
            "total_pages": {"type": "integer"}
        },
        "required": ["jobs", "job_categories", "total_count", "page", "limit", "total_pages"],
        "additionalProperties": true
    })
}

fn embed_resume_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "resume": {"type": "object", "description": "Parsed resume: personal_information, summary_or_objective, skills, work_experience, education, certifications, projects.", "additionalProperties": true},
            "embedding": {"type": "array", "items": {"type": "number"}, "minItems": 768, "maxItems": 768, "description": "768-dimensional embedding; wrap in a list and pass as vector.vectors to hirebase_neural_search: {\"vector\":{\"vectors\":[<embedding>]}}."}
        },
        "required": ["resume", "embedding"],
        "additionalProperties": true
    })
}

fn job_categories_output() -> Value {
    json!({
        "type": "object",
        "properties": {"categories": {"type": "array", "items": {"type": "string"}}},
        "required": ["categories"],
        "additionalProperties": true
    })
}

fn industries_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "industries": {"type": "array", "items": {"type": "string"}},
            "subindustries": {"type": "array", "items": {"type": "string"}}
        },
        "additionalProperties": true
    })
}

// ---------------------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------------------

struct EntrySpec {
    name: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    input_schema: fn() -> Value,
    output_schema: fn() -> Value,
}

const ENTRY_SPECS: &[EntrySpec] = &[
    EntrySpec {
        name: "hirebase_estimate",
        description: "Estimate how many jobs a Hirebase search would match and bill, without spending allowance (POST /v2/jobs/estimate; free). Accepts the same filters as hirebase_search_jobs; limit 0 returns the total match count. Returns {cost, would_bill, usd, limit, matching_jobs, note}: cost/would_bill is the number of matching jobs a search with this limit would bill (min(limit, total matches)) — a job count, not dollars; usd is the list price at $0.005/job; matching_jobs is null when capped at limit. Free accounts: 20 estimates per 24h, then 429 free_estimate_limit.",
        tags: &["hirebase", "jobs", "free", "tools"],
        input_schema: estimate_input,
        output_schema: estimate_output,
    },
    EntrySpec {
        name: "hirebase_usage",
        description: "Read the Hirebase account's usage and remaining allowance per meter — jobs, companies, insights, salary benchmarks, resume embeds — plus billing source, plan keys and period (GET /v2/billing/usage/summary; free). Call before spending to see what is left on the plan.",
        tags: &["hirebase", "billing", "free", "tools"],
        input_schema: usage_input,
        output_schema: usage_output,
    },
    EntrySpec {
        name: "hirebase_search_jobs",
        description: "Search live Hirebase jobs with lexical filters — titles, keywords, locations, remote/hybrid/in-person, experience, salary, dates, company, industry, job type (POST /v2/jobs/search). Bills 1 job per result returned ($0.005 each): keep limit small and call hirebase_estimate first. Returns job records (_id, job_title, company_name, salary_range, locations, application_link, description) and pagination.",
        tags: &["hirebase", "jobs", "search", "tools"],
        input_schema: search_jobs_input,
        output_schema: search_jobs_output,
    },
    EntrySpec {
        name: "hirebase_neural_search",
        description: "Semantic job search over Hirebase: a natural-language vector.query, resume matching with 768-dim vectors or an artifact_id, or similar jobs via vector.job_ids, combined with lexical filters (POST /v2/jobs/neural-search). Bills 1 job per result returned ($0.005 each).",
        tags: &["hirebase", "jobs", "search", "tools"],
        input_schema: neural_search_input,
        output_schema: search_jobs_output,
    },
    EntrySpec {
        name: "hirebase_get_job",
        description: "Get one Hirebase job's full record by its _id (GET /v2/jobs/{job_id}); optional return_markdown_description. Bills 1 job ($0.005).",
        tags: &["hirebase", "jobs", "tools"],
        input_schema: get_job_input,
        output_schema: job_object_schema,
    },
    EntrySpec {
        name: "hirebase_lookup_jobs",
        description: "Look up live Hirebase jobs from 1-100 posting URLs (ATS/careers pages, Greenhouse/Lever/Ashby/LinkedIn links) (POST /v2/jobs/lookup). Billed only for jobs found, 1 job per found job ($0.005); returns jobs, matches and not_found.",
        tags: &["hirebase", "jobs", "tools"],
        input_schema: lookup_input,
        output_schema: lookup_output,
    },
    EntrySpec {
        name: "hirebase_insights",
        description: "Market insights for any search-shaped cohort: top hiring companies, salary distribution, remote %, top technologies/skills/benefits, locations and level splits (POST /v2/jobs/insights). Accepts hirebase_search_jobs filters plus top_companies_limit (1-50). Costs 1 insights call ($0.01) and uses no jobs allowance.",
        tags: &["hirebase", "jobs", "market", "tools"],
        input_schema: insights_input,
        output_schema: insights_output,
    },
    EntrySpec {
        name: "hirebase_salary_benchmark",
        description: "Benchmark a role's posted salary against Hirebase market data by public_url or job_title (POST /v2/jobs/salary-benchmark). Queues a task; polls up to wait_ms (default 30000) and returns the task with result when finished — call hirebase_task_status if still pending. Costs 1 salary benchmark ($0.25; refunded if the task fails); Free includes 5 (check hirebase_usage for remaining).",
        tags: &["hirebase", "jobs", "salary", "tools"],
        input_schema: salary_benchmark_input,
        output_schema: task_output,
    },
    EntrySpec {
        name: "hirebase_task_status",
        description: "Read a Hirebase async task (salary benchmark, contacts, export) by task_id (GET /v2/tasks/{task_id}; free). Returns state (queued/processing/finished/failed/canceled), progress, error_code and result.",
        tags: &["hirebase", "tasks", "free", "tools"],
        input_schema: task_status_input,
        output_schema: task_output,
    },
    EntrySpec {
        name: "hirebase_search_companies",
        description: "Search Hirebase companies by name, full-text query, industry, size bucket, type, headquarters, funding, technologies or hiring jobs (POST /v2/hirebase/companies/search). Bills 1 company per result returned ($0.01 each) — keep limit small.",
        tags: &["hirebase", "companies", "tools"],
        input_schema: search_companies_input,
        output_schema: search_companies_output,
    },
    EntrySpec {
        name: "hirebase_get_company",
        description: "Get a Hirebase company profile by company_slug, plus a sample of its jobs (GET /v2/hirebase/companies/{company_slug}). Bills 1 company ($0.01).",
        tags: &["hirebase", "companies", "tools"],
        input_schema: get_company_input,
        output_schema: get_company_output,
    },
    EntrySpec {
        name: "hirebase_company_jobs",
        description: "List a Hirebase company's open jobs by company_slug with pagination and optional job_board / job_category filters (GET /v2/hirebase/companies/{company_slug}/jobs). Bills 1 job per result returned ($0.005 each).",
        tags: &["hirebase", "companies", "jobs", "tools"],
        input_schema: company_jobs_input,
        output_schema: company_jobs_output,
    },
    EntrySpec {
        name: "hirebase_embed_resume",
        description: "Parse a resume and get its 768-dimensional embedding for semantic job matching (POST /v2/resumes/embed; multipart). Send text (plain text) or file_base64 (+ filename/mime_type). Returns the parsed resume and embedding (pass embedding as vector.vectors to hirebase_neural_search). Costs $0.002 per resume (Free includes 0; needs a pay-as-you-go balance; the resume is uploaded to Hirebase).",
        tags: &["hirebase", "resume", "tools"],
        input_schema: embed_resume_input,
        output_schema: embed_resume_output,
    },
    EntrySpec {
        name: "hirebase_job_categories",
        description: "List every Hirebase job category tag (GET /v2/jobs/data/categories; free) — values accepted by the job_category filter.",
        tags: &["hirebase", "jobs", "reference", "free", "tools"],
        input_schema: job_categories_input,
        output_schema: job_categories_output,
    },
    EntrySpec {
        name: "hirebase_industries",
        description: "List Hirebase's top-level industries (GET /v2/jobs/data/industries; free), or pass industry to list its subindustries (GET /v2/jobs/data/subindustries) — values accepted by the industry and sub_industry filters.",
        tags: &["hirebase", "jobs", "reference", "free", "tools"],
        input_schema: industries_input,
        output_schema: industries_output,
    },
    EntrySpec {
        name: "hirebase_contacts",
        description: "Hiring Manager API, asynchronous (returns a task object immediately; poll hirebase_task_status, free). Send job_id (+ optional functions, relationships, exclude, reveal_email, reveal_phone) to start a contacts_extraction task (POST /v2/jobs/contacts); or linkedin_url (+ optional name, reveal_email default true, reveal_phone) to start an enrich_contact task (POST /v2/contacts/reveal). Costs settle when the task finishes: Free 5 free lookups, then included Hiring Manager runs or $0.30 per run that finds a contact; email reveal $0.05 and phone reveal $0.40 when found; nothing charged when nothing is found.",
        tags: &["hirebase", "contacts", "hiring-manager", "tools"],
        input_schema: contacts_input,
        output_schema: task_output,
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
                input_schema: (spec.input_schema)().to_string(),
                output_schema: Some((spec.output_schema)().to_string()),
                tags: spec.tags.iter().map(|tag| (*tag).to_string()).collect(),
                // Actual cost is reported as `measures.usd`; a zero `calls` rule gives a
                // finite `sort_price` of 0 for tool entries (aimlapi pattern, D121/D127/D130).
                price: price_rules(&[("calls", 0.0, 1.0), ("usd", 1.0, 1.0)]),
                timeout_ms: None,
            },
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct Outcome {
    content: Vec<Value>,
    is_error: bool,
    usd: f64,
}

impl Outcome {
    fn ok(content: Vec<Value>, usd: f64) -> Outcome {
        Outcome {
            content,
            is_error: false,
            usd,
        }
    }
}

pub(super) async fn opaque(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let (args, entry) = opaque_call(call)?;
    let outcome = match entry.as_str() {
        "hirebase_estimate" => {
            let request = estimate_request(base_url, api_key, &args)?;
            estimate_outcome(&http_fetch(request)?, &args)?
        }
        "hirebase_usage" => {
            let request = usage_request(base_url, api_key);
            free_json_outcome(&http_fetch(request)?)?
        }
        "hirebase_search_jobs" => {
            let request = search_jobs_request(base_url, api_key, &args)?;
            jobs_outcome(&http_fetch(request)?)?
        }
        "hirebase_neural_search" => {
            let request = neural_search_request(base_url, api_key, &args)?;
            jobs_outcome(&http_fetch(request)?)?
        }
        "hirebase_get_job" => {
            let request = get_job_request(base_url, api_key, &args)?;
            single_job_outcome(&http_fetch(request)?)?
        }
        "hirebase_lookup_jobs" => {
            let request = lookup_request(base_url, api_key, &args)?;
            lookup_outcome(&http_fetch(request)?)?
        }
        "hirebase_insights" => {
            let request = insights_request(base_url, api_key, &args)?;
            let response = http_fetch(request)?;
            let value = success_json(&response)?;
            Outcome::ok(vec![text_block(&value)], INSIGHTS_USD)
        }
        "hirebase_contacts" => {
            let request = contacts_request(base_url, api_key, &args)?;
            let response = http_fetch(request)?;
            let value = success_json(&response)?;
            // Hiring Manager and reveal prices settle when the task finishes; the
            // submit itself reports no per-call USD.
            Outcome::ok(vec![text_block(&value)], 0.0)
        }
        "hirebase_salary_benchmark" => salary_benchmark(&args, api_key, base_url).await?,
        "hirebase_task_status" => {
            let request = task_status_request(base_url, api_key, &args)?;
            task_status_outcome(&http_fetch(request)?)?
        }
        "hirebase_search_companies" => {
            let request = search_companies_request(base_url, api_key, &args)?;
            companies_outcome(&http_fetch(request)?)?
        }
        "hirebase_get_company" => {
            let request = get_company_request(base_url, api_key, &args)?;
            company_outcome(&http_fetch(request)?)?
        }
        "hirebase_company_jobs" => {
            let request = company_jobs_request(base_url, api_key, &args)?;
            company_jobs_outcome(&http_fetch(request)?)?
        }
        "hirebase_embed_resume" => {
            let request = embed_resume_request(base_url, api_key, &args)?;
            embed_outcome(&http_fetch(request)?)?
        }
        "hirebase_job_categories" => {
            let request = job_categories_request(base_url, api_key);
            free_json_outcome(&http_fetch(request)?)?
        }
        "hirebase_industries" => {
            let request = industries_request(base_url, api_key, &args)?;
            free_json_outcome(&http_fetch(request)?)?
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
    if !ENTRY_SPECS.iter().any(|spec| spec.name == entry) {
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
    let usd = if outcome.usd.is_finite() && outcome.usd >= 0.0 {
        round_usd(outcome.usd)
    } else {
        0.0
    };
    measures.insert("usd".to_string(), json!(usd));
    let out = json!({
        "schema": OPAQUE_RESPONSE_SCHEMA,
        "content": outcome.content,
        "is_error": outcome.is_error,
        "usage": {"measures": Value::Object(measures)},
    });
    json_bytes(&out)
}

fn text_block(value: &Value) -> Value {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    json!({"type": "text", "text": text})
}

fn round_usd(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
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

fn body_from_args(args: &Map<String, Value>, skip: &[&str]) -> Map<String, Value> {
    args.iter()
        .filter(|(key, value)| !value.is_null() && !skip.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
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

fn search_body(
    args: &Map<String, Value>,
    entry: &str,
    min_limit: i64,
) -> Result<Value, ProviderError> {
    optional_integer(args, "limit", entry, min_limit, Some(100))?;
    optional_integer(args, "page", entry, 1, None)?;
    Ok(Value::Object(body_from_args(args, &[])))
}

pub(crate) fn estimate_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = search_body(args, "hirebase_estimate", 0)?;
    json_post_request(
        format!("{}/v2/jobs/estimate", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn usage_request(base_url: &str, api_key: &str) -> host_api::HttpRequest {
    get_request(
        format!("{}/v2/billing/usage/summary", api_base(base_url)),
        api_key,
    )
}

pub(crate) fn search_jobs_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = search_body(args, "hirebase_search_jobs", 1)?;
    json_post_request(
        format!("{}/v2/jobs/search", api_base(base_url)),
        api_key,
        &body,
    )
}

fn is_string_array(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

pub(crate) fn build_neural_body(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    let entry = "hirebase_neural_search";
    let vector = match args.get("vector") {
        Some(Value::Object(vector)) => vector.clone(),
        None | Some(Value::Null) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} requires `vector` (a JSON object; may be {{}})"),
            ));
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `vector` must be a JSON object"),
            ));
        }
    };
    if let Some(query) = vector.get("query") {
        match query {
            Value::Null => {}
            Value::String(text) if !text.trim().is_empty() => {}
            Value::String(_) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `vector.query` must not be empty"),
                ));
            }
            _ => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `vector.query` must be a string"),
                ));
            }
        }
    }
    if let Some(job_ids) = vector.get("job_ids")
        && !job_ids.is_null()
        && !is_string_array(job_ids)
    {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `vector.job_ids` must be an array of strings"),
        ));
    }
    if let Some(artifact_id) = vector.get("artifact_id") {
        match artifact_id {
            Value::Null => {}
            Value::String(id) if !id.trim().is_empty() => {}
            _ => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `vector.artifact_id` must be a non-empty string"),
                ));
            }
        }
    }
    if let Some(vectors) = vector.get("vectors")
        && !vectors.is_null()
    {
        let valid = vectors.as_array().is_some_and(|rows| {
            rows.iter().all(|row| {
                row.as_array()
                    .is_some_and(|numbers| numbers.iter().all(Value::is_number))
            })
        });
        if !valid {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `vector.vectors` must be an array of number arrays"),
            ));
        }
    }
    if let Some(threshold) = vector.get("score_threshold")
        && !threshold.is_null()
    {
        match threshold.as_f64() {
            Some(value) if value.is_finite() && (0.0..=1.0).contains(&value) => {}
            _ => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `vector.score_threshold` must be a number between 0 and 1"),
                ));
            }
        }
    }
    if let Some(lexical) = args.get("lexical")
        && !lexical.is_null()
        && !lexical.is_object()
    {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `lexical` must be a JSON object"),
        ));
    }
    optional_integer(args, "page", entry, 1, None)?;
    optional_integer(args, "limit", entry, 1, Some(100))?;
    let mut body = body_from_args(args, &[]);
    if !body.get("lexical").is_some_and(Value::is_object) {
        body.insert("lexical".to_string(), json!({}));
    }
    Ok(Value::Object(body))
}

pub(crate) fn neural_search_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_neural_body(args)?;
    json_post_request(
        format!("{}/v2/jobs/neural-search", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn get_job_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let entry = "hirebase_get_job";
    let job_id = required_string(args, "job_id", entry)?;
    let markdown = optional_bool(args, "return_markdown_description", entry)?;
    let mut url = format!("{}/v2/jobs/{}", api_base(base_url), percent_encode(job_id));
    if markdown == Some(true) {
        url.push_str("?return_markdown_description=true");
    }
    Ok(get_request(url, api_key))
}

pub(crate) fn build_lookup_body(args: &Map<String, Value>) -> Result<Value, ProviderError> {
    let entry = "hirebase_lookup_jobs";
    let urls = match args.get("urls") {
        Some(Value::Array(items)) if !items.is_empty() && items.len() <= 100 => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let url = item
                    .as_str()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .ok_or_else(|| {
                        provider_error(
                            400,
                            "invalid_request",
                            format!("{entry} `urls` must be an array of non-empty strings"),
                        )
                    })?;
                if url.len() > 2048 {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!("{entry} `urls` entries must be at most 2048 characters"),
                    ));
                }
                out.push(url.to_string());
            }
            out
        }
        Some(Value::Array(_)) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `urls` must contain 1 to 100 URLs"),
            ));
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `urls` must be an array of strings"),
            ));
        }
        None => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} requires `urls`"),
            ));
        }
    };
    Ok(json!({"urls": urls}))
}

pub(crate) fn lookup_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_lookup_body(args)?;
    json_post_request(
        format!("{}/v2/jobs/lookup", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn insights_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let entry = "hirebase_insights";
    optional_integer(args, "top_companies_limit", entry, 1, Some(50))?;
    optional_integer(args, "limit", entry, 1, Some(100))?;
    optional_integer(args, "page", entry, 1, None)?;
    let body = Value::Object(body_from_args(args, &[]));
    json_post_request(
        format!("{}/v2/jobs/insights", api_base(base_url)),
        api_key,
        &body,
    )
}

fn validate_string_array(
    args: &Map<String, Value>,
    key: &str,
    entry: &str,
) -> Result<(), ProviderError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => Ok(()),
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `{key}` must be an array of strings"),
        )),
    }
}

fn validate_exclude(args: &Map<String, Value>, entry: &str) -> Result<(), ProviderError> {
    match args.get("exclude") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Object(map)) => {
            for (key, value) in map {
                if !matches!(key.as_str(), "linkedin_urls" | "emails") {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!("{entry} unknown exclude field `{key}`"),
                    ));
                }
                if !value.is_null()
                    && !value
                        .as_array()
                        .is_some_and(|items| items.iter().all(Value::is_string))
                {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!("{entry} `exclude.{key}` must be an array of strings"),
                    ));
                }
            }
            Ok(())
        }
        Some(_) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} `exclude` must be an object"),
        )),
    }
}

/// `hirebase_contacts` (D151 risk 3, live Hirebase contract): `job_id` posts
/// `/v2/jobs/contacts` (contacts_extraction) and `linkedin_url` posts
/// `/v2/contacts/reveal` (enrich_contact); both return a task object.
pub(crate) fn contacts_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let entry = "hirebase_contacts";
    for key in args.keys() {
        if !matches!(
            key.as_str(),
            "job_id"
                | "linkedin_url"
                | "name"
                | "functions"
                | "relationships"
                | "exclude"
                | "reveal_email"
                | "reveal_phone"
        ) {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} unknown argument `{key}`"),
            ));
        }
    }
    let job_id = string_arg(args, "job_id", entry)?;
    let linkedin_url = string_arg(args, "linkedin_url", entry)?;
    let name = string_arg(args, "name", entry)?;
    validate_string_array(args, "functions", entry)?;
    validate_string_array(args, "relationships", entry)?;
    validate_exclude(args, entry)?;
    let reveal_email = optional_bool(args, "reveal_email", entry)?;
    let reveal_phone = optional_bool(args, "reveal_phone", entry)?;
    match (job_id, linkedin_url) {
        (Some(job_id), None) => {
            if name.is_some() {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `name` is only accepted with `linkedin_url`"),
                ));
            }
            let mut body = Map::new();
            body.insert("job_id".to_string(), json!(job_id));
            for key in ["functions", "relationships", "exclude"] {
                if let Some(value) = args.get(key).filter(|value| !value.is_null()) {
                    body.insert(key.to_string(), value.clone());
                }
            }
            if let Some(value) = reveal_email {
                body.insert("reveal_email".to_string(), json!(value));
            }
            if let Some(value) = reveal_phone {
                body.insert("reveal_phone".to_string(), json!(value));
            }
            json_post_request(
                format!("{}/v2/jobs/contacts", api_base(base_url)),
                api_key,
                &Value::Object(body),
            )
        }
        (None, Some(linkedin_url)) => {
            for key in ["functions", "relationships", "exclude"] {
                if args.get(key).is_some_and(|value| !value.is_null()) {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!("{entry} `{key}` is only accepted with `job_id`"),
                    ));
                }
            }
            let mut body = Map::new();
            body.insert("linkedin_url".to_string(), json!(linkedin_url));
            if let Some(name) = name {
                body.insert("name".to_string(), json!(name));
            }
            // The reveal endpoint defaults reveal_email to true (live contract).
            body.insert(
                "reveal_email".to_string(),
                json!(reveal_email.unwrap_or(true)),
            );
            if let Some(value) = reveal_phone {
                body.insert("reveal_phone".to_string(), json!(value));
            }
            json_post_request(
                format!("{}/v2/contacts/reveal", api_base(base_url)),
                api_key,
                &Value::Object(body),
            )
        }
        (Some(_), Some(_)) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} takes either `job_id` or `linkedin_url`, not both"),
        )),
        (None, None) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} requires `job_id` or `linkedin_url`"),
        )),
    }
}

pub(crate) fn build_salary_benchmark_body(
    args: &Map<String, Value>,
) -> Result<Value, ProviderError> {
    let entry = "hirebase_salary_benchmark";
    let public_url = string_arg(args, "public_url", entry)?;
    let job_title = string_arg(args, "job_title", entry)?;
    if public_url.is_none() && job_title.is_none() {
        return Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} requires `public_url` or `job_title`"),
        ));
    }
    optional_integer(args, "days_ago", entry, 1, Some(365))?;
    optional_bool(args, "include_expired", entry)?;
    optional_bool(args, "notify", entry)?;
    Ok(Value::Object(body_from_args(args, &["wait_ms"])))
}

fn wait_ms_arg(args: &Map<String, Value>) -> Result<u64, ProviderError> {
    let wait = optional_integer(
        args,
        "wait_ms",
        "hirebase_salary_benchmark",
        0,
        Some(TOOL_POLL_BUDGET_MS as i64),
    )?;
    Ok(wait.map(|value| value as u64).unwrap_or(DEFAULT_WAIT_MS))
}

pub(crate) fn salary_benchmark_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let body = build_salary_benchmark_body(args)?;
    json_post_request(
        format!("{}/v2/jobs/salary-benchmark", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn task_status_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let task_id = required_string(args, "task_id", "hirebase_task_status")?;
    Ok(task_status_request_by_id(base_url, api_key, task_id))
}

fn task_status_request_by_id(
    base_url: &str,
    api_key: &str,
    task_id: &str,
) -> host_api::HttpRequest {
    get_request(
        format!(
            "{}/v2/tasks/{}",
            api_base(base_url),
            percent_encode(task_id)
        ),
        api_key,
    )
}

pub(crate) fn search_companies_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let entry = "hirebase_search_companies";
    optional_integer(args, "page", entry, 1, None)?;
    optional_integer(args, "limit", entry, 1, Some(100))?;
    optional_integer(args, "hiring_within_days", entry, 1, Some(365))?;
    optional_bool(args, "hide_recruiter_agencies", entry)?;
    let body = Value::Object(body_from_args(args, &[]));
    json_post_request(
        format!("{}/v2/hirebase/companies/search", api_base(base_url)),
        api_key,
        &body,
    )
}

pub(crate) fn get_company_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let slug = required_string(args, "company_slug", "hirebase_get_company")?;
    Ok(get_request(
        format!(
            "{}/v2/hirebase/companies/{}",
            api_base(base_url),
            percent_encode(slug)
        ),
        api_key,
    ))
}

pub(crate) fn company_jobs_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let entry = "hirebase_company_jobs";
    let slug = required_string(args, "company_slug", entry)?;
    let mut query: Vec<String> = Vec::new();
    if let Some(page) = optional_integer(args, "page", entry, 1, None)? {
        query.push(format!("page={page}"));
    }
    if let Some(limit) = optional_integer(args, "limit", entry, 1, Some(100))? {
        query.push(format!("limit={limit}"));
    }
    if let Some(sort_by) = string_arg(args, "sort_by", entry)? {
        if !matches!(sort_by, "date_posted" | "relevance" | "salary" | "yoe") {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `sort_by` must be date_posted, relevance, salary or yoe"),
            ));
        }
        query.push(format!("sort_by={}", percent_encode(sort_by)));
    }
    if let Some(sort_order) = string_arg(args, "sort_order", entry)? {
        if !matches!(sort_order, "asc" | "desc") {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `sort_order` must be asc or desc"),
            ));
        }
        query.push(format!("sort_order={}", percent_encode(sort_order)));
    }
    for (key, upstream) in [("job_board", "job_board"), ("job_category", "job_category")] {
        if let Some(value) = string_arg(args, key, entry)? {
            query.push(format!("{upstream}={}", percent_encode(value)));
        }
    }
    let mut url = format!(
        "{}/v2/hirebase/companies/{}/jobs",
        api_base(base_url),
        percent_encode(slug)
    );
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query.join("&"));
    }
    Ok(get_request(url, api_key))
}

pub(crate) fn job_categories_request(base_url: &str, api_key: &str) -> host_api::HttpRequest {
    get_request(
        format!("{}/v2/jobs/data/categories", api_base(base_url)),
        api_key,
    )
}

pub(crate) fn industries_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let industry = string_arg(args, "industry", "hirebase_industries")?;
    let url = match industry {
        Some(industry) => format!(
            "{}/v2/jobs/data/subindustries?industry={}",
            api_base(base_url),
            percent_encode(industry)
        ),
        None => format!("{}/v2/jobs/data/industries", api_base(base_url)),
    };
    Ok(get_request(url, api_key))
}

fn infer_mime(filename: &str) -> Option<String> {
    let lower = filename.to_ascii_lowercase();
    let extension = lower.rsplit_once('.')?.1;
    match extension {
        "pdf" => Some("application/pdf".to_string()),
        "docx" => Some(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_string(),
        ),
        "doc" => Some("application/msword".to_string()),
        "txt" | "md" => Some("text/plain".to_string()),
        "html" | "htm" => Some("text/html".to_string()),
        _ => None,
    }
}

fn default_filename(mime: &str) -> Option<String> {
    match mime {
        "application/pdf" => Some("resume.pdf".to_string()),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            Some("resume.docx".to_string())
        }
        "application/msword" => Some("resume.doc".to_string()),
        "text/plain" => Some("resume.txt".to_string()),
        "text/html" => Some("resume.html".to_string()),
        _ => None,
    }
}

fn valid_mime(mime: &str) -> bool {
    !mime.is_empty()
        && mime.contains('/')
        && !mime.chars().any(|c| c == '\r' || c == '\n' || c == '"')
}

fn decode_base64(input: &str) -> Result<Vec<u8>, ProviderError> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(provider_error(
            400,
            "invalid_request",
            "hirebase_embed_resume `file_base64` must not be empty",
        ));
    }
    base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(cleaned.as_bytes()))
        .map_err(|_| {
            provider_error(
                400,
                "invalid_request",
                "hirebase_embed_resume `file_base64` is not valid base64",
            )
        })
}

fn sanitize_header_value(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\r' | '\n' => ' ',
            '"' => '\'',
            _ => c,
        })
        .collect()
}

fn embed_file(args: &Map<String, Value>) -> Result<(Vec<u8>, String, String), ProviderError> {
    let entry = "hirebase_embed_resume";
    let text = match args.get("text") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        Some(Value::String(_)) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `text` must not be empty"),
            ));
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `text` must be a string"),
            ));
        }
    };
    let encoded = match args.get("file_base64") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        Some(Value::String(_)) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `file_base64` must not be empty"),
            ));
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("{entry} `file_base64` must be a string"),
            ));
        }
    };
    let filename_arg = string_arg(args, "filename", entry)?.map(str::to_string);
    let mime_arg = string_arg(args, "mime_type", entry)?.map(str::to_string);
    match (text, encoded) {
        (Some(_), Some(_)) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} requires exactly one of `text` or `file_base64`"),
        )),
        (None, None) => Err(provider_error(
            400,
            "invalid_request",
            format!("{entry} requires `text` or `file_base64`"),
        )),
        (Some(text), None) => {
            if text.len() > MAX_RESUME_BYTES {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} file must be at most 5 MB"),
                ));
            }
            let filename = filename_arg.unwrap_or_else(|| "resume.txt".to_string());
            let mime = mime_arg.unwrap_or_else(|| "text/plain".to_string());
            if !valid_mime(&mime) {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `mime_type` must be a valid MIME type"),
                ));
            }
            Ok((text.into_bytes(), filename, mime))
        }
        (None, Some(encoded)) => {
            let bytes = decode_base64(&encoded)?;
            if bytes.is_empty() {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `file_base64` decoded to an empty file"),
                ));
            }
            if bytes.len() > MAX_RESUME_BYTES {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} file must be at most 5 MB"),
                ));
            }
            let filename = match filename_arg {
                Some(name) => name,
                None => match mime_arg.as_deref() {
                    Some(mime) => default_filename(mime).ok_or_else(|| {
                        provider_error(
                            400,
                            "invalid_request",
                            format!("{entry} requires `filename` for mime_type `{mime}`"),
                        )
                    })?,
                    None => {
                        return Err(provider_error(
                            400,
                            "invalid_request",
                            format!("{entry} requires `filename` or `mime_type` with file_base64"),
                        ));
                    }
                },
            };
            let mime = match mime_arg {
                Some(mime) => mime,
                None => infer_mime(&filename).ok_or_else(|| {
                    provider_error(
                        400,
                        "invalid_request",
                        format!("{entry} could not infer mime_type from filename; pass mime_type"),
                    )
                })?,
            };
            if !valid_mime(&mime) {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("{entry} `mime_type` must be a valid MIME type"),
                ));
            }
            Ok((bytes, filename, mime))
        }
    }
}

fn multipart_body(boundary: &str, filename: &str, mime: &str, bytes: &[u8]) -> Vec<u8> {
    let filename = sanitize_header_value(filename);
    let mime = sanitize_header_value(mime);
    let mut body = Vec::with_capacity(bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

pub(crate) fn embed_resume_request(
    base_url: &str,
    api_key: &str,
    args: &Map<String, Value>,
) -> Result<host_api::HttpRequest, ProviderError> {
    let (bytes, filename, mime) = embed_file(args)?;
    let body = multipart_body(MULTIPART_BOUNDARY, &filename, &mime, &bytes);
    Ok(host_api::HttpRequest {
        method: "POST".to_string(),
        url: format!("{}/v2/resumes/embed", api_base(base_url)),
        headers: crate::request_headers(
            api_key,
            Some(&format!(
                "multipart/form-data; boundary={MULTIPART_BOUNDARY}"
            )),
        ),
        body: Some(body),
    })
}

// ---------------------------------------------------------------------------------------
// Response handling, errors and cost mapping
// ---------------------------------------------------------------------------------------

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

fn default_error_code(status: u16) -> &'static str {
    match status {
        400 => "bad_request",
        401 => "unauthorized",
        402 => "payment_required",
        403 => "forbidden",
        404 => "not_found",
        422 => "validation_error",
        429 => "rate_limited",
        500..=599 => "upstream_error",
        _ => "upstream_error",
    }
}

fn format_detail_item(item: &Value) -> Option<String> {
    let object = item.as_object()?;
    let msg = object.get("msg").and_then(Value::as_str)?.trim();
    if msg.is_empty() {
        return None;
    }
    let loc: Vec<&str> = object
        .get("loc")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if loc.is_empty() {
        Some(msg.to_string())
    } else {
        Some(format!("{}: {msg}", loc.join(".")))
    }
}

fn upstream_message(value: Option<&Value>, body: &[u8], status: u16) -> String {
    let mut message = None;
    if let Some(value) = value {
        match value.get("detail") {
            Some(Value::String(detail)) if !detail.trim().is_empty() => {
                message = Some(detail.trim().to_string());
            }
            Some(Value::Array(items)) if !items.is_empty() => {
                let parts: Vec<String> = items.iter().filter_map(format_detail_item).collect();
                if !parts.is_empty() {
                    message = Some(parts.join("; "));
                }
            }
            _ => {}
        }
        if message.is_none()
            && let Some(text) = value.get("message").and_then(Value::as_str)
            && !text.trim().is_empty()
        {
            message = Some(text.trim().to_string());
        }
        if let Some(url) = value
            .get("checkout_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            && !message.as_deref().is_some_and(|text| text.contains(url))
        {
            let suffix = format!(" (top up: {url})");
            match &mut message {
                Some(text) => text.push_str(&suffix),
                None => message = Some(suffix.trim_start().to_string()),
            }
        }
    }
    let message = match message {
        Some(message) => message,
        None => {
            let text = String::from_utf8_lossy(body).trim().to_string();
            if text.is_empty() {
                format!("Hirebase returned HTTP {status}")
            } else {
                text
            }
        }
    };
    truncate(&message, 500)
}

pub(crate) fn upstream_http_error(
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> ProviderError {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    let header_code = header_value(headers, "x-billing-code").filter(|code| !code.is_empty());
    let body_code = parsed
        .as_ref()
        .and_then(|value| value.get("code").or_else(|| value.get("error")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|code| !code.is_empty());
    let code = header_code
        .or(body_code)
        .unwrap_or_else(|| default_error_code(status));
    let message = upstream_message(parsed.as_ref(), body, status);
    provider_error(status, code, message)
}

fn success_json(response: &host_api::HttpResponse) -> Result<Value, ProviderError> {
    if (200..300).contains(&response.status) {
        parse_json_body(&response.body)
    } else {
        Err(upstream_http_error(
            response.status,
            &response.headers,
            &response.body,
        ))
    }
}

fn count_array(value: &Value, key: &str) -> usize {
    value.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

fn free_json_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    Ok(Outcome::ok(vec![text_block(&value)], 0.0))
}

fn whole_number(value: f64) -> Value {
    if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

/// The self-describing `hirebase_estimate` response (D139): keeps the upstream `cost` and
/// adds the unit, the effective limit, the job-count meaning and the list-price USD.
fn estimate_outcome(
    response: &host_api::HttpResponse,
    args: &Map<String, Value>,
) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let cost = value
        .get("cost")
        .and_then(Value::as_f64)
        .unwrap_or_default()
        .max(0.0);
    let limit = optional_integer(args, "limit", "hirebase_estimate", 0, Some(100))?.unwrap_or(10);
    let matching_jobs = if limit == 0 || cost < limit as f64 {
        whole_number(cost)
    } else {
        Value::Null
    };
    let enriched = json!({
        "cost": whole_number(cost),
        "would_bill": whole_number(cost),
        "usd": round_usd(cost * JOB_USD),
        "limit": limit,
        "matching_jobs": matching_jobs,
        "note": "cost/would_bill = min(limit, total matches): jobs a hirebase_search_jobs call with this limit would bill at $0.005/job (usd). limit 0 returns the total match count; matching_jobs is null when capped at limit. Free call."
    });
    Ok(Outcome::ok(vec![text_block(&enriched)], 0.0))
}

fn jobs_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let usd = round_usd(count_array(&value, "jobs") as f64 * JOB_USD);
    Ok(Outcome::ok(vec![text_block(&value)], usd))
}

fn single_job_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    Ok(Outcome::ok(vec![text_block(&value)], JOB_USD))
}

fn lookup_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let usd = round_usd(count_array(&value, "jobs") as f64 * JOB_USD);
    Ok(Outcome::ok(vec![text_block(&value)], usd))
}

fn companies_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let usd = round_usd(count_array(&value, "companies") as f64 * COMPANY_USD);
    Ok(Outcome::ok(vec![text_block(&value)], usd))
}

fn company_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    Ok(Outcome::ok(vec![text_block(&value)], COMPANY_USD))
}

fn company_jobs_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let usd = round_usd(count_array(&value, "jobs") as f64 * JOB_USD);
    Ok(Outcome::ok(vec![text_block(&value)], usd))
}

fn embed_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    Ok(Outcome::ok(vec![text_block(&value)], RESUME_EMBED_USD))
}

fn task_state(task: &Value) -> Option<&str> {
    task.get("state").and_then(Value::as_str)
}

fn task_is_terminal(task: &Value) -> bool {
    matches!(task_state(task), Some("finished" | "failed" | "canceled"))
}

fn task_is_error(task: &Value) -> bool {
    matches!(task_state(task), Some("failed" | "canceled"))
}

fn task_id(task: &Value) -> Option<&str> {
    task.get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

fn task_status_outcome(response: &host_api::HttpResponse) -> Result<Outcome, ProviderError> {
    let value = success_json(response)?;
    let is_error = task_is_error(&value);
    Ok(Outcome {
        content: vec![text_block(&value)],
        is_error,
        usd: 0.0,
    })
}

fn salary_task_outcome(task: Value) -> Outcome {
    let failed = task_is_error(&task);
    Outcome {
        content: vec![text_block(&task)],
        is_error: failed,
        usd: if failed { 0.0 } else { SALARY_BENCHMARK_USD },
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

async fn salary_benchmark(
    args: &Map<String, Value>,
    api_key: &str,
    base_url: &str,
) -> Result<Outcome, ProviderError> {
    let wait_ms = wait_ms_arg(args)?;
    // The poll budget covers the POST too: the host `tool_run_ms` deadline starts at invoke
    // entry, so the clock starts before the request is sent.
    let started = host_api::now_ms();
    let request = salary_benchmark_request(base_url, api_key, args)?;
    let response = http_fetch(request)?;
    let mut task = success_json(&response)?;
    if !task_is_terminal(&task) {
        let Some(id) = task_id(&task).map(str::to_string) else {
            return Ok(salary_poll_error_outcome(
                &task,
                None,
                provider_error(502, "upstream_error", "Hirebase task response has no id"),
            ));
        };
        let mut delay = POLL_START_MS;
        loop {
            let elapsed = host_api::now_ms().saturating_sub(started);
            if elapsed >= wait_ms {
                break;
            }
            let remaining = wait_ms - elapsed;
            sleep_ms(delay.min(remaining)).await;
            let poll = match http_fetch(task_status_request_by_id(base_url, api_key, &id)) {
                Ok(response) => response,
                Err(error) => return Ok(salary_poll_error_outcome(&task, Some(&id), error)),
            };
            match success_json(&poll) {
                Ok(value) => task = value,
                Err(error) => return Ok(salary_poll_error_outcome(&task, Some(&id), error)),
            }
            if task_is_terminal(&task) {
                break;
            }
            delay = next_delay(delay, POLL_MAX_MS);
        }
    }
    Ok(salary_task_outcome(task))
}

/// The submit was accepted (the benchmark is billed), then a poll failed: keep the last
/// task and the error in an `is_error` outcome and still report the $0.25 submit cost.
fn salary_poll_error_outcome(task: &Value, id: Option<&str>, error: ProviderError) -> Outcome {
    let mut payload = Map::new();
    if let Some(id) = id {
        payload.insert("task_id".to_string(), json!(id));
    }
    payload.insert("task".to_string(), task.clone());
    payload.insert(
        "error".to_string(),
        json!({"status": error.status, "code": error.code, "message": error.message}),
    );
    Outcome {
        content: vec![text_block(&Value::Object(payload))],
        is_error: true,
        usd: SALARY_BENCHMARK_USD,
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

    fn http_response(status: u16, body: Value) -> host_api::HttpResponse {
        http_response_text(status, &[], &serde_json::to_vec(&body).expect("json"))
    }

    fn http_response_headers(
        status: u16,
        headers: &[(&str, &str)],
        body: Value,
    ) -> host_api::HttpResponse {
        http_response_text(status, headers, &serde_json::to_vec(&body).expect("json"))
    }

    fn http_response_text(
        status: u16,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> host_api::HttpResponse {
        host_api::HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
            body: body.to_vec(),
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

    fn opaque_payload(args: Value) -> Vec<u8> {
        json!({"schema": OPAQUE_REQUEST_SCHEMA, "arguments": args})
            .to_string()
            .into_bytes()
    }

    fn request_body(request: &host_api::HttpRequest) -> Value {
        serde_json::from_slice(request.body.as_deref().expect("body")).expect("JSON body")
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
    fn entries_expose_all_tools_with_schemas_and_zero_sort_price() {
        let entries = entries();
        assert_eq!(entries.len(), 16);
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "hirebase_estimate",
                "hirebase_usage",
                "hirebase_search_jobs",
                "hirebase_neural_search",
                "hirebase_get_job",
                "hirebase_lookup_jobs",
                "hirebase_insights",
                "hirebase_salary_benchmark",
                "hirebase_task_status",
                "hirebase_search_companies",
                "hirebase_get_company",
                "hirebase_company_jobs",
                "hirebase_embed_resume",
                "hirebase_job_categories",
                "hirebase_industries",
                "hirebase_contacts",
            ]
        );
        assert_eq!(ENTRY_SPECS.len(), entries.len());
        for entry in &entries {
            assert_eq!(entry.kind, EntryKind::Tool);
            let manifest = &entry.manifest;
            assert!(!manifest.description.is_empty());
            assert!(manifest.description.len() <= 1024);
            assert!(manifest.tags.iter().any(|tag| tag == "hirebase"));
            let input: Value =
                serde_json::from_str(&manifest.input_schema).expect("input_schema JSON");
            assert_eq!(input["type"], "object");
            assert!(input["properties"].is_object());
            let output: Value = serde_json::from_str(
                manifest
                    .output_schema
                    .as_deref()
                    .expect("output_schema present"),
            )
            .expect("output_schema JSON");
            assert_eq!(output["type"], "object");
            assert!(output["properties"].is_object());
            valid_price(&manifest.price);
            assert_eq!(manifest.price.rules.len(), 2);
            assert_eq!(manifest.price.rules[0].measure, "calls");
            assert_eq!(manifest.price.rules[0].rate, 0.0);
            assert_eq!(manifest.price.rules[0].per, 1.0);
            assert_eq!(manifest.price.rules[1].measure, "usd");
            assert_eq!(manifest.price.rules[1].rate, 1.0);
            assert_eq!(manifest.price.rules[1].per, 1.0);
            assert_eq!(
                1.0 * manifest.price.rules[0].rate / manifest.price.rules[0].per,
                0.0
            );
        }
        for name in &names {
            assert!(entry_spec(name).is_some(), "missing spec {name}");
        }
        assert!(entry_spec("nope").is_none());
    }

    #[test]
    fn schemas_declare_required_fields_and_limits() {
        let input = |name: &str| -> Value {
            let spec = entry_spec(name).expect("spec");
            (spec.input_schema)()
        };
        let output = |name: &str| -> Value {
            let spec = entry_spec(name).expect("spec");
            (spec.output_schema)()
        };

        assert_eq!(input("hirebase_get_job")["required"], json!(["job_id"]));
        assert_eq!(input("hirebase_lookup_jobs")["required"], json!(["urls"]));
        assert_eq!(
            input("hirebase_lookup_jobs")["properties"]["urls"]["minItems"],
            1
        );
        assert_eq!(
            input("hirebase_lookup_jobs")["properties"]["urls"]["maxItems"],
            100
        );
        assert_eq!(
            input("hirebase_neural_search")["required"],
            json!(["vector"])
        );
        assert_eq!(
            input("hirebase_task_status")["required"],
            json!(["task_id"])
        );
        assert_eq!(
            input("hirebase_get_company")["required"],
            json!(["company_slug"])
        );
        assert_eq!(
            input("hirebase_company_jobs")["required"],
            json!(["company_slug"])
        );

        let estimate = input("hirebase_estimate");
        assert_eq!(estimate["properties"]["limit"]["minimum"], 0);
        assert_eq!(estimate["properties"]["limit"]["maximum"], 100);
        let search = input("hirebase_search_jobs");
        assert_eq!(search["properties"]["limit"]["minimum"], 1);
        assert_eq!(search["properties"]["limit"]["maximum"], 100);
        assert!(search["properties"]["job_titles"].is_object());
        assert!(search["properties"]["geo_locations"].is_object());
        assert!(search["properties"]["job_types"]["items"]["enum"].is_array());
        let neural = input("hirebase_neural_search");
        assert!(neural["properties"]["vector"]["properties"]["query"].is_object());
        assert!(neural["properties"]["lexical"]["properties"]["job_titles"].is_object());
        let insights = input("hirebase_insights");
        assert_eq!(insights["properties"]["top_companies_limit"]["maximum"], 50);

        let benchmark = input("hirebase_salary_benchmark");
        assert_eq!(benchmark["properties"]["days_ago"]["minimum"], 1);
        assert_eq!(benchmark["properties"]["days_ago"]["maximum"], 365);
        assert_eq!(benchmark["properties"]["wait_ms"]["minimum"], 0);
        assert_eq!(benchmark["properties"]["wait_ms"]["maximum"], 40000);
        assert!(benchmark["properties"]["public_url"].is_object());
        assert!(benchmark["properties"]["job_title"].is_object());

        let companies = input("hirebase_search_companies");
        assert_eq!(companies["properties"]["limit"]["maximum"], 100);
        assert!(companies["properties"]["hiring_jobs"].is_object());
        let embed = input("hirebase_embed_resume");
        assert!(embed["properties"]["text"].is_object());
        assert!(embed["properties"]["file_base64"].is_object());
        assert!(input("hirebase_industries")["properties"]["industry"].is_object());

        assert_eq!(
            output("hirebase_estimate")["required"],
            json!([
                "cost",
                "would_bill",
                "usd",
                "limit",
                "matching_jobs",
                "note"
            ])
        );
        assert_eq!(output("hirebase_usage")["required"], json!(["meters"]));
        assert_eq!(input("hirebase_usage")["additionalProperties"], false);
        assert_eq!(
            output("hirebase_lookup_jobs")["required"],
            json!(["jobs", "matches", "not_found"])
        );
        assert_eq!(
            output("hirebase_search_jobs")["required"],
            json!([
                "jobs",
                "total_count",
                "company_count",
                "page",
                "limit",
                "total_pages"
            ])
        );
        assert_eq!(
            output("hirebase_task_status")["properties"]["state"]["enum"],
            json!(["queued", "processing", "finished", "failed", "canceled"])
        );
        assert_eq!(
            output("hirebase_job_categories")["required"],
            json!(["categories"])
        );
        assert!(output("hirebase_embed_resume")["properties"]["embedding"].is_object());
        assert!(output("hirebase_insights")["properties"]["top_companies"].is_object());
    }

    #[test]
    fn search_estimate_and_insights_bodies_validate_and_pass_through() {
        let request = search_jobs_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({
                "job_titles": ["Software Engineer"],
                "location_types": ["Remote"],
                "limit": 5,
                "page": 1,
                "keyword": null
            })),
        )
        .expect("request");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://api.hirebase.org/v2/jobs/search");
        assert!(
            request
                .headers
                .contains(&("x-api-key".to_string(), "key".to_string()))
        );
        assert!(
            request
                .headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        let body = request_body(&request);
        assert_eq!(body["job_titles"], json!(["Software Engineer"]));
        assert_eq!(body["limit"], 5);
        assert!(body.get("keyword").is_none());

        let estimate = estimate_request(
            "https://api.hirebase.org/",
            "key",
            &args(json!({"job_titles": ["Engineer"], "limit": 0})),
        )
        .expect("estimate");
        assert_eq!(estimate.url, "https://api.hirebase.org/v2/jobs/estimate");
        assert_eq!(request_body(&estimate)["limit"], 0);

        for bad in [
            json!({"limit": 101}),
            json!({"limit": 0}),
            json!({"page": 0}),
        ] {
            assert_eq!(
                search_jobs_request("https://api.hirebase.org", "k", &args(bad))
                    .expect_err("bad search")
                    .code,
                "invalid_request"
            );
        }
        for bad in [
            json!({"limit": 101}),
            json!({"limit": -1}),
            json!({"page": 0}),
        ] {
            assert_eq!(
                estimate_request("https://api.hirebase.org", "k", &args(bad))
                    .expect_err("bad estimate")
                    .code,
                "invalid_request"
            );
        }

        let insights = insights_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"job_titles": ["Engineer"], "top_companies_limit": 50})),
        )
        .expect("insights");
        assert_eq!(insights.url, "https://api.hirebase.org/v2/jobs/insights");
        assert_eq!(request_body(&insights)["top_companies_limit"], 50);
        for bad in [
            json!({"top_companies_limit": 0}),
            json!({"top_companies_limit": 51}),
        ] {
            assert_eq!(
                insights_request("https://api.hirebase.org", "k", &args(bad))
                    .expect_err("bad insights")
                    .code,
                "invalid_request"
            );
        }
    }

    #[test]
    fn neural_search_requires_vector_and_defaults_lexical() {
        let request = neural_search_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"vector": {"query": "senior rust engineer"}, "limit": 5})),
        )
        .expect("neural");
        assert_eq!(
            request.url,
            "https://api.hirebase.org/v2/jobs/neural-search"
        );
        let body = request_body(&request);
        assert_eq!(body["vector"]["query"], "senior rust engineer");
        assert_eq!(body["lexical"], json!({}));
        assert_eq!(body["limit"], 5);

        let with_vectors = build_neural_body(&args(json!({
            "vector": {"vectors": [[0.1, 0.2]], "score_threshold": 0.5},
            "lexical": {"location_types": ["Remote"]}
        })))
        .expect("vectors");
        assert_eq!(with_vectors["lexical"]["location_types"], json!(["Remote"]));

        for bad in [
            json!({}),
            json!({"vector": null}),
            json!({"vector": "query"}),
            json!({"vector": {"query": "  "}}),
            json!({"vector": {"job_ids": ["a", 1]}}),
            json!({"vector": {"artifact_id": ""}}),
            json!({"vector": {"vectors": ["nope"]}}),
            json!({"vector": {"score_threshold": 2}}),
            json!({"vector": {"query": "x"}, "lexical": ["nope"]}),
            json!({"vector": {"query": "x"}, "limit": 101}),
            json!({"vector": {"query": "x"}, "page": 0}),
        ] {
            assert_eq!(
                build_neural_body(&args(bad)).expect_err("bad neural").code,
                "invalid_request"
            );
        }
        assert!(build_neural_body(&args(json!({"vector": {}}))).is_ok());
    }

    #[test]
    fn get_job_request_encodes_id_and_markdown_query() {
        let request = get_job_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"job_id": "6a2f/14a4"})),
        )
        .expect("get");
        assert_eq!(request.method, "GET");
        assert_eq!(request.url, "https://api.hirebase.org/v2/jobs/6a2f%2F14a4");
        assert!(request.body.is_none());

        let request = get_job_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"job_id": "6a2f14a4", "return_markdown_description": true})),
        )
        .expect("get markdown");
        assert_eq!(
            request.url,
            "https://api.hirebase.org/v2/jobs/6a2f14a4?return_markdown_description=true"
        );
        assert_eq!(
            get_job_request("https://api.hirebase.org", "k", &args(json!({})))
                .expect_err("missing id")
                .code,
            "invalid_request"
        );
        assert_eq!(
            get_job_request(
                "https://api.hirebase.org",
                "k",
                &args(json!({"job_id": "x", "return_markdown_description": "yes"}))
            )
            .expect_err("bad bool")
            .code,
            "invalid_request"
        );
    }

    #[test]
    fn lookup_body_validates_urls() {
        let request = lookup_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"urls": [" https://jobs.ashbyhq.com/a/b ", "https://x.test/1"]})),
        )
        .expect("lookup");
        assert_eq!(request.url, "https://api.hirebase.org/v2/jobs/lookup");
        assert_eq!(
            request_body(&request)["urls"],
            json!(["https://jobs.ashbyhq.com/a/b", "https://x.test/1"])
        );
        for bad in [
            json!({}),
            json!({"urls": []}),
            json!({"urls": "https://x"}),
            json!({"urls": [""]}),
            json!({"urls": [1]}),
            json!({"urls": vec!["https://x"; 101]}),
        ] {
            assert_eq!(
                build_lookup_body(&args(bad)).expect_err("bad lookup").code,
                "invalid_request"
            );
        }
        let long = format!("https://x.test/{}", "a".repeat(2040));
        assert_eq!(
            build_lookup_body(&args(json!({"urls": [long]})))
                .expect_err("long url")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn salary_benchmark_body_requires_role_and_strips_wait_ms() {
        let body = build_salary_benchmark_body(&args(json!({
            "job_title": "Senior Software Engineer",
            "days_ago": 90,
            "include_expired": false,
            "wait_ms": 0
        })))
        .expect("body");
        assert_eq!(body["job_title"], "Senior Software Engineer");
        assert!(body.get("wait_ms").is_none());
        assert_eq!(body["include_expired"], false);

        for bad in [
            json!({}),
            json!({"wait_ms": 100}),
            json!({"job_title": "  "}),
            json!({"job_title": "x", "days_ago": 0}),
            json!({"job_title": "x", "days_ago": 366}),
            json!({"job_title": "x", "include_expired": "no"}),
            json!({"job_title": "x", "notify": 1}),
        ] {
            assert_eq!(
                build_salary_benchmark_body(&args(bad))
                    .expect_err("bad benchmark")
                    .code,
                "invalid_request"
            );
        }
        assert_eq!(wait_ms_arg(&args(json!({}))).expect("default"), 30_000);
        assert_eq!(wait_ms_arg(&args(json!({"wait_ms": 0}))).expect("zero"), 0);
        assert_eq!(
            wait_ms_arg(&args(json!({"wait_ms": 40000}))).expect("max"),
            40_000
        );
        assert_eq!(
            wait_ms_arg(&args(json!({"wait_ms": 40001})))
                .expect_err("over")
                .code,
            "invalid_request"
        );
        assert_eq!(
            salary_benchmark_request(
                "https://api.hirebase.org",
                "key",
                &args(json!({"public_url": "https://jobs.example/1"}))
            )
            .expect("request")
            .url,
            "https://api.hirebase.org/v2/jobs/salary-benchmark"
        );
    }

    #[test]
    fn task_status_company_and_reference_requests() {
        let task = task_status_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"task_id": "b707/c405"})),
        )
        .expect("task");
        assert_eq!(task.url, "https://api.hirebase.org/v2/tasks/b707%2Fc405");
        assert_eq!(
            task_status_request("https://api.hirebase.org", "k", &args(json!({})))
                .expect_err("missing")
                .code,
            "invalid_request"
        );

        let companies = search_companies_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"query": "climate tech", "limit": 3, "hide_recruiter_agencies": false})),
        )
        .expect("companies");
        assert_eq!(
            companies.url,
            "https://api.hirebase.org/v2/hirebase/companies/search"
        );
        assert_eq!(request_body(&companies)["limit"], 3);
        assert_eq!(request_body(&companies)["hide_recruiter_agencies"], false);
        assert_eq!(
            search_companies_request(
                "https://api.hirebase.org",
                "k",
                &args(json!({"limit": 101}))
            )
            .expect_err("limit")
            .code,
            "invalid_request"
        );

        let company = get_company_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"company_slug": "acme/inc"})),
        )
        .expect("company");
        assert_eq!(
            company.url,
            "https://api.hirebase.org/v2/hirebase/companies/acme%2Finc"
        );

        let jobs = company_jobs_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({
                "company_slug": "acme",
                "page": 2,
                "limit": 5,
                "sort_by": "date_posted",
                "sort_order": "desc",
                "job_board": "Greenhouse",
                "job_category": "Engineering Jobs"
            })),
        )
        .expect("company jobs");
        assert_eq!(
            jobs.url,
            "https://api.hirebase.org/v2/hirebase/companies/acme/jobs?page=2&limit=5&sort_by=date_posted&sort_order=desc&job_board=Greenhouse&job_category=Engineering%20Jobs"
        );
        for bad in [
            json!({"company_slug": "acme", "sort_by": "nope"}),
            json!({"company_slug": "acme", "sort_order": "up"}),
            json!({"company_slug": "acme", "limit": 0}),
        ] {
            assert_eq!(
                company_jobs_request("https://api.hirebase.org", "k", &args(bad))
                    .expect_err("bad company jobs")
                    .code,
                "invalid_request"
            );
        }

        let categories = job_categories_request("https://api.hirebase.org", "key");
        assert_eq!(
            categories.url,
            "https://api.hirebase.org/v2/jobs/data/categories"
        );
        let industries = industries_request("https://api.hirebase.org", "key", &args(json!({})))
            .expect("industries");
        assert_eq!(
            industries.url,
            "https://api.hirebase.org/v2/jobs/data/industries"
        );
        let sub = industries_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"industry": "Tech, Software & IT Services"})),
        )
        .expect("subindustries");
        assert_eq!(
            sub.url,
            "https://api.hirebase.org/v2/jobs/data/subindustries?industry=Tech%2C%20Software%20%26%20IT%20Services"
        );
    }

    #[test]
    fn embed_resume_builds_multipart_and_validates() {
        let request = embed_resume_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"text": "Ada Lovelace\nEngineer"})),
        )
        .expect("text embed");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://api.hirebase.org/v2/resumes/embed");
        assert!(request.headers.contains(&(
            "content-type".to_string(),
            format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}")
        )));
        let body = String::from_utf8(request.body.clone().expect("body")).expect("utf8");
        assert!(body.contains(&format!("--{MULTIPART_BOUNDARY}\r\n")));
        assert!(body.contains(
            "Content-Disposition: form-data; name=\"file\"; filename=\"resume.txt\"\r\n"
        ));
        assert!(body.contains("Content-Type: text/plain\r\n\r\nAda Lovelace\nEngineer\r\n"));
        assert!(body.ends_with(&format!("\r\n--{MULTIPART_BOUNDARY}--\r\n")));

        let pdf = embed_resume_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"file_base64": "aGVsbG8=", "filename": "My Resume.pdf"})),
        )
        .expect("pdf embed");
        let body = String::from_utf8(pdf.body.clone().expect("body")).expect("utf8");
        assert!(body.contains("filename=\"My Resume.pdf\""));
        assert!(body.contains("Content-Type: application/pdf\r\n\r\nhello\r\n"));

        let html = embed_resume_request(
            "https://api.hirebase.org",
            "key",
            &args(json!({"file_base64": "PGgxPkE8L2gxPg==", "mime_type": "text/html"})),
        )
        .expect("html embed");
        let body = String::from_utf8(html.body.clone().expect("body")).expect("utf8");
        assert!(body.contains("filename=\"resume.html\""));
        assert!(body.contains("Content-Type: text/html\r\n\r\n<h1>A</h1>\r\n"));

        for bad in [
            json!({}),
            json!({"text": "x", "file_base64": "eA=="}),
            json!({"text": "   "}),
            json!({"file_base64": "!!!"}),
            json!({"file_base64": "aGVsbG8="}),
            json!({"file_base64": "aGVsbG8=", "filename": "resume.xyz"}),
            json!({"text": "x", "mime_type": "bad mime"}),
        ] {
            assert_eq!(
                embed_resume_request("https://api.hirebase.org", "k", &args(bad))
                    .expect_err("bad embed")
                    .code,
                "invalid_request"
            );
        }
        assert_eq!(
            infer_mime("a.DOCX").as_deref(),
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
        );
        assert_eq!(infer_mime("a.md").as_deref(), Some("text/plain"));
        assert_eq!(infer_mime("a.rtf"), None);
        assert_eq!(sanitize_header_value("a\"b\nc"), "a'b c");
    }

    #[test]
    fn error_mapping_uses_detail_billing_code_and_status_fallbacks() {
        let err = upstream_http_error(401, &[], br#"{"detail":"Missing authorization header"}"#);
        assert_eq!((err.status, err.code.as_str()), (401, "unauthorized"));
        assert_eq!(err.message, "Missing authorization header");

        let err = upstream_http_error(
            401,
            &[("X-Billing-Code".to_string(), "auth_required".to_string())],
            br#"{"detail":"Sign in to access this endpoint"}"#,
        );
        assert_eq!((err.status, err.code.as_str()), (401, "auth_required"));
        assert_eq!(err.message, "Sign in to access this endpoint");

        let err = upstream_http_error(401, &[], br#"{"detail":"Invalid API key"}"#);
        assert_eq!((err.status, err.code.as_str()), (401, "unauthorized"));

        let err = upstream_http_error(
            422,
            &[],
            br#"{"detail":[{"type":"list_type","loc":["body","job_titles"],"msg":"Input should be a valid list","input":"x"}]}"#,
        );
        assert_eq!((err.status, err.code.as_str()), (422, "validation_error"));
        assert!(
            err.message
                .contains("body.job_titles: Input should be a valid list")
        );

        let err = upstream_http_error(
            403,
            &[("x-billing-code".to_string(), "feature_missing".to_string())],
            br#"{"detail":"Your current plan does not include access to this endpoint."}"#,
        );
        assert_eq!((err.status, err.code.as_str()), (403, "feature_missing"));

        let err = upstream_http_error(
            429,
            &[("x-billing-code".to_string(), "limit_exceeded".to_string())],
            br#"{"detail":"You've reached your plan's included usage"}"#,
        );
        assert_eq!((err.status, err.code.as_str()), (429, "limit_exceeded"));

        let err = upstream_http_error(
            402,
            &[],
            br#"{"detail":"Add the add-on.","code":"hm_addon_required"}"#,
        );
        assert_eq!((err.status, err.code.as_str()), (402, "hm_addon_required"));
        assert_eq!(err.message, "Add the add-on.");

        let err = upstream_http_error(429, &[], br#"{"detail":"Rate limit exceeded."}"#);
        assert_eq!((err.status, err.code.as_str()), (429, "rate_limited"));

        let err = upstream_http_error(500, &[], b"plain failure");
        assert_eq!((err.status, err.code.as_str()), (500, "upstream_error"));
        assert_eq!(err.message, "plain failure");

        let err = upstream_http_error(503, &[], b"");
        assert_eq!(err.message, "Hirebase returned HTTP 503");

        let long = "x".repeat(600);
        let err = upstream_http_error(400, &[], long.as_bytes());
        assert_eq!(err.message.chars().count(), 501);
    }

    #[test]
    fn estimate_outcome_is_self_describing() {
        let total = estimate_outcome(
            &http_response(200, json!({"cost": 242})),
            &args(json!({"limit": 0})),
        )
        .expect("estimate total");
        let env = envelope(&total);
        assert_eq!(env["usage"]["measures"]["usd"], 0.0);
        let content: Value =
            serde_json::from_str(env["content"][0]["text"].as_str().expect("text")).expect("json");
        assert_eq!(content["cost"], 242);
        assert_eq!(content["would_bill"], 242);
        assert_eq!(content["limit"], 0);
        assert_eq!(content["matching_jobs"], 242);
        assert!((content["usd"].as_f64().expect("usd") - 1.21).abs() < 1e-12);
        assert!(
            content["note"]
                .as_str()
                .unwrap()
                .contains("min(limit, total matches)")
        );

        let capped = estimate_outcome(
            &http_response(200, json!({"cost": 10})),
            &args(json!({"job_titles": ["x"]})),
        )
        .expect("estimate default limit");
        let content: Value = serde_json::from_str(
            envelope(&capped)["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("json");
        assert_eq!(content["limit"], 10);
        assert_eq!(content["would_bill"], 10);
        assert_eq!(content["matching_jobs"], Value::Null);
        assert!((content["usd"].as_f64().expect("usd") - 0.05).abs() < 1e-12);

        let smaller = estimate_outcome(
            &http_response(200, json!({"cost": 3})),
            &args(json!({"limit": 10})),
        )
        .expect("estimate smaller total");
        let content: Value = serde_json::from_str(
            envelope(&smaller)["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("json");
        assert_eq!(content["limit"], 10);
        assert_eq!(content["matching_jobs"], 3);
    }

    #[test]
    fn usage_request_is_a_free_get() {
        let request = usage_request("https://api.hirebase.org/", "key");
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.url,
            "https://api.hirebase.org/v2/billing/usage/summary"
        );
        assert!(request.body.is_none());
        assert!(
            request
                .headers
                .contains(&("x-api-key".to_string(), "key".to_string()))
        );
        let usage = free_json_outcome(&http_response(
            200,
            json!({"meters": [{"event_name": "m_jobs_api_calls", "display_name": "Jobs", "used": 26, "included": 1000, "remaining": 974}]}),
        ))
        .expect("usage");
        let env = envelope(&usage);
        assert_eq!(env["usage"]["measures"]["usd"], 0.0);
        assert_eq!(env["is_error"], false);
    }

    #[test]
    fn outcomes_map_usage_and_is_error() {
        let three_jobs = http_response(
            200,
            json!({"jobs": [{}, {}, {}], "total_count": 3, "company_count": 1, "page": 1, "limit": 3, "total_pages": 1}),
        );
        let out = jobs_outcome(&three_jobs).expect("jobs");
        let env = envelope(&out);
        assert_eq!(env["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(env["is_error"], false);
        assert_eq!(env["usage"]["measures"]["calls"], 1);
        assert!((env["usage"]["measures"]["usd"].as_f64().expect("usd") - 0.015).abs() < 1e-12);
        let content: Value =
            serde_json::from_str(env["content"][0]["text"].as_str().expect("text")).expect("json");
        assert_eq!(content["total_count"], 3);

        let free = free_json_outcome(&http_response(200, json!({"cost": 100}))).expect("free");
        let env = envelope(&free);
        assert_eq!(env["usage"]["measures"]["calls"], 1);
        assert_eq!(env["usage"]["measures"]["usd"], 0.0);
        assert_eq!(env["is_error"], false);

        let single = single_job_outcome(&http_response(200, json!({"_id": "a"}))).expect("job");
        assert!(
            (envelope(&single)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.005)
                .abs()
                < 1e-12
        );

        let lookup = lookup_outcome(&http_response(
            200,
            json!({"jobs": [{}], "matches": [], "not_found": []}),
        ))
        .expect("lookup");
        assert!(
            (envelope(&lookup)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.005)
                .abs()
                < 1e-12
        );

        let companies = companies_outcome(&http_response(
            200,
            json!({"companies": [{}, {}], "total_count": 2, "page": 1, "limit": 2, "total_pages": 1}),
        ))
        .expect("companies");
        assert!(
            (envelope(&companies)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.02)
                .abs()
                < 1e-12
        );

        let company = company_outcome(&http_response(
            200,
            json!({"company": {"company_slug": "a"}, "jobs": []}),
        ))
        .expect("company");
        assert!(
            (envelope(&company)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.01)
                .abs()
                < 1e-12
        );

        let company_jobs = company_jobs_outcome(&http_response(
            200,
            json!({"jobs": [{}, {}], "job_categories": [], "total_count": 2, "page": 1, "limit": 2, "total_pages": 1}),
        ))
        .expect("company jobs");
        assert!(
            (envelope(&company_jobs)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.01)
                .abs()
                < 1e-12
        );

        let embed = embed_outcome(&http_response(
            200,
            json!({"resume": {}, "embedding": [0.1, 0.2]}),
        ))
        .expect("embed");
        assert!(
            (envelope(&embed)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.002)
                .abs()
                < 1e-12
        );

        let insights = Outcome::ok(vec![text_block(&json!({"headline": {}}))], INSIGHTS_USD);
        assert!(
            (envelope(&insights)["usage"]["measures"]["usd"]
                .as_f64()
                .unwrap()
                - 0.01)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn task_outcomes_classify_states_and_cost() {
        let finished = task_status_outcome(&http_response(
            200,
            json!({"id": "t", "type": "salary_benchmark", "state": "finished", "result": {}}),
        ))
        .expect("task");
        assert!(!finished.is_error);
        assert_eq!(finished.usd, 0.0);

        let failed = task_status_outcome(&http_response(
            200,
            json!({"id": "t", "type": "salary_benchmark", "state": "failed", "error_code": "x"}),
        ))
        .expect("failed task");
        assert!(failed.is_error);
        assert_eq!(failed.usd, 0.0);

        let pending =
            salary_task_outcome(json!({"id": "t", "type": "salary_benchmark", "state": "queued"}));
        assert!(!pending.is_error);
        assert_eq!(pending.usd, 0.25);
        let done = salary_task_outcome(
            json!({"id": "t", "type": "salary_benchmark", "state": "finished"}),
        );
        assert!(!done.is_error);
        assert_eq!(done.usd, 0.25);
        let failed =
            salary_task_outcome(json!({"id": "t", "type": "salary_benchmark", "state": "failed"}));
        assert!(failed.is_error);
        assert_eq!(failed.usd, 0.0);
        let canceled = salary_task_outcome(
            json!({"id": "t", "type": "salary_benchmark", "state": "canceled"}),
        );
        assert!(canceled.is_error);
        assert_eq!(canceled.usd, 0.0);

        assert!(task_is_terminal(&json!({"state": "finished"})));
        assert!(task_is_terminal(&json!({"state": "failed"})));
        assert!(task_is_terminal(&json!({"state": "canceled"})));
        assert!(!task_is_terminal(&json!({"state": "processing"})));
        assert!(!task_is_terminal(&json!({})));
        assert_eq!(task_id(&json!({"id": " abc "})), Some("abc"));
        assert_eq!(task_id(&json!({"id": "  "})), None);
        assert_eq!(next_delay(1000, 3000), 1500);
        assert_eq!(next_delay(2500, 3000), 3000);
        const {
            assert!(TOOL_POLL_BUDGET_MS < 60_000);
            assert!(DEFAULT_WAIT_MS <= TOOL_POLL_BUDGET_MS);
        }
    }

    #[test]
    fn failures_map_to_provider_errors() {
        let err = jobs_outcome(&http_response_headers(
            401,
            &[("X-Billing-Code", "auth_required")],
            json!({"detail": "Sign in to access this endpoint"}),
        ))
        .expect_err("401");
        assert_eq!((err.status, err.code.as_str()), (401, "auth_required"));

        let err = company_outcome(&http_response(
            404,
            json!({"detail": "No live or archived posting has the id 'x'."}),
        ))
        .expect_err("404");
        assert_eq!((err.status, err.code.as_str()), (404, "not_found"));

        let invalid = http_response_text(200, &[], b"not json");
        let err = jobs_outcome(&invalid).expect_err("bad json");
        assert_eq!((err.status, err.code.as_str()), (502, "upstream_error"));
        assert!(err.message.contains("invalid JSON"));

        let err =
            task_status_outcome(&http_response(500, json!({"detail": "boom"}))).expect_err("500");
        assert_eq!((err.status, err.code.as_str()), (500, "upstream_error"));
        assert_eq!(err.message, "boom");
    }

    #[test]
    fn opaque_call_validates_envelope_and_entry() {
        let payload = opaque_payload(json!({"job_id": "abc"}));
        let (args, entry) =
            opaque_call(&invocation(Some("hirebase_get_job"), &payload)).expect("ok");
        assert_eq!(args["job_id"], "abc");
        assert_eq!(entry, "hirebase_get_job");

        let (args, _) = opaque_call(&invocation(
            Some("hirebase_job_categories"),
            &json!({"schema": OPAQUE_REQUEST_SCHEMA})
                .to_string()
                .into_bytes(),
        ))
        .expect("no arguments");
        assert!(args.is_empty());

        let err = opaque_call(&invocation(
            Some("hirebase_get_job"),
            &json!({"schema": "wrong", "arguments": {}})
                .to_string()
                .into_bytes(),
        ))
        .expect_err("schema");
        assert_eq!(err.code, "invalid_request");

        let err = opaque_call(&invocation(
            Some("hirebase_get_job"),
            &json!({"arguments": {}}).to_string().into_bytes(),
        ))
        .expect_err("no schema");
        assert_eq!(err.code, "invalid_request");

        let err = opaque_call(&invocation(Some("nope"), &payload)).expect_err("entry");
        assert_eq!(err.code, "invalid_request");

        let err = opaque_call(&invocation(None, &payload)).expect_err("no entry");
        assert_eq!(err.code, "invalid_request");

        let err = opaque_call(&invocation(
            Some("hirebase_get_job"),
            &json!({"schema": OPAQUE_REQUEST_SCHEMA, "arguments": []})
                .to_string()
                .into_bytes(),
        ))
        .expect_err("args");
        assert_eq!(err.code, "invalid_request");
    }

    #[test]
    fn opaque_bytes_rounds_usd_and_keeps_content() {
        let outcome = Outcome {
            content: vec![json!({"type": "text", "text": "hi"})],
            is_error: true,
            usd: 0.0150000000001,
        };
        let env: Value =
            serde_json::from_slice(&opaque_bytes(&outcome).expect("bytes")).expect("json");
        assert_eq!(env["schema"], OPAQUE_RESPONSE_SCHEMA);
        assert_eq!(env["content"][0]["text"], "hi");
        assert_eq!(env["is_error"], true);
        assert_eq!(env["usage"]["measures"]["calls"], 1);
        assert_eq!(env["usage"]["measures"]["usd"], 0.015);

        let negative = Outcome {
            content: vec![],
            is_error: false,
            usd: -1.0,
        };
        let env: Value =
            serde_json::from_slice(&opaque_bytes(&negative).expect("bytes")).expect("json");
        assert_eq!(env["usage"]["measures"]["usd"], 0.0);
    }

    #[test]
    fn error_message_appends_checkout_url_and_salary_poll_error_keeps_cost() {
        let err = upstream_http_error(
            429,
            &[("x-billing-code".to_string(), "insufficient_balance".to_string())],
            br#"{"detail":"You've used your 1,000 free jobs.","checkout_url":"https://app.hirebase.org/billing/add-funds?amount=5"}"#,
        );
        assert_eq!(
            (err.status, err.code.as_str()),
            (429, "insufficient_balance")
        );
        assert!(err.message.contains("You've used your 1,000 free jobs."));
        assert!(
            err.message
                .contains("https://app.hirebase.org/billing/add-funds?amount=5")
        );

        let outcome = salary_poll_error_outcome(
            &json!({"id": "t1", "type": "salary_benchmark", "state": "queued"}),
            Some("t1"),
            provider_error(504, "timeout", "poll timed out"),
        );
        assert!(outcome.is_error);
        assert_eq!(outcome.usd, 0.25);
        let payload: Value =
            serde_json::from_str(outcome.content[0]["text"].as_str().expect("text")).expect("json");
        assert_eq!(payload["task_id"], "t1");
        assert_eq!(payload["task"]["state"], "queued");
        assert_eq!(payload["error"]["code"], "timeout");
        assert_eq!(payload["error"]["status"], 504);
    }

    #[test]
    fn salary_benchmark_schema_declares_role_any_of() {
        let schema = salary_benchmark_input();
        assert_eq!(
            schema["anyOf"],
            json!([{"required": ["public_url"]}, {"required": ["job_title"]}])
        );
    }

    #[test]
    fn embed_text_over_five_megabytes_is_rejected() {
        let big = "a".repeat(MAX_RESUME_BYTES + 1);
        let err =
            embed_resume_request("https://api.hirebase.org", "k", &args(json!({"text": big})))
                .expect_err("too big");
        assert_eq!(err.code, "invalid_request");
    }

    #[test]
    fn multipart_body_layout_is_well_formed() {
        let body = multipart_body("BOUND", "resume.pdf", "application/pdf", b"PDF");
        let text = String::from_utf8(body).expect("utf8");
        assert_eq!(
            text,
            "--BOUND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"resume.pdf\"\r\nContent-Type: application/pdf\r\n\r\nPDF\r\n--BOUND--\r\n"
        );
        let body = multipart_body("BOUND", "a\"b.txt", "text/plain", b"x");
        let text = String::from_utf8(body).expect("utf8");
        assert!(text.contains("filename=\"a'b.txt\""));
    }

    #[test]
    fn contacts_request_routes_job_and_reveal_modes() {
        let request = contacts_request(
            "https://api.hirebase.org",
            "k",
            &args(json!({
                "job_id": "j1",
                "functions": ["recruiting"],
                "relationships": ["hiring_manager"],
                "exclude": {"linkedin_urls": ["https://linkedin.com/in/x"], "emails": ["a@b.c"]},
                "reveal_email": true
            })),
        )
        .expect("job contacts");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://api.hirebase.org/v2/jobs/contacts");
        assert_eq!(
            request_body(&request),
            json!({
                "job_id": "j1",
                "functions": ["recruiting"],
                "relationships": ["hiring_manager"],
                "exclude": {"linkedin_urls": ["https://linkedin.com/in/x"], "emails": ["a@b.c"]},
                "reveal_email": true
            })
        );
        // reveal_email defaults false on contacts_extraction.
        let request = contacts_request(
            "https://api.hirebase.org/",
            "k",
            &args(json!({"job_id": "j1"})),
        )
        .expect("default");
        assert_eq!(request.url, "https://api.hirebase.org/v2/jobs/contacts");
        assert_eq!(request_body(&request), json!({"job_id": "j1"}));

        // linkedin_url posts /v2/contacts/reveal with reveal_email default true.
        let request = contacts_request(
            "https://api.hirebase.org",
            "k",
            &args(json!({"linkedin_url": "https://linkedin.com/in/jane", "name": "Jane"})),
        )
        .expect("reveal");
        assert_eq!(request.url, "https://api.hirebase.org/v2/contacts/reveal");
        assert_eq!(
            request_body(&request),
            json!({
                "linkedin_url": "https://linkedin.com/in/jane",
                "name": "Jane",
                "reveal_email": true
            })
        );
        let request = contacts_request(
            "https://api.hirebase.org",
            "k",
            &args(json!({"linkedin_url": "https://linkedin.com/in/jane", "reveal_email": false})),
        )
        .expect("reveal no email");
        assert_eq!(request_body(&request)["reveal_email"], false);

        for (bad, needle) in [
            (json!({}), "requires"),
            (
                json!({"job_id": "j1", "linkedin_url": "https://x"}),
                "not both",
            ),
            (json!({"job_id": "j1", "name": "Jane"}), "name"),
            (
                json!({"linkedin_url": "https://x", "relationships": ["hr"]}),
                "relationships",
            ),
            (json!({"job_id": "j1", "bogus": 1}), "unknown argument"),
            (json!({"job_id": "j1", "functions": "hr"}), "functions"),
            (
                json!({"job_id": "j1", "exclude": {"bogus": []}}),
                "exclude field",
            ),
            (
                json!({"job_id": "j1", "reveal_email": "yes"}),
                "reveal_email",
            ),
        ] {
            let error =
                contacts_request("https://api.hirebase.org", "k", &args(bad)).expect_err("bad");
            assert_eq!(
                (error.status, error.code.as_str()),
                (400, "invalid_request")
            );
            assert!(error.message.contains(needle), "{}", error.message);
        }
    }
}
