---
name: jobs
description: Run a job hunt end to end through the jobs_* tools — interview into a verified profile, write and validate a truthful resume, estimate and search live jobs grouped by company, match jobs with Jev, find hiring contacts, and show-then-confirm before sending an application email.
---

# Jobs — the job-hunt workflow

Six `jobs_*` tools compose three plugins through the router: **Hirebase** (live job and
company data, market insights, resume upload, hiring contacts), **Jev / TypeSafe** (the
decision model that scores a resume against jobs) and **Atomic Mail** (the email send).
The plugin stores its own state under `/data`; the `/data` copies are the source of truth
for the tools:

- `/data/profile.json` — the interview profile (`jobs_profile`).
- `/data/resume.md` — the saved resume (`jobs_create_resume`); `/data/resumes/<job_id>.md`
  for tailored copies.
- `/data/applications.jsonl` — every send made by `jobs_send_resume`.

You can also keep working files (`profile.md`, `resume.md`, `out/*.json`) for the user to
inspect, but the tools read and write their `/data` copies. **No model runs inside the
plugin:** you conduct the interview, write the prose, and decide what to call.

## Order of work

1. **Interview the user one question at a time → `jobs_profile`.** Call
   `jobs_profile {"action":"get"}`; it returns `{profile, complete, missing:[{field,
   question}], next_question}`. Ask the user `next_question` (the first missing field) and
   nothing else until it is answered; then call `jobs_profile {"action":"set","patch":
   {...}}` with the answer and repeat. Never invent a fact; if an answer is vague, ask a
   follow-up. The fixed fields are full name, email, phone, location, links, summary,
   experience[], education[], skills[] and preferences{target_titles, locations,
   work_arrangement, seniority, salary_floor, visa}. `set` type-checks known fields and
   returns 400 `invalid_request` on a bad value; `reset` clears the profile.
   - **Old resume:** if the user has a resume file or text, `jobs_profile {"action":
     "ingest", "text": "..."}` (or `file_base64` + `filename` + `mime_type` for PDF/DOCX/
     text, ≤ 5 MB) parses it into profile-shaped suggestions. **Uploads to Hirebase: ask
     first** — the resume text/file leaves the machine to Hirebase. Call `ingest` without
     `consent_upload:true` to get the privacy prompt, show it to the user, then call again
     with `consent_upload:true`. It costs $0.002 (Free plan includes 0 resume embeds and
     needs a pay-as-you-go balance; a 429 `insufficient_balance` or `limit_exceeded` means
     skip it). The tool returns `{parsed, applied:false}`: show the parsed fields to the
     user, fix anything wrong, then call `jobs_profile {"action":"set","apply":true}` (or
     pass a corrected `patch` alongside `apply:true`) to merge the confirmed values.
2. **Check the allowance before spending (free).** Hirebase meters are per account:
   jobs ($0.005 each), companies ($0.01 each), insights ($0.01), salary benchmarks
   ($0.25), resume embeds ($0.002); `hirebase_estimate`, `hirebase_task_status`,
   `hirebase_job_categories` and `hirebase_industries` are free. Free plan included
   allowance (lifetime): **1,000 jobs, 100 companies, 25 insights, 5 salary benchmarks,
   0 resume embeds**, and 5 Hiring Manager free lookups. Read the live remaining allowance
   with the `hirebase_usage` tool if you need exact numbers, and tell the user before
   spending. Never retry a quota 429; lower the limit or tell the user to top up.
