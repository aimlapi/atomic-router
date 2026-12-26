# Provider: jobs combo, `jobs` skill, and job-hunt tools

> Scope: the jobs combo plugin, the `jobs` skill, and job-hunt tools built over Hirebase, Atomic Mail, and Jev.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D139. Hirebase `usage` tool, self-describing estimate and `jobs` skill accuracy

*2026-12-24*

**Decision.** The Hirebase provider (`crates/provider-hirebase`) gains its fifteenth tool,
`hirebase_usage` (`GET /v2/billing/usage/summary`, free, `measures.usd = 0`), returning the
account's per-meter `used` / `included` / `remaining` (jobs, companies, insights, salary
benchmarks, resume embeds), billing source, plan keys and period; verified live against the
API and OpenAPI 2.0.0 (`UsageSummaryOut`). `hirebase_estimate` now returns a
self-describing object keeping upstream `cost` plus `would_bill` (jobs, not dollars),
`usd` (`would_bill × $0.005`), `limit` (sent value or 10), `matching_jobs` (total when
known — `limit: 0` or `cost < limit` — else `null`) and `note`; its description says what
it returns and the 20-estimates/24h Free limit.

The bundled `jobs` skill is corrected to the live payload: `_id`, `job_title`,
`company_name`, `location_raw`, `location_type`, `salary_range` (usually null), `_id` and
`application_link`; `location_types` is work arrangement and `geo_locations.country` is
geography (Berlin remote example: `{"location_types":["Remote"],"geo_locations":
[{"country":"Germany"}]}`); `hirebase_estimate` / `hirebase_usage` semantics; one Free-plan
source of truth in `docs/keys-needed.md` (lifetime 1,000 jobs / 100 companies / 25 insights
/ 5 salary benchmarks / 0 resume embeds; 20 estimates per 24h) referenced by the skill and
used in tool descriptions; explicit privacy/consent note before `hirebase_embed_resume`
saves the CV at Hirebase; save-large-output-to-disk guidance. A provider unit test checks
every backticked `hirebase_*` tool and every backticked snake_case field in `SKILL.md`
against the descriptor's entry names and input/output schema keys.

**Why.** Issue #14: the skill named fields that do not exist, returned US jobs for a naive
remote search, left `{"cost":242}` unexplained, had conflicting Free numbers and no
remaining-allowance tool, and lacked privacy/save-to-disk guidance. The usage endpoint is
free and returns exact allowances, so an agent can check before spending.

**Cost.** `hirebase_estimate` wraps the upstream body instead of passing it through (the raw
`cost` is kept; future upstream fields beyond `cost` are not forwarded); `hirebase_usage`
adds one more manifest entry and tool description to the merged catalog; the Free-plan
table in `docs/keys-needed.md` is a snapshot verified 2026-12-24 and `hirebase_usage` is the
live truth if Hirebase changes plans.

**Refs.** Issue #14; `crates/provider-hirebase/src/{lib,tools}.rs`;
`crates/provider-hirebase/SKILL.md`; `docs/keys-needed.md`; `docs/vision.md`;
`docs/architecture.md`; `spec/glossary.md`; `spec/L4-tech.md`;
`spec/implementation-plan.md`; `README.md`.

---

### D151. `provider-jobs`: the job-hunt combo plugin and its `jobs` skill

*2026-12-24*

**Decision.** New guest crate `crates/provider-jobs` (asset `atomic_router_provider_jobs.wasm`,
package `atomic-router-provider-jobs`, contract 0.2.0) is a **combo plugin**: it owns no
provider connection, declares no settings and no hosts, and composes three dependencies
through `call-plugin` (D148):

```toml
dependencies = [
  "github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm",
  "github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm",
  "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm",
]
```

Key-form ids in the same repository resolve to the dependent's own tag (D148), so all
three install with the combo at any release. No extra API keys: keys stay in the
dependency plugins' settings. `catalog_ttl_s = 0` (own tools are static), skills: `jobs`.
The 6 tools (all `kind = tool`, local names `jobs_*`, price `{"calls": 0.0}`; every call
reports `measures.calls = 1`; dependency costs are recorded on the same request as nested
attempts, D148):

