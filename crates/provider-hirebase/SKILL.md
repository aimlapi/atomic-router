---
name: jobs
description: Run a full job hunt through the hirebase_* tools — check remaining allowance and cost, interview the user into a profile, write a truthful resume, estimate and search live Hirebase jobs with the right geography filters, match by semantic search, check salary and market insights, tailor, and assemble the application package.
---

# Jobs — the job-hunt workflow (on Hirebase)

Fifteen `hirebase_*` MCP tools wrap a complete job hunt over Hirebase live job data
(9.5M+ jobs from employer career pages and ATSs). All state lives in the
working directory — pass each tool's output into the next call only as needed.

## Working files and context budget

- Write `profile.md` and `resume.md` in the working directory; they are the only source
  of facts about the candidate.
- Tool output is large: a 10-job search is ~68 KB, `hirebase_get_job` ~19 KB, a salary
  benchmark ~27 KB. **Save every large tool result to a file** (for example
  `out/search-1.json`, `out/job-<id>.json`, `out/benchmark.json`), read only the fields
  you need, and keep just `_id` values and small summaries in the conversation. Do not
  paste a full result into context.

## Order of work

1. **Interview the user yourself → `profile.md`.** Ask one question at a time until you
   have: full name, email, phone, location, links (LinkedIn/portfolio), a short summary,
   work experience (title, company, dates, responsibilities, achievements), education,
   skills, and preferences (target titles, locations, work arrangement, seniority,
   salary floor, visa needs). Ask a follow-up when an answer is vague; never invent a
   fact. Then write `profile.md` in the working directory (readable Markdown or JSON) so
   the user and later steps can inspect it.
2. **Write a truthful resume → `resume.md`.** Build the resume from `profile.md` only:
   never invent employers, titles, dates, degrees, skills, metrics or achievements.
   Mark gaps as `[MISSING: …]` instead of guessing, and ask the user to fill them.
   Optionally call `hirebase_embed_resume` with `{"text": <resume.md>}` to get Hirebase's
   parsed resume + 768-dim embedding ($0.002; the Free plan includes 0 and needs a
   pay-as-you-go balance — skip it if the call answers a quota 429 (`limit_exceeded` or
   `insufficient_balance`)).
   **Privacy — ask first.** `hirebase_embed_resume` uploads and saves the resume text or
   file at Hirebase (a third party). Get the user's explicit consent before calling it;
   do not paste a real CV into it without asking.
3. **Check allowance, then size the search — both free.**
   - `hirebase_usage` returns the account's live remaining allowance per meter
     (`meters[]`: `event_name`, `display_name`, `used`, `included`, `remaining`) plus
     billing source and period. Call it before spending and tell the user what is left.
   - `hirebase_estimate` accepts the same filters as `hirebase_search_jobs` (and
     `limit`, default 10; `limit: 0` for the total match count). It returns
     `{"cost": 242, "would_bill": 242, "usd": 1.21, "limit": 10, "matching_jobs": null, "note": "…"}`:
     `cost` and `would_bill` are the **number of matching jobs** a search with that
     `limit` would bill (`min(limit, total matches)`) — a job count, not dollars; `usd`
     is the list price at $0.005/job; `limit` is the effective limit (sent value or 10);
     `matching_jobs` is the total count when known (`limit: 0`, or `cost < limit`) and
     `null` when the total is at least `limit`. It is free (Free accounts: 20 estimates
     per 24h, then 429 `free_estimate_limit`).
   - Use `hirebase_job_categories` / `hirebase_industries` (free) to pick valid
     `job_category` / `industry` values when needed.
4. **Search small, then refine.**
   - Structured filters on `hirebase_search_jobs`: `job_titles`, `keywords`,
     `location_types` (`"Remote"` / `"Hybrid"` / `"In-Person"` — work arrangement, **not
     geography**), `geo_locations` (`[{"city": …, "region": …, "country": …}]` —
     geography; a job matches if any of its locations fit), `experience`, `yoe`,
     `salary`, `days_ago`, `job_types`, `company_types`, `industry`, `sort_by`, `limit`,
     `page`, `cursor`.
   - **Remote roles need a geography filter.** `location_types: ["Remote"]` alone
     matches remote jobs worldwide (mostly US/Canada). For a Berlin-based candidate
     looking for remote roles use `{"location_types": ["Remote"], "geo_locations":
     [{"country": "Germany"}]}` — 6 of 6 German roles instead of 9 of 10 US/Canada
     roles. Do not rely on `geo_locations: [{"city": "Berlin"}]` with `Remote`: remote
     postings often carry only the country. Check `hirebase_estimate` for the filtered
     query before spending.
   - Natural-language / resume matching: `hirebase_neural_search` with
     `{"vector": {"query": "<role description or resume summary sentence>"}, "lexical": {...},
     "limit": 10}` — or `vector.vectors: [<embedding>]` from `hirebase_embed_resume`
     (wrap the returned flat 768-number `embedding` in a list), or `vector.job_ids` for
     more-like-this.
   - **Every job returned costs 1 job ($0.005).** Default `limit` is 10; start at
     `limit: 5` or `10` and only raise it after `hirebase_estimate` says the query is
     tight. Save the full response to a file and present the shortlist to the user with
     the real job fields: `_id`, `job_title`, `company_name`, `location_raw` (may be
     `null`), `location_type`, `salary_range` (usually `null`; an object with `min`,
     `max`, `currency`, `period` when posted), `application_link`, `date_posted`.
5. **Fetch details for the shortlist.** `hirebase_get_job` with `job_id` (the job's `_id`;
   add `return_markdown_description: true` for a clean full description). Each call costs
   1 job ($0.005). Save the result to `out/job-<id>.json` and work from the file.
   Already-known URLs can be resolved with `hirebase_lookup_jobs` (`urls`, billed only
   for jobs found); use `hirebase_insights` for a cohort's salary percentiles, remote %,
   top companies, technologies and skills ($0.01, no jobs allowance).
6. **Check pay (optional).** `hirebase_salary_benchmark` with `job_title` (or
   `public_url`) and optional `geo_locations` / `yoe_range` / `salary_range`. It queues a
   task and polls up to `wait_ms` (default 30 s); if the returned task is not `finished`,
   call `hirebase_task_status` with its `task_id` (the task's `id`). Costs $0.25 (refunded
   if the task fails; the Free plan includes 5 — check `hirebase_usage` and tell the user
   the price before calling). Treat thin samples (low `count` / `grade`) as directional
   and save the report to a file.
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
  Free, with no allowance used: `hirebase_estimate`, `hirebase_usage`,
  `hirebase_task_status`, `hirebase_job_categories`, `hirebase_industries`.
- **Free plan included allowance** (lifetime: 1,000 jobs, 100 companies, 25 insights,
  5 salary benchmarks, 0 resume embeds; plus 20 job estimates per 24h). These are the
  published Free-plan limits, kept in one place in the repository at
  `docs/keys-needed.md`; `hirebase_usage` is the live source of truth for the account's
  remaining `included` / `remaining` per meter — check it before spending.
- **Check allowance and estimate first.** Call `hirebase_usage` and `hirebase_estimate`
  (both free) before any search over a few jobs or raising `limit`.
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

## Truthfulness and privacy rules

- The profile, resume and cover letter may contain **only** facts the user confirmed.
  Missing details stay flagged (`[MISSING: …]`) — ask, never fill them in yourself.
- The CV leaves the machine only through `hirebase_embed_resume` (it saves the resume at
  Hirebase) and only after the user agrees; otherwise keep `profile.md` and `resume.md`
  local.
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
