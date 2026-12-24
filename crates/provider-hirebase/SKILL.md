---
name: hirebase
description: Reference for the sixteen hirebase_* Hirebase tools — live job search and neural search, job details, company data, market insights, salary benchmarks, resume embedding, task status and hiring-manager contacts — with meters, prices, limits and error handling.
---

# Hirebase — live job data, companies, salaries and contacts

Sixteen `hirebase_*` tools wrap the Hirebase API (`https://api.hirebase.org`,
`x-api-key`) as opaque JSON tools. The full job-hunt workflow lives in the `jobs` skill
of the jobs plugin; this skill is the tool reference, the meters and the costs.

## Tools

- `hirebase_estimate` — how many jobs a search with these filters and `limit` would bill
  (`would_bill`, `usd` at $0.005/job, `matching_jobs`; `limit: 0` returns the total match
  count). Free; Free accounts get 20 estimates per 24h, then 429 `free_estimate_limit`.
- `hirebase_usage` — live remaining allowance per meter (`event_name`, `used`,
  `included`, `remaining`), billing source and period. Free; call it before spending.
- `hirebase_search_jobs` — lexical filters: `job_titles`, `keywords`, `location_types`
  (`Remote` / `Hybrid` / `In-Person`), `geo_locations` (`{city, region, country}`;
  remote roles still need a geography filter), `experience`, `yoe`, `salary`, `days_ago`,
  `job_types`, `company_types`, `industry`, `job_category`, `sort_by`, `limit`, `page`,
  `cursor`. Bills 1 job per job returned ($0.005 each).
- `hirebase_neural_search` — semantic search: `vector.query` (natural language),
  `vector.vectors` (768-dim embeddings), `vector.job_ids` (more like these) or
  `vector.artifact_id`, plus `lexical` filters and `limit`. Bills 1 job per result.