1. **`jobs_profile`** — the interview state. Input `{action?: "get"|"set"|"reset"|"ingest"
   (default "get"), patch?: object, text?: string, file_base64?: string, filename?: string,
   mime_type?: string, consent_upload?: boolean, apply?: boolean}`. Output text JSON
   `{profile, complete, missing: [{field, question}], next_question}`. `get` returns the
   persisted `/data/profile.json` (empty skeleton when none) plus what is missing from the
   fixed field list (full name, email, phone, location, links, summary, experience[],
   education[], skills[], preferences{target_titles, locations, work_arrangement,
   seniority, salary_floor, visa}) and one templated `next_question` (the first missing
   field). `set` shallow-merges `patch` (known fields only, type-checked; 400
   `invalid_request` on a bad value), stores atomically, returns the same view. `reset`
   clears. `ingest` accepts an old resume as `text` or as `file_base64` + `filename` +
   `mime_type` (PDF/DOCX/text, ≤ 5 MB) and requires `consent_upload: true` (else
   `is_error: true` with the privacy prompt: the file is uploaded to Hirebase); it calls
   the dependency's `hirebase_embed_resume` (`{"text":…}` or `{file_base64, filename,
   mime_type}`, $0.002 on a paid plan, Free plan needs balance), returns
   `{parsed, applied:false}` (the parsed resume's fields as suggestions); the agent asks
   the user, then calls `set` with `apply:true` (or a patch) to merge them. No LLM runs in
   the plugin: the skill conducts the interview and the plugin stores the state.
2. **`jobs_create_resume`** — `{action: "brief"|"validate"|"save"|"get", resume?: string,
   format?: "markdown"|"text" (default markdown), job_id?: string, target_role?: string,
   target_company?: string}`. `brief` returns the profile, target, required sections and
   the anti-slop checklist (the skill writes the prose; the plugin is deterministic).
   `validate` checks `resume`: required headings (name/contact, summary, experience,
   skills, education), banned clichés (list below), first-person pronouns, bullets over
   ~220 chars, unresolved `[MISSING: …]` markers, dates present, at least one quantified
   achievement — returns `{ok, warnings:[{code, message}]}` and persists nothing. `save`
   validates then stores `/data/resume.md` (and `/data/resumes/<job_id>.md` when `job_id`
   is given) atomically; `get` returns the saved text. Optionally `embed: true` (with
   `consent_upload: true`) calls `hirebase_embed_resume` for semantic search (same
   consent/privacy rule as `ingest`).
3. **`jobs_find_companies`** — `{query?: string, use_resume?: boolean, filters?: {locations?,
   work_arrangement?: "Remote"|"Hybrid"|"In-Person", seniority?, industry?, job_category?,
   salary_min?, days_ago?}, limit?: 1..25 (default 10), estimate?: boolean,
   include_company_profiles?: boolean}`. `estimate: true` → `hirebase_estimate` with the
   same filters (free; returns billable job count + USD without spending). Otherwise
   `hirebase_neural_search` with `query` or the profile summary / saved resume summary
   (resume-based) plus structured `lexical` filters, or `hirebase_search_jobs` when only
   filters are given; optionally `hirebase_search_companies` for company profiles. Output
   `{companies: [{name, job_count, open_roles: [{job_id, job_title, company_name,
   location_raw, location_type, salary_range, application_link, date_posted}]}],
   estimate?, costs}` grouped by company. Every job returned costs 1 job ($0.005, Hirebase
   Free plan 1,000 lifetime).
4. **`jobs_get_contacts`** — `{company?: string, company_slug?: string, job_id?: string,
   roles?: [string], limit?: 1..10, task_id?: string, wait_ms?: 0..55000,
   enrich?: boolean}`. Calls `hirebase_insights` with `task_type: "contacts_extraction"`
   (plus `company_name`/`job_id`/filters as available; the insights endpoint dispatches
   the task type — verified against the live API in the implementation acceptance check)
   and polls `hirebase_task_status` with backoff inside `wait_ms`; if the task is not
   terminal it returns `{pending: true, task_id}` and a later call with `task_id` resumes
   polling. When finished returns `{contacts: [{name, title, company, linkedin_url?,
   email?, confidence?, source_urls?}], pending: false, costs}`; `enrich: true` runs the
   `enrich_contact` task for the top contacts (one task per contact, polled the same way).
   Task polling is free; the extraction charges one insights call ($0.01) — the output
   carries `costs`.
5. **`jobs_match`** — `{job_ids?: [string], jobs?: [object], resume?: string,
   model?: string (default "jev-latest"), include_must_haves?: boolean (default true)}`.
   Loads `/data/resume.md` when `resume` is omitted; fetches job details with
   `hirebase_get_job` for ids (1 job each when billed) or takes job objects from a previous
   result (avoids refetching). Builds **one** jev decision request (D150) via `call-plugin`
   (`surface = decision`, `model`, envelope `atomic-router.decision.request/v1`): state
   `{resume, jobs: [{id, title, company, description, requirements}]}` (≤ 8 jobs per call,
   context 64k/request) and per job a `score` question `fit_<job_id>` (rubric 0 no fit, 1
   weak, 2 partial, 3 strong, 4 excellent) plus, when `include_must_haves`, up to 4 `noul`
   questions `must_<job_id>_<n>` ("Does the resume satisfy this requirement: <text>?").
   Output `{matches: [{job_id, score, confidence, legend, probabilities, must_haves:
   [{requirement, probability}], rank}], model, usage, costs}` ranked by score then
   confidence. The resume and job text leave the machine to TypeSafe (Jev) — the skill
   says so before calling; cost is jev input tokens at $0.042/Mtok (typically < $0.001 per
   batch).
6. **`jobs_send_resume`** — `{to: string|[string], subject: string, body: string,
   attachment?: {filename, content_type?, data_base64} | {resume: true, format?:
   "markdown"|"text"}, confirm?: boolean, job_id?: string, company?: string, resend?:
   boolean, reply_to?: string}`. **Confirmation contract:** when `confirm` is not `true`
   the tool sends nothing and returns `is_error: true` with a preview
   `{to, cc?, subject, body, attachment: {filename, bytes}, resume_hash, job_id?}` and the
   text "show this to the user and call again with confirm:true". With `confirm: true` it
   checks `/data/applications.jsonl` for the same `(job_id|company, to, resume_hash)`
   within 24 h — a duplicate without `resend: true` returns `is_error: true` with the
   previous send; otherwise it calls the dependency's `mail_send_email` (`{to, subject,
   body, cc?, bcc?, reply_to?, attachments: [{filename, content_type, data_base64}]}` —
   the Atomic Mail tool schema, 1 MB attachment, ≤ 50 recipients), appends the send to
   `/data/applications.jsonl` (`{job_id?, company?, to, subject, resume_hash, filename,
   sent_at, result}`), and returns `{sent: true, to, subject, message_id?, result}`.

- **Bundled `jobs` skill.** Replaces the workflow half of the Hirebase `jobs` skill (D130):
  the hirebase plugin's bundled skill is renamed `hirebase` and trimmed to its 15 tools,
  meters and costs; the combo ships `jobs` — interview one question at a time into
  `jobs_profile`, anti-slop resume writing, resume validation loop, estimate-then-search,
  match with Jev, contacts, and **show-then-confirm** before `jobs_send_resume`; it states
  what data leaves the machine at each step (Hirebase upload for `ingest`/`embed`, Jev for
  `jobs_match`, Atomic Mail for the send) and the current costs/allowances (Hirebase Free:
  1,000 jobs / 100 companies / 25 insights / 5 salary benchmarks / 0 resume embeds; jev
  $0.042/Mtok input; Atomic Mail free inbox limits). It can write working files
  (`profile.md`, `resume.md`, `out/*.json`) like the old skill, but the plugin's `/data`
  copies are the source of truth for the tools.
- **Anti-slop resume rules (in the skill and echoed by `jobs_create_resume` `brief`/
  `validate`).** Truthful only — every fact comes from the profile (or the user's answer);
  gaps are `[MISSING: …]`, never invented. Modern single-column reverse-chronological
  layout; headline = target role; a 2–3 line summary that says what the candidate does and
  the strongest evidence; bullets start with a concrete past-tense verb + object + outcome,
  one line each (≤ ~220 chars), quantify only numbers from the profile; no
  “passionate / results-driven / detail-oriented / dynamic professional / proven track
  record / leverage / spearhead / synergy / rockstar / ninja / wear many hats”, no
  adjectives without evidence, no first-person pronouns, no buzzword keyword salad; ATS-safe
  headings and no tables/columns/graphics; dates as `Mon YYYY – Mon YYYY`; one page per
  ~10 years.
- **Safety.** Nothing is sent without `confirm: true`; the preview is the exact payload;
  duplicate sends within 24 h need `resend: true`; `ingest`/`embed` upload to Hirebase only
  with `consent_upload: true`; every external call is a declared dependency call, so keys
  and allowlists stay in the dependencies. The plugin's own `/data` is local.

**Why.** The job hunt is a workflow across three independent providers; putting it in a
combo plugin keeps Hirebase, Atomic Mail and Jev standalone and reusable, and lets the
workflow change without touching them. The deterministic tools + skill split matches how
MCP works: the agent conducts the conversation and writes prose; the plugin persists,
validates, composes and attributes cost.

**Cost.** Six tools, one more plugin to build/ship and one skill rename (Hirebase
`jobs` → `hirebase`, breaking that skill name; the short URI `skill://jobs/SKILL.md` now
uniquely names the combo skill); a `hirebase_insights` contacts task type that must be
verified live; a workflow that can spend Hirebase allowance and sends email (confirmation
and duplicates rules); jev data exposure is documented in the skill.

**Refs.** D130, D139, D148, D149, D150, D147; `crates/provider-jobs/*`;
`crates/provider-hirebase/SKILL.md`; `skills/jobs/SKILL.md`; `spec/data-shapes.md` §9;
`spec/security.md`; `docs/keys-needed.md`.

**Tests.** Unit: profile merge/validate/missing/next_question; resume anti-slop checks
(banned phrase, first person, long bullet, MISSING, no metric); find_companies grouping and
filter mapping to hirebase args; contacts polling and `pending`/`task_id` resume;
match request envelope (score + noul per job, ranking); send preview without `confirm`,
send with `confirm` via a stub dependency, duplicate detection and `resend`; atomic
`/data` writes. Integration: install `jobs` against loopback GitHub stub pulls the three
dependencies, call `jobs_profile {}` (conformance first-entry call passes), nested
attempts recorded on the same request. Live smoke (dev-vault keys, low cost):
`jobs_profile get`, `jobs_find_companies estimate:true` (free), optionally one
`hirebase_embed_resume` ($0.002) or one jev `jobs_match` call (< $0.001), and one
Atomic Mail self-send through `jobs_send_resume` with `confirm:true` (free).

---

### D171. `provider-jobs` implementation: six workflow tools, `/data` state, confirmation, duplicate guard and dependency attribution (Stream 6 of D151)

*2026-12-24*

**Decision.** `crates/provider-jobs` implements the D151 combo plugin as a contract-0.2.0
guest with no settings, no hosts, `catalog_ttl_s = 0`, static catalog, and the three D151
dependencies (`hirebase`, `atomic-mail`, `jev` key-form GitHub ids). The bundled `jobs`
skill lives at `skills/jobs/SKILL.md` (matching `skills/atomic-mail/SKILL.md`);
`spec/implementation-plan.md`'s manifest line is corrected to that path. All six tools are
`kind = tool` with price `{"calls": 0.0}`, use `atomic-router.opaque.request/v1` /
`.response/v1` with `usage.measures.calls = 1`, and every external action is a declared
`call-plugin` call:
- `jobs_profile`: `/data/profile.json` skeleton + fixed 15-field missing list (10 top
  fields, `preferences` as 5 subfields) with templated `next_question`; `set` validates
  known fields/types (400 `invalid_request`) and shallow-merges top-level fields (one
  extra level for `preferences`); `ingest` requires `consent_upload:true` (else opaque
  `is_error:true` privacy prompt), validates PDF/DOCX/text mime and the 5 MB decoded
  limit, calls `hirebase_embed_resume`, maps the parsed resume to profile-shaped
  suggestions in `/data/profile_suggestions.json`, returns `{parsed, applied:false}`;
  `set` with `apply:true` merges those suggestions (plus an optional corrective `patch`)
  and clears them; `reset` removes profile/suggestions.
- `jobs_create_resume`: deterministic `brief` (profile, target, 5 required sections,
  anti-slop rules/banned phrases); `validate` emits `missing_heading` (name/contact,
  summary, experience, skills, education), `banned_phrase`, `first_person`,
  `long_bullet` (>220 chars), `missing_marker`, `missing_dates`, `no_metric`; `save`
  refuses while warnings remain (`is_error:true`, nothing written), otherwise writes
  `/data/resume.md` and `/data/resumes/<job_id>.md` atomically (safe `[A-Za-z0-9._-]`
  `job_id`); `embed:true` needs `consent_upload:true`, calls `hirebase_embed_resume`,
  writes `/data/resume_embedding.json`; `get` returns the saved text.
- `jobs_find_companies`: maps `filters` to Hirebase arguments (`locations` →
  `geo_locations`, `work_arrangement` → `location_types`, `seniority` → `experience`
  canonical Entry/Junior/Mid/Senior/Executive, `industry`, `job_category`, `salary_min` →
  `salary.min`, `days_ago`); `estimate:true` calls free `hirebase_estimate`; otherwise
  `hirebase_neural_search` with `query`, the saved resume embedding (`vectors`) or
  resume/profile summary (`query`), or `hirebase_search_jobs` for filters only; groups
  `open_roles` by company sorted by `job_count` desc then name; optional
  `include_company_profiles` calls `hirebase_search_companies` (limit 1) per company.
- `jobs_get_contacts`: resolves `company`/`company_slug` to one open job with
  `hirebase_search_jobs` (limit 1, $0.005) when `job_id` is absent; maps `roles` to
  `relationships` or `functions`; submits `hirebase_contacts` and polls
  `hirebase_task_status` with 1 s → 3 s backoff inside `wait_ms` (0–55 s, default 30 s);
  returns `{pending:true, task_id}` when not terminal and resumes with `task_id`;
  `enrich:true` submits one `hirebase_contacts` `linkedin_url` reveal per top contact
  that has a `linkedin_url` and persists pending reveal groups in
  `/data/contacts_tasks.json` so a later `task_id` call merges the reveals. Failed tasks
  return `is_error:true` with `{error_code, error, retryable}`; costs stay 0 at submit
  (settled by Hirebase when the task finishes) and the `costs.note` states the pricing.
- `jobs_match`: loads `/data/resume.md` or `resume`; takes `jobs` objects and/or fetches
  `job_ids` with `hirebase_get_job`; dedupes, caps at 8 jobs; builds one
  `atomic-router.decision.request/v1` with state `{resume, jobs:[{id,title,company,
  description,requirements}]}` (requirements from `requirements`, `requirements_summary`
  or up to 4 `skills`), one `score` question `fit_<job_id>` with criteria `no fit`…
  `excellent` and up to 4 `noul` `must_<job_id>_<n>` questions with true/false criteria;
  ranks by score desc then confidence desc then input order.
- `jobs_send_resume`: builds the exact preview (recipient validation, ≤ 50 recipients,
  1 MB attachment, resume attachment from `/data/resume.md` or explicit base64, SHA-256
  `resume_hash`); without `confirm:true` returns `is_error:true` with the preview and
  "show this to the user and call again with confirm:true" and sends nothing; with
  `confirm:true` checks `/data/applications.jsonl` for the same
  `(job_id|company, to, resume_hash)` within 24 h (`resend:true` bypasses), calls
  `mail_send_email`, appends `{job_id?, company?, to, subject, resume_hash, filename,
  sent_at, result}` atomically, and returns `{sent, to, subject, message_id?, result}`.

Costs are reported as `{total_usd, items:[{plugin, entry, usd}]}` (Jev estimated from
input tokens at $0.042/Mtok, rounded to 9 decimals; Hirebase from `measures.usd`; Atomic
Mail 0) and the router records the real nested attempts on the same request.

**Why.** The design's deterministic-tools / agent-writes-prose split needs the plugin to
own state, validation, composition and attribution; a generic `Deps` trait over
`call-plugin`/clock/sleep keeps every handler unit-testable without a wasm host (25 tests
with a stub dependency).

**Refs.** D148, D149, D150, D151; `crates/provider-jobs/*`; `skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib` (25 tests: profile
merge/validate/missing/next_question/ingest/apply, resume anti-slop checks, find_companies
filter mapping/grouping/costs, contacts polling/pending/resume/enrich/failure, match
envelope/ranking, send preview/confirm/duplicate/resend, atomic `/data` writes,
descriptor/skill).

---

### D173. `provider-jobs` live smoke record (Stream 6 of D151)

*2026-12-24*

**Result.** Live smoke on a temporary router instance (fresh temp managed dir/database,
ephemeral loopback ports, `plugins.default = []`, `catalog_check_interval_s = 0`,
`ATOMIC_ROUTER_GITHUB_BASE_URL` pointing at a loopback GitHub stub that redirects
`/aimlapi/atomic-router/releases/latest` to `v0.1.0` and serves the locally built wasms).
Installing `atomic_router_provider_jobs.wasm` as a local wasm resolved its three key-form
GitHub dependencies transitively as `github:aimlapi/atomic-router:v0.1.0:*` (all
`active`, `missing_dependencies = []`). Keys were set per dependency plugin and
`atomic-mail`/`jev` refreshed (mail 14 entries, jev includes `jev-latest`):

- `jobs_profile {"action":"get"}` → `is_error:false`, empty skeleton, 15 missing fields,
  `next_question` "What is your full name?" (free).
- `jobs_find_companies {"estimate":true,"filters":{"work_arrangement":"Remote",
  "locations":[{"country":"Germany"}]},"limit":5}` → `estimate = {would_bill:5,
  usd:0.025, matching_jobs:null}`, `costs.total_usd = 0.0` (free `hirebase_estimate`).
- `jobs_create_resume {"action":"save", ...}` → valid synthetic resume saved to
  `/data/resume.md` + `/data/resumes/smoke-job.md` (free).
- `jobs_send_resume` without `confirm` → `is_error:true` preview `{to:
  "test-agent@atomicmail.ai", subject:"atomic-router provider-jobs smoke test",
  attachment:{filename:"resume.md",bytes:333}, resume_hash:d16c6d5c…}`; with
  `confirm:true` → `{"status":"sent","message_id":"M3a9f81ec6a76842b7f1df2f0","to":
  ["test-agent@atomicmail.ai"]}`, `costs.total_usd = 0.0` (1 Atomic Mail message, free);
  a second identical call returned `is_error:true` `duplicate:true` with the previous
  send and sent nothing.
- `jobs_match` (one job object `smoke-job` + resume, model `jev-latest`) → one Jev
  decision call: `fit_smoke-job` score 1.84 (confidence 0.82), `must_smoke-job_1` Rust
  0.64, `must_smoke-job_2` Distributed systems 0.08; usage 615 input / 62 output tokens;
  record `cost_usd = 0.00002583` (< $0.001).
- `jobs_find_companies {"query":"rust backend engineer","limit":1}` → 1 job
  (`6b291b8a382dd767c3aef3c9`, Crossing Hurdles, Backend Developer), `cost_usd = 0.005`.
- `jobs_get_contacts {"job_id":"6b291b8a382dd767c3aef3c9","wait_ms":50000}` →
  `hirebase_contacts` task `610ada9d-24b5-4727-bed0-388014266601` (contacts_extraction)
  finished with 3 contacts (Founder/hiring_manager, two recruiters; LinkedIn URLs,
  relationship, function, reason); cached re-submit returned in 2.9 s; 1 of the 5 Free
  Hiring Manager lookups used (`free_lookups_left = 4`), `cost_usd = 0.0` (the D151
  `$0.01` insights charge did not apply; see D172). Nested attempts were recorded on the
  same request (e.g. `jobs_get_contacts` attempt 0 + `hirebase_contacts`/`hirebase_task_status`
  attempts 1..n).
- Live spend: Hirebase 1 job **$0.005** (jobs meter 26→27/1,000), Jev 615 input tokens
  **$0.00002583**, Atomic Mail self-send **$0.00** (1 of 100/day), Hiring Manager
  **$0.00** (1 of 5 free lookups); total **$0.00502583**. A first pass with unrefreshed
  `atomic-mail`/`jev` produced `unknown_entry` and `unknown_model` errors and no charge.

**Refs.** D148, D151, D171, D172; `crates/provider-jobs/*`;
`crates/provider-hirebase/*`; `skills/jobs/SKILL.md`.

**Tests.** Conformance on the jobs wasm with the three `--dep` local wasm mappings:
`golden_fixtures`, `describe` (1054 ms), `contract`, `descriptor`, `sync`, `install`,
`opaque_tool_call: entry=jobs_profile` (7 ms), `error_return`, `dependencies` (3 resolved),
`call_plugin`, `budgets` all pass.

---

### D206. `jobs_match` scores the same job text from objects or `job_ids`; estimate `limit: 0` returns the total match count

*2026-12-25*

**Decision.** `jobs_find_companies` `open_role` objects now carry compact job text:
`description` (the upstream `description`, falling back to `description_markdown` then
`description_raw`, truncated to the same 6,000 chars `jobs_match` uses) and
`requirements` (the same `requirements` / `requirements_summary` / up to 4 `skills`
extraction `jobs_match` uses). `jobs_match` uses a `jobs` object as-is when it has both a
non-empty description and a requirements-bearing field; an object lacking job text is
refetched with `hirebase_get_job` (`return_markdown_description: true`, $0.005 per job)
and the refetch is listed in `costs` (total + note) and `refetched_job_ids`. An object
with neither job text nor a job id is a 400 `invalid_request`. `normalized_job` prefers
`description` over `description_markdown`/`description_raw` so a search role object and a
`hirebase_get_job` record of the same job produce identical decision `state.jobs`,
questions and scores. `jobs_find_companies` allows `limit: 0` only when `estimate:true`
(`limit` 1–25 otherwise): `jobs_find_companies` passes `limit: 0` to the free
`hirebase_estimate` and returns the total in `total_matches` (also in
`estimate.matching_jobs`); with `limit` 1–25 `total_matches` is the estimate's
`matching_jobs` when Hirebase knows it and `null` when capped at the limit. Tool
descriptions and `skills/jobs/SKILL.md` document the positions and costs.

**Why.** The tryout passed a search-result role object to `jobs_match` and got a
materially different (flattering) score and no must-haves because the role object had no
description; `limit: 0` was rejected by `jobs_find_companies` although the note and
Hirebase skill promised it for the total match count.

**Refs.** D151, D171; `crates/provider-jobs/src/tools.rs`; `skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib`: the same job fixture scored
through `jobs_find_companies` role objects and through `job_ids` yields identical decision
state, questions, scores and must-haves; a text-less object refetches with cost/note and
`refetched_job_ids`; text-less/no-id errors; estimate `limit: 0` returns `total_matches`
and non-estimate zero is rejected.

---

### D207. Jobs profile validation, optional links, Free-plan ingest fallback, send-resume safety, private `/data` files

*2026-12-25*

**Decision.** Four tightenings in `crates/provider-jobs`:

- **Profile validation.** `jobs_profile set` validates `preferences.seniority`
  (`Entry`/`Junior`/`Mid`/`Senior`/`Executive`), `preferences.work_arrangement`
  (`Remote`/`Hybrid`/`In-Person`) and `preferences.salary_floor` (finite number >= 0,
  never a string); bad values are 400 `invalid_request`. Enum input is
  case-insensitive and stored canonicalized. `links` is optional: `[]`, `null`, `""` or
  `"none"` are accepted, normalized to `[]`, and `links` is removed from the fixed
  missing list (14 required fields; `next_question` no longer asks for links).
- **Resume ingest on a Free plan.** `jobs_profile ingest` keeps the consent gate and
  still calls `hirebase_embed_resume` first. On a dependency error (including 429
  `limit_exceeded` / `insufficient_balance` for 0 included embeds) a **text** resume is
  parsed locally into profile-shaped suggestions (name, email, phone, links, summary,
  skills; `profile::suggestions_from_text`), saved as suggestions and returned as a
  normal result `{parsed, applied:false, parsed_locally:true, uploaded:false, note,
  embed_error, costs}`; a **file** resume returns an `is_error:true` `embed_failed` result
  with the plan/meter explanation (`m_resume_embeds`, Free plan includes 0 resume embeds),
  the full top-up URL `https://api.hirebase.org/v2/billing/portal` and the
  `jobs_profile set` alternative. `jobs_create_resume save embed:true` still saves the
  resume and returns `{saved:true, embedded:false, embed_error, note}` instead of
  propagating the quota error.
- **`jobs_send_resume` safety.** Recipients (`to` entries and `reply_to`) are validated
  as `local@domain.tld` before the preview (400 `invalid_request`; `test-agent@atomicmail`
  is rejected). The preview is a normal result (`is_error:false`):
  `{sent:false, needs_confirmation:true, preview:{...}, warnings:[], message}`; a preview
  without an attachment has `preview.attachment:null` and a `no attachment` warning. The
  duplicate guard (is_error:true, `resend:true` bypass) and the `confirm:true` send are
  unchanged.
- **Private PII files.** New `fsutil` writes every jobs-crate `/data` file
  (`profile.json`, `profile_suggestions.json`, `resume.md`, `resumes/<job_id>.md`,
  `resume_embedding.json`, `applications.jsonl`, `contacts_tasks.json`) atomically with
  mode 0600 inside directories narrowed to 0700 on unix; on wasm32-wasip2 (`cfg(unix)` is
  false) the host process umask (`0o077`, Fix E) governs created files.

**Why.** The job-seeker tryout stored `seniority:"Entry-level"` and
`salary_floor:"sixty five thousand"` verbatim, could never mark a profile complete without
inventing a link, dead-ended on the Free plan's 0 resume embeds with a generic
`limit_exceeded`, saw a normal preview rendered as an error and could send to a malformed
address or with no attachment, and left world-readable PII files behind.

**Refs.** D151, D171; `crates/provider-jobs/src/{fsutil,profile,tools}.rs`;
`skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib`: profile enum/salary
validation and canonicalization, links none/empty completion (14 missing fields), local
text parser, ingest quota fallback (text ok + file error + actionable strings), resume
save embed quota, email/reply_to validation, no-attachment preview warning, non-error
preview, and 0600 files inside 0700 dirs on unix.

---

### D229. `jobs_send_resume` confirmation is bound to its preview hash

*2026-12-25*

**Decision.** The preview call computes `preview_hash = sha256(canonical{to, subject,
body, resume_hash, attachment{filename,bytes}, job_id, company})`, returns it, and stores
it with `created_at` in `/data/.pending-send.json` (0600). `confirm:true` requires a
`preview_hash` argument equal to the hash of the current arguments and to the stored
preview; it must be ≤ 30 minutes old. A bare `confirm:true`, changed content or a stale
preview is `invalid_request` with a clear message. The `jobs` skill documents the
`preview_hash` requirement. S-02.

**Why.** `confirm:true` alone sent without any preview and could confirm content different
from what the user saw.

**Cost.** One extra argument on confirm and a small `/data` file; callers must pass the
returned `preview_hash`. The direct `atomic-mail` catalog tools remain skill-advisory.

**Refs.** `crates/provider-jobs/src/tools.rs`; `skills/jobs/SKILL.md` (one-line note);
`spec/security.md`.

**Tests.** `provider-jobs` unit tests: preview→confirm flow, bare confirm, content
mismatch, stale (>30 min), duplicate/resend, permissions.