3. **Write a truthful resume → `jobs_create_resume`.** Call `{"action":"brief",
   "target_role", "target_company", "job_id"}` first: it returns your profile, the target,
   the required sections and the anti-slop checklist. Write the resume from the profile
   only. Validate with `{"action":"validate","resume":"..."}` until `ok` is true; fix
   every warning instead of ignoring it. Then `{"action":"save","resume":"...",
   "job_id":"..."}` stores `/data/resume.md` (and the tailored copy); `save` refuses
   (is_error) while validation warnings remain. `{"action":"get"}` returns the saved text.
   - Optional: `{"action":"save", ..., "embed":true, "consent_upload":true}` uploads the
     resume to Hirebase for a 768-dim embedding ($0.002, same consent/privacy rule as
     ingest), which `jobs_find_companies {"use_resume":true}` reuses for semantic search.
     Skip it on a quota 429.
   - **Anti-slop rules (enforced by `validate` and the checklist):** truthful only — every
     fact comes from the profile (or the user's answer); gaps are `[MISSING: …]`, never
     invented. Modern single-column reverse-chronological layout; headline = target role;
     a 2–3 line summary that says what the candidate does and the strongest evidence;
     bullets start with a concrete past-tense verb + object + outcome, one line each
     (≤ ~220 chars), quantifying only numbers from the profile; no
     “passionate / results-driven / detail-oriented / dynamic professional / proven track
     record / leverage / spearhead / synergy / rockstar / ninja / wear many hats”, no
     adjectives without evidence, no first-person pronouns, no buzzword keyword salad;
     ATS-safe headings (`Summary`, `Experience`, `Skills`, `Education`) and no tables,
     columns or graphics; dates as `Mon YYYY – Mon YYYY`; one page per ~10 years.
     Validation warnings: `missing_heading`, `banned_phrase`, `first_person`,
     `long_bullet`, `missing_marker`, `missing_dates`, `no_metric`.
4. **Estimate first, then search by company → `jobs_find_companies`.**
   - `{"estimate":true,"filters":{...},"limit":N}` calls the free `hirebase_estimate` and
     returns `{estimate}` (billable job count and USD) without spending. Do this before
     every search over a few jobs (Free accounts: 20 estimates per 24h).
   - Filters: `locations` (structured `{city?, region?, country?}` objects),
     `work_arrangement` (`Remote` / `Hybrid` / `In-Person` — work arrangement, not
     geography), `seniority` (`Entry`/`Junior`/`Mid`/`Senior`/`Executive`), `industry`,
     `job_category`, `salary_min`, `days_ago`. For remote roles give the geography too
     (e.g. `{"work_arrangement":"Remote","locations":[{"country":"Germany"}]}`).
   - A search with `query` or `use_resume:true` uses the semantic `hirebase_neural_search`
     (with the filters as `lexical`); with filters only it uses `hirebase_search_jobs`.
     Every job returned costs 1 Hirebase job ($0.005): keep `limit` at 5–10.
   - Output `{companies:[{name, job_count, open_roles:[{job_id, job_title, company_name,
     location_raw, location_type, salary_range, application_link, date_posted}]}],
     estimate?, costs}` grouped by company. `include_company_profiles:true` additionally
     calls `hirebase_search_companies` ($0.01 per company). Save large output to a file
     and keep only `job_id`s and short summaries in the conversation. Present the
     shortlist with the real fields and the cost; never call a `limit: 25` search without
     an estimate.
5. **Match with Jev → `jobs_match`.** Pass `job_ids` (each fetched with
   `hirebase_get_job`, $0.005 per job) or `jobs` objects from a previous result (no
   refetch), 1–8 jobs per call; the saved `/data/resume.md` is used unless `resume` is
   passed. The tool makes **one** Jev decision call (model default `jev-latest`) with a
   score question per job (0 no fit, 1 weak, 2 partial, 3 strong, 4 excellent) and up to
   4 `noul` must-have questions per job; it returns `{matches:[{job_id, score,
   confidence, legend, probabilities, must_haves:[{requirement, probability}], rank}],
   model, usage, costs}` ranked by score then confidence. **The resume and job text leave
   the machine to TypeSafe (Jev)** — tell the user before the call. Cost is Jev input
   tokens at $0.042/Mtok (typically < $0.001 per batch); the context limit is 64k per
   request, so keep batches small. Use the score and must-haves to pick the top jobs, then
   tailor the resume per job with `jobs_create_resume` (`job_id`).
6. **Find hiring contacts → `jobs_get_contacts` (optional, spendy).** Pass `job_id` (or
   `company` / `company_slug` to resolve an open job first, which costs 1 job); optional
   `roles` filters (`hiring_manager`, `function_leader`, `recruiter`, `hr`, `executive`,
   `other`, or functions `recruiting`, `legal`, …), `limit` 1–10, `wait_ms` ≤ 55s,
   `enrich:true` for work-email reveals. The tool submits a Hirebase Hiring Manager
   `contacts_extraction` task and polls it; if it is still running it returns `{pending:
   true, task_id}` — call again with `{"task_id": "..."}` to resume. Output `{contacts:
   [{name, title, company, linkedin_url?, email?, confidence?, source_urls?}], pending,
   costs}`. **Costs (settled when the task finishes):** Free accounts get **5 free
   lookups**; paid: included Hiring Manager runs, then **$0.30** per run that finds at
   least one contact; `enrich` pays **$0.05** per work email found (and $0.40 per phone);
   a run that finds no one or fails costs nothing. Tell the user before calling and check
   the live usage (`hiring_manager_free_lookups`).
7. **Send the application — show, then confirm → `jobs_send_resume`.** Build the
   application email (short truthful note, tailored resume attached via
   `attachment: {"resume": true, "format": "markdown"|"text"}` or an explicit
   `{filename, content_type?, data_base64}`, ≤ 1 MB, ≤ 50 recipients). The tool **never
   sends without `confirm:true`:**
   - First call without `confirm` (or `confirm:false`): nothing is sent; you get
     `is_error:true` with the exact `preview` `{to, subject, body, attachment{filename,
     bytes}, resume_hash, job_id?}` and the text “show this to the user and call again
     with confirm:true”. **Show the whole preview to the user and get explicit
     confirmation** — recipients, subject, body, attachment. Fix anything they want and
     call again.
   - Then call again with `confirm:true`. The tool checks `/data/applications.jsonl` for
     the same `(job_id|company, to, resume_hash)` sent within 24 hours; a duplicate
     returns `is_error:true` with the previous send unless you pass `resend:true`.
     Otherwise it sends through **Atomic Mail** (the email content and attachment leave
     the machine to Atomic Mail; free inbox quota 100 messages/day, 50 recipients/
     message, 1 MB attachment, 100 MB storage), appends the send to `/data/applications.
     jsonl`, and returns `{sent:true, to, subject, message_id?, result}`.
   - Report exactly what was sent and the returned `message_id`; never claim an
     application was submitted unless `sent` is true.

## Data that leaves the machine

- **Hirebase:** `jobs_profile` ingest and `jobs_create_resume` embed upload the resume
  text/file (only with `consent_upload:true`); searches, job details, company lookups,
  contacts tasks and insights send queries and job/company identifiers to Hirebase's API
  (`api.hirebase.org`).
- **TypeSafe (Jev):** `jobs_match` sends the resume and the selected job text
  (description, requirements) to `api.typesafe.ai`.
- **Atomic Mail:** `jobs_send_resume` sends the exact previewed email and attachment
  through the configured inbox.
- The plugin's own `/data` (`profile.json`, `resume.md`, `applications.jsonl`) stays on
  this machine. Ask before `ingest`, `embed`, `jobs_match` and any send.

## Errors

Dependency errors arrive as `provider-error {status, code, message}` (for example 400
`invalid_request` for a bad argument, 429 with `insufficient_balance` / `limit_exceeded`
for a Hirebase quota, `missing_setting` when a dependency key is not configured). Tool
results with `is_error:true` carry a JSON body (consent prompt, confirmation preview,
duplicate send, failed task) — read it, fix the input, and never retry a quota 429
blindly or print API keys.