- `hirebase_get_job` — full job record by `job_id` (the job's `_id`); optional
  `return_markdown_description`. Bills 1 job ($0.005). Output fields include
  `job_title`, `company_name`, `location_raw`, `location_type`, `salary_range`,
  `application_link`, `date_posted`, `description`, `requirements_summary`, `skills`.
- `hirebase_lookup_jobs` — resolve 1–100 posting URLs; billed only for jobs found
  ($0.005 each).
- `hirebase_insights` — cohort market insights: top companies, salary distribution,
  remote %, technologies, skills, locations and level splits; accepts the search filters
  plus `top_companies_limit` (1–50). Costs 1 insights call ($0.01), no jobs allowance.
- `hirebase_salary_benchmark` — posted-pay benchmark by `public_url` or `job_title`;
  queues a task, polls up to `wait_ms` (default 30000) and returns the task; poll
  `hirebase_task_status` if still running. Costs $0.25 (refunded on failure; Free: 5).
- `hirebase_task_status` — read an async task by `task_id`: `state`
  (`queued`/`processing`/`finished`/`failed`/`canceled`), `progress`, `error_code`,
  `result`. Free. Task types: `salary_benchmark`, `contacts_extraction`, `enrich_contact`,
  `export_job_data`, `export_expired_jobs`.
- `hirebase_search_companies` — company search by `company_name`, `query`, `industry`,
  `company_types`, `hq_geolocations`, `technology_slugs`, `hiring_job_titles` and more.
  Bills 1 company per company returned ($0.01 each).
- `hirebase_get_company` — company profile by `company_slug` plus a sample of its jobs.
  Bills 1 company ($0.01).
- `hirebase_company_jobs` — a company's open jobs by `company_slug` with `page`,
  `limit`, `job_board`, `job_category`. Bills 1 job per job returned ($0.005 each).
- `hirebase_embed_resume` — parse a resume and return a 768-dim `embedding` for semantic
  search (send `text`, or `file_base64` + `filename` + `mime_type`, PDF/DOCX/text ≤ 5 MB).
  Costs $0.002 (Free plan includes 0 resume embeds and needs a pay-as-you-go balance);
  **the resume is uploaded to Hirebase**.
- `hirebase_job_categories` — the job category tags accepted by `job_category`. Free.
- `hirebase_industries` — top-level industries, or subindustries for `industry`. Free.
- `hirebase_contacts` — the Hiring Manager API. Send `job_id` to start a
  `contacts_extraction` task (`POST /v2/jobs/contacts`), optionally with `functions`
  (`legal`, `hr`, `recruiting`, `executive`, `other`), `relationships` (`hiring_manager`,
  `function_leader`, `recruiter`, `hr`, `executive`, `other`), `exclude`
  (`linkedin_urls`, `emails`), `reveal_email` (default false) and `reveal_phone` (default
  false); or send `linkedin_url` (plus optional `name`) to start an `enrich_contact` task
  (`POST /v2/contacts/reveal`, `reveal_email` defaults true, `reveal_phone` false). It
  returns the task object immediately; poll `hirebase_task_status` (free) until
  finished. Costs settled when the task finishes: Free accounts get 5 free lookups; paid
  included Hiring Manager runs first, then $0.30 per run that finds at least one contact;
  `reveal_email` $0.05 per email found and `reveal_phone` $0.40 per phone found; nothing
  is charged when no contact is found or the task fails.

Every call is `atomic-router.opaque.request/v1` `{arguments}` and answers
`atomic-router.opaque.response/v1` with the upstream JSON as a text content block; the
actual cost is reported as `measures.usd` on the router request record and is an
estimate from Hirebase's list prices.

## Meters, costs and allowance

- Hirebase bills per result: **jobs $0.005 each** (search, neural search, get job, lookup
  found jobs, company jobs), **companies $0.01 each** (search, get company), **insights
  $0.01**, **salary benchmark $0.25**, **resume embed $0.002**. `hirebase_estimate`,
  `hirebase_usage`, `hirebase_task_status`, `hirebase_job_categories` and
  `hirebase_industries` are free.
- **Free plan lifetime allowance:** 1,000 jobs, 100 companies, 25 insights, 5 salary
  benchmarks, 0 resume embeds, 5 Hiring Manager lookups; 20 job estimates per 24h.
  These published limits live in `docs/keys-needed.md`; `hirebase_usage` is the live
  source of truth for remaining `included` / `remaining` amounts — check it before
  spending and tell the user.
- Announce calls that spend allowance: say the likely cost (jobs × $0.005, $0.01 per
  company, $0.01 per insights call, $0.25 per benchmark, $0.30 per Hiring Manager run
  after included runs, $0.05 per email reveal) and keep limits small (5–10).
- On a hard cap or empty balance Hirebase answers 429 with `X-Billing-Code`
  (`limit_exceeded`, `insufficient_balance`, `spend_limit_reached`, `overage_cap_reached`,
  `free_estimate_limit`). Do not retry quota 429s; lower `limit` or tell the user to top
  up (the message includes Hirebase's top-up link when given). Only a 429 with
  Retry-After and no billing code is a rate limit — wait and retry.

## Privacy and truthfulness

- Ask before `hirebase_embed_resume` (privacy rule): the resume text or file is uploaded
  to and saved at Hirebase (a third party). Always ask the user for explicit consent
  before sending a real CV.
- Search queries, job and company identifiers and contacts requests go to Hirebase's
  API. Never put secrets into filters or queries; never print API keys.
- The tools return live market data: salary answers are posted-range market data, not
  offers; treat thin samples (`count`, `grade`) as directional. Save large tool output to
  a file and read only the fields you need.

## Errors

Hirebase errors arrive as `provider-error {status, code, message}` from `{detail}` JSON
(422 `validation_error` has a `detail` array of field errors, e.g. unknown filters return
422 — use `job_types` plural) plus `X-Billing-Code` (`auth_required`,
`feature_missing`, `limit_exceeded`, `insufficient_balance`, `hm_runs_used_up`,
`hm_addon_required`) or a body `code`. Common ones: 401 `unauthorized` / `auth_required`
(bad or missing key), 403 `feature_missing` (plan lacks the feature; Free Hiring Manager
requires the add-on beyond its 5 free lookups and `enrich_contact`), 402
`hm_addon_required` / `payment_failed`, 429 quota vs rate limit, 404 `not_found` (unknown
job id / company slug / task), 5xx `upstream_error`. Read the message, fix the input,
never retry blindly.
