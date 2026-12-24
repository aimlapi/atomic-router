---
name: jobs
description: Run a full job hunt through the hirebase_* tools — interview the user into a profile, write a truthful resume, estimate and search live Hirebase jobs, match by semantic search, check salary and market insights, tailor, and assemble the application package.
---

# Jobs — the job-hunt workflow (on Hirebase)

Fourteen `hirebase_*` MCP tools wrap a complete job hunt over Hirebase live job data
(9.5M+ jobs from employer career pages and ATSs). All state lives in the
conversation — pass each tool's output into the next call and save files in the working
directory.

## Order of work

1. **Interview the user yourself → `profile.md`.** Ask one question at a time until you
   have: full name, email, phone, location, links (LinkedIn/portfolio), a short summary,
   work experience (title, company, dates, responsibilities, achievements), education,
   skills, and preferences (target titles, locations, remote/hybrid/on-site, seniority,
   salary floor, visa needs). Ask a follow-up when an answer is vague; never invent a
   fact. Then write `profile.md` in the working directory (readable Markdown or JSON) so
   the user and later steps can inspect it.
2. **Write a truthful resume → `resume.md`.** Build the resume from `profile.md` only:
   never invent employers, titles, dates, degrees, skills, metrics or achievements.
   Mark gaps as `[MISSING: …]` instead of guessing, and ask the user to fill them.
   Optionally call `hirebase_embed_resume` with `{"text": <resume.md>}` to get Hirebase's
   parsed resume + 768-dim embedding ($0.002; Free includes 0 and needs a balance — skip
   it if the call answers a quota 429 (`limit_exceeded` or `insufficient_balance`)).
3. **Size the search first — free.** Call `hirebase_estimate` with your filters (and
   `limit: 0` for the total match count, or the `limit` you plan). It costs nothing and
   tells you how many jobs a search would bill. Use `hirebase_industries` /
   `hirebase_job_categories` (free) to pick valid `industry` / `job_category` values
   when needed.
4. **Search small, then refine.**
   - Structured filters: `hirebase_search_jobs` with `job_titles`, `keywords`,
     `location_types` (`Remote`/`Hybrid`/`In-Person`), `geo_locations`
     (`[{"city":…,"region":…,"country":…}]`), `experience`, `yoe`, `salary`,
     `days_ago`, `job_types`, `company_types`, `industry`, `sort_by`.
   - Natural-language / resume matching: `hirebase_neural_search` with
     `{"vector": {"query": "<role description or resume summary sentence>"}, "lexical": {...},
     "limit": 10}` — or `vector.vectors: [<embedding>]` from `hirebase_embed_resume`
     (wrap the returned flat 768-number embedding in a list), or `vector.job_ids` for
     more-like-this.
   **Every job returned costs 1 job ($0.005).** Default `limit` is 10; start at `limit: 5`
   or `10` and only raise it after `hirebase_estimate` says the query is tight. Present the
   shortlist (`_id`, title, company, location, salary, `application_link`) to the user.
5. **Fetch details for the shortlist.** `hirebase_get_job` with `job_id` (the job's `_id`; add
   `return_markdown_description: true` for a clean full description). Each call costs 1
   job ($0.005). Already-known URLs can be resolved with `hirebase_lookup_jobs`
   (`urls`, billed only for jobs found); use `hirebase_insights` for a cohort's salary
   percentiles, remote %, top companies, technologies and skills ($0.01, no jobs
   allowance).
6. **Check pay (optional).** `hirebase_salary_benchmark` with `job_title` (or
   `public_url`) and optional `geo_locations`/`yoe_range`/`salary_range`. It queues a
   task and polls up to `wait_ms` (default 30 s); if the returned task is not `finished`,
   call `hirebase_task_status` with its `task_id` (the task's `id`). Costs $0.25 (refunded if the task fails);
   Free includes 5 — tell the user the price before calling. Treat thin samples (low
   `count`/`grade`) as directional.
7. **Score and tailor per job (in your own reasoning).** For each top job, score fit
   (0–100) against `profile.md` + the job description with a one-line reason; be strict.
   Tailor `resume.md` per job without inventing facts, and write a short truthful cover
   letter (150–250 words) naming the company, role and matching evidence. Optionally look
   up the company with `hirebase_search_companies` / `hirebase_get_company` /
   `hirebase_company_jobs` (company search/get bills $0.01 per company returned, company
   jobs $0.005 per job returned — keep limits at 1–3).
8. **Submit — assemble the package and hand off.** Build the application package:
   tailored resume, cover letter, answers to the posting's questions from the profile
   (`name`, `email`, `phone`, `location`, links, salary floor, work authorization,
   remote), and the `application_link` (or any contact email in the posting). **Show the
   whole package to the user and get explicit consent before applying.** There is no
   submission channel in this plugin yet: execute the `application_link` with your
   browser tool (or email tool) when available, else give the user the package to
   submit. Report exactly what was actually sent; never claim an application was
   submitted unless it was.

## Cost and allowance rules

- Hirebase bills per result and per request: **jobs $0.005 each** (search, neural
  search, get job, lookup found jobs, company jobs), **companies $0.01 each** (search,
  get company), **insights $0.01**, **salary benchmark $0.25**, **resume embed $0.002**.
  Free, with no allowance used: `hirebase_estimate`, `hirebase_task_status`,
  `hirebase_job_categories`, `hirebase_industries`.
- **Estimate first.** `hirebase_estimate` is free; call it before any search over a few
  jobs or raising `limit`.
- **Announce calls that spend the job allowance** (any search, neural search, get job,
  lookup, company call) — say the likely cost (`limit × $0.005` for jobs, `$0.01` per
  company, `$0.25` per benchmark) and keep `limit` small (5–10). Never call a
  `limit: 100` search without checking the estimate.
- On a hard cap or empty balance Hirebase answers `429` with `X-Billing-Code`
  (`limit_exceeded`, `insufficient_balance`, `spend_limit_reached`, `overage_cap_reached`,
  `free_estimate_limit`). Do not retry quota 429s; lower `limit` or tell the user to top
  up (the error message includes Hirebase's top-up link when given). Only a 429 with
  `Retry-After` and no billing code is a rate limit — wait and retry.
- The router records each call's exact list-price cost as `usage.measures.usd` on the
  request record (not in the tool result). Estimate the spend from what you asked for or
  got back (jobs × $0.005, companies × $0.01, insights $0.01, benchmark $0.25, resume
  embed $0.002) and say it is an estimate if the user asks what it cost.

## Truthfulness rules

- The profile, resume and cover letter may contain **only** facts the user confirmed.
  Missing details stay flagged (`[MISSING: …]`) — ask, never fill them in yourself.
- Salary answers are posted-range market data, not offers; say so. A benchmark with a
  thin sample is directional.
- Show the user the shortlist and the final package before anything is sent.

## Errors

Hirebase errors arrive as `provider-error {status, code, message}` from `{detail}` JSON
(422 `validation_error` has a `detail` array of field errors) plus `X-Billing-Code`
(e.g. `auth_required`, `feature_missing`, `limit_exceeded`, `insufficient_balance`) or a
body `code`. Common ones: `401 unauthorized` (bad/missing key — `auth_required` on
"Sign in to access this endpoint"), `403 feature_missing` (plan lacks the feature),
`422 validation_error` (fix the argument: unknown filters return 422, e.g. use
`job_types` plural), `429` quota vs rate limit (see above), `404 not_found` (unknown job
id / company slug / task), `5xx upstream_error`. Read the message, fix the input, never
retry blindly, never print API keys.
