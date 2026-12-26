# Provider: Hirebase (and the superseded Jobs API plugin)

> Scope: the Hirebase provider plugin — tools, resume embeddings, and the superseded Jobs API plugin.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D128. Jobs API plugin (`crates/provider-jobs`)

*2026-12-24*

**Decision.** Add a fifth guest wasm provider module, package
`atomic-router-provider-jobs` (workspace member 21, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_jobs.wasm`):
**our own Jobs API** — a whole job-hunt workflow as one plugin, not a provider connector.
It is not Treg (no Treg token exists): job data comes from Monid, the LLM steps from
OpenRouter, and the flow is taught by a bundled `jobs` skill. Plugin descriptor/skill
naming is `jobs` throughout (entries `jobs_*`; skill owner = plugin slug, served at
`skill://<owner>/jobs/SKILL.md`, D65/D127).

- **Surfaces**: seven opaque `tool` entries only (kind `tool`, `surface = tool` through the
  existing opaque envelope); no models. `describe()` is static (D119); no upstream call at
  describe/install/request-setup time. Every tool has a real `input_schema` **and**
  `output_schema` (JSON objects), `additionalProperties: true`, tags `["jobs", …, "tools"]`,
  and the aimlapi/monid price rules `[{"measure":"calls","rate":0,"per":1},
  {"measure":"usd","rate":1,"per":1}]` (`sort_price` 0; real spend is `measures.usd`).

| entry | upstream | arguments → result |
| --- | --- | --- |
| `jobs_interview` | 1 OpenRouter chat call | `{answers?: string\|object, profile?: object, focus?}` → `{done, next_questions[], profile_update, profile, model, cost_usd}`. One incremental interview step: 2–4 next questions, a partial `profile_update`, and the merged `profile` (deep merge: objects recurse, non-empty arrays replace, empty arrays/null do not wipe). `next_questions` may be an array or string; when it is absent or empty, a singular `next_question` is accepted; `done` is true only when no questions remain (or the model says so). Never invents facts. |
| `jobs_resume` | 1 OpenRouter chat call | `{profile (required), job?, instructions?}` → `{markdown, missing[], tailored, job\|null, model, cost_usd}`. Truthful markdown resume; tailors to `job`; `[MISSING: …]` + `missing[]` flag absent profile data. JSON `{markdown, missing}` with raw/fenced-markdown fallback and truncated-JSON string salvage. |
| `jobs_search` | Monid `POST /v1/run` `litescrape /indeed/search` (default) or `litescrape /linkedin/jobs` | `{title?, keywords?, location?, remote?, limit? (1–50, default 10), source?: "indeed"\|"linkedin", country?}` → `{source, query, location, remote, jobs[{id,title,company,location,remote,url,apply_url?,source,posted_at?,salary?,description?(truncated at 400 chars + …)}], count, has_more, run_id, cost_usd}`. `title`/`keywords` joined into `q`; Indeed maps `limit`, `workplace: "remote"` when `remote`, two-letter `country`; LinkedIn maps `page: 1`, `remote: "remote"`, no limit (10/page). Pending after the poll budget → `{pending:true, status, run_id, jobs:[]}`. |
| `jobs_match` | 1 OpenRouter chat call | `{resume?\|profile?, jobs[] (1–30), limit? (1–30, default 10)}` → `{matches[{id,title,company,score(0–100 int),reason,job}], count, total_jobs, model, cost_usd}`. Each job gets a unique key (its `id`/`job_id`, else `job-<i>`), the LLM returns `{matches:[{key,score,reason}]}`, scores are clamped/rounded and sorted descending (ties keep input order), top `limit` returned with the original job. |
| `jobs_salary` | Monid `indeed /get_salary_info` ($0.02) or 1 OpenRouter chat call | `{title (required), location?, source?: "auto"\|"monid"\|"estimate"}` → `{estimate, source: "monid"\|"llm", title, location, currency, range?, national?, related_titles[], display_location?, notes?, run_id?, model?, cost_usd}`. `auto`: Monid when `monid_max_cost_usd >= 0.02`, else LLM estimate; a `MAX_COST_EXCEEDED` in `auto` falls back to the estimate. Monid output is compacted to the local/national YEARLY min/median/max/mean/data_points + up to 6 related titles (the raw Indeed body is ~300 KB). The LLM path is always `estimate: true` with `range{low,median,high,period}` (low>high swapped, median clamped). |
| `jobs_cover` | 1 OpenRouter chat call | `{resume (string\|object) (required), job (required), profile?, instructions?}` → `{cover_letter, missing[], job, model, cost_usd}`. 150–250 word truthful letter; JSON `{cover_letter, missing}` with markdown fallback/salvage. |
| `jobs_submit` | none (free, no key needed) | `{job (required), resume (required), cover_letter?, profile?}` → `{submitted:false, attempted:false, channel:null, status:"prepared", reason, to{company,role,url,email}, subject, fields{name,email,phone,location,links,resume,cover_letter?}, resume, cover_letter, answers{…, job_questions?}, next_step, job}`. Assembles the application package and gives a precise next step naming only the fields actually present (open the apply URL and paste them, else email, else the careers page). `job.questions[]` are answered from the profile where possible (`name`, `email`, `phone`, `location`, LinkedIn/website links, `salary_min`, `work_authorization`, `remote`) and `null` otherwise. |

- **Upstream choices, live-verified 2026-12-24** (Monid catalog `GET
  /public/v1/endpoints?category=jobs&limit=100` → `total: 81`; `/v1/inspect` free):
  - `litescrape /indeed/search` — **$0.00015/call**, sync, ~4–6 s; queryParams
    `q`(optional), `location`, `limit` 1–100, `workplace` `remote|hybrid`, `country` (2
    letters, default US), plus salary/filter fields. Returns `jobs_results[]`
    (`job_id,title,link,company_name,location,description,salary,posted_at,apply_link,…`)
    and pagination tokens. Chosen as the default source (fast, supports `limit`).
  - `litescrape /linkedin/jobs` — **$0.00015/call**, sync, observed 27 s; queryParams
    `q` (required), `location`, `remote` `all|hybrid|onsite|remote`, `page` 1–40 (10 per
    page, no `limit`). Returns `jobs[]` (`job_id,title,link,company,location,posted_at`).
    Chosen as `source:"linkedin"` (different inventory + remote filter).
  - `indeed /get_salary_info` — **$0.02/call**, async `202` (polled via
    `GET /v1/runs/{runId}`, terminal ~2–3 s); queryParams `job_title` (required),
    `location?`. Output `{status:"success", data:{localSalaryAggregate, nationalSalaryAggregate,
    relatedTitlesResponse, …}}` with per-period ranges; normalized to `range`/`national`/
    `related_titles` as above. Indeed resolves ambiguous locations in its own markets
    (live probe "Berlin" → Berlin, NH, US) — surfaced as `display_location`.
  - Rejected: `litescrape /google/jobs` ($0.00015, live probe returned provider HTTP 404,
    cost 0); `/greenhouse/jobs`, `/ashby/search`, `/lever/jobs` need a board/company;
    `/remoteok/jobs` has no location. No Monid endpoint submits a job application:
    `wellfound /get_job_application_form` ($0.10) returns a form, not a submission, and
    exceeds the default cap. **`jobs_submit` therefore does not submit** — `submitted:
    false`, `attempted: false`, `channel: null`, `status: "prepared"`, `reason` says why,
    and `next_step` tells the agent/user exactly what to do. A real submission channel is
    a genuine gap, not faked.
  - OpenRouter `POST {llm_base_url}/chat/completions`, model default
    **`deepseek/deepseek-v4.1-flash-1214`** — live `GET /api/v1/models` 2026-12-24:
    prompt $0.02 / completion $0.10 per 1M tokens, 1,048,576 ctx, `response_format`
    supported. Request body `{model, messages[system,user], max_tokens (setting
    `llm_max_tokens`, default 2048), temperature: 0.2, response_format:{type:"json_object"}}`;
    non-streaming only, no tools, no retries. Observed live costs per call: $0.000042–$0.000366
    (provider routing and reasoning tokens vary the actual charge; reported from
    `usage.cost`). The default was raised from 1200 to 2048 after a live cover-letter call
    was cut off mid-JSON at 1200 (reasoning tokens count against `max_tokens`); truncated
    JSON strings are also salvaged.
- **Errors / timeouts**: Monid envelopes `{code, message, errorCode}` →
  `provider_error{status: code (100–599, else HTTP), code: errorCode || "upstream_error",
  message}`; a run body wins on any HTTP status; `BLOCKED` → 402 `blocked`; `FAILED` →
  502 `run_failed`, `TIMED_OUT` → 504 `timeout`, `STOPPED` → 502 `run_stopped`; a
  terminal run with a non-2xx `providerResponse.httpStatus` → that status
  `upstream_error`. OpenRouter `{error:{code,message}}` (any HTTP status, including a 2xx
  error body → 502 unless the code is a real 4xx/5xx) → `provider_error{status, code:
  error.code || error.type || "upstream_error", message}`; non-JSON bodies carry the HTTP
  status and text. Host transport errors match timeout-shaped text → `{504, "timeout"}`,
  else `{502, "upstream_error"}`. Billed post-call failures — a terminal failed Monid run
  or an invalid/empty LLM answer (`{502, "llm_bad_output"}`) — come back as an
  `is_error: true` opaque result whose text is the same `{status, code, message}` JSON and
  whose `measures.usd` is the call's cost, so the spend is still recorded (monid
  `run_outcome` pattern). A Monid `202`/pending run is polled with `GET /v1/runs/{runId}`
  at 1 s → ×1.5 → 2 s within a 45 s budget counted from before the POST (inside the host
  60 s `tool_run_ms` deadline), with each sleep clamped to the remaining budget; still
  pending after the budget returns `{pending:true, run_id, status}` with no `measures.usd`.
  Keys are never logged or returned; `Authorization: Bearer` on both upstreams.
- **Settings / hosts**: `monid_api_key` (secret, required), `openrouter_api_key` (secret,
  required), `model` (string, default `deepseek/deepseek-v4.1-flash-1214`),
  `monid_max_cost_usd` (number, default `0.05`, valid 0–1000, sent as Monid `maxCost`,
  rounded to 6 decimals), `monid_base_url` (url, default `https://api.monid.ai`),
  `llm_base_url` (url, default `https://openrouter.ai/api/v1`), `llm_max_tokens` (number,
  default `2048`, integer 1–32768). **Hosts**: `["api.monid.ai", "openrouter.ai"]`.
  Every Monid run carries `tag: "atomic-router-jobs"`. `install()` validates present
  settings only (absent → tolerated + WARN for missing keys, D87); `invoke` checks the
  key a tool actually needs (`jobs_search`/salary-Monid → `monid_api_key`; LLM tools →
  `openrouter_api_key`; `jobs_submit` → neither), missing → 400 `missing_setting`.
- **Bundled skill**: one skill `jobs` (`crates/provider-jobs/SKILL.md`, frontmatter
  `name: jobs` + description) with the 8-step flow — interview loop → `profile.md` →
  `jobs_resume` → `jobs_search` → `jobs_match` → optional `jobs_salary` → tailor
  (`jobs_resume` + `jobs_cover`) → `jobs_submit` (show the package, get consent; if
  `submitted:false`, execute `next_step`) — plus cost rules ("say the price before any
  call over $0.01", `monid_max_cost_usd` cap, prefer estimate over the $0.02 salary call)
  and truthfulness rules (never invent experience; flag missing data; strict matching).
- **Tests / wiring**: 36 provider-crate unit tests — descriptor validity/limits, entry
  lookup, tool/manifest schemas (input+output), tags, `calls 0` + `usd` rules, settings
  validation and numeric parsing, runtime key requirements, opaque envelope/entry
  validation, Monid/OpenRouter request builders, Monid error mapping/run-body precedence/
  poll parsing/cost parsing/run failure classification, OpenRouter response parsing incl.
  content parts and `usage.cost`, error envelopes on any status, JSON output parsing
  (plain, fenced, prose, invalid), markdown fallback + truncated-JSON salvage, profile
  deep merge, interview result, search query mapping for indeed/linkedin, job
  normalization for both result shapes, match scoring/sorting/clamping, salary
  normalization on the Indeed aggregate shape, estimate validation, submission package
  assembly (URL/email/careers-page next steps, question answering). Workspace wiring:
  root `Cargo.toml` member 21; `workspace_deps.rs` allowlist + count 21; `AGENTS.md`,
  `README.md`, `spec/implementation-plan.md` verification commands (build + `cargo test
  -p atomic-router-provider-jobs --lib` + excludes); `docs/vision.md`,
  `docs/architecture.md`, `spec/provider-contract.md`, `spec/data-shapes.md`,
  `spec/L2-components.md`, `spec/L4-tech.md`, `spec/glossary.md` updated.
- **Live smoke** (temp config `/tmp/ar-jobs-smoke`, ports 49368/49369/49370, debug
  router, local install, budget $0.05): plugin `local:atomic_router_provider_jobs`
  (`slug local_atomic_router_provider_jobs`) `active`, contract
  `atomic-router:provider@0.1.0`, hosts `["api.monid.ai","openrouter.ai"]`; admin
  `/tools` listed 7 `tool` entries with `sort_price` 0, output schema object and `calls
  0.0` + `usd` rules; MCP `tools/list` exposed all 7
  `local_atomic_router_provider_jobs__jobs_*`; `skills/list` + `resources/list` listed
  `skill://local_atomic_router_provider_jobs/jobs/SKILL.md`, `skills/get` returned it and
  `resources/read` returned the `SKILL.md` (5,443 characters / 5,471 bytes) containing
  the tool names and the location note; MCP `initialize` instructions mention skills. Through MCP `tools/call`, all seven tools returned
  `isError:false` (record ids):
  `jobs_interview` 4.7 s, 3 next questions, merged profile, cost $0.00010036
  (`01a2a53c-d5f4-7052-9d02-a055e4179628`);
  `jobs_resume` 3.1 s, markdown + 5 `missing`, $0.0000633
  (`01a2a53c-e837-7309-9fd3-5ea4a884f5ad`);
  `jobs_search` 5.9 s, 3 Indeed remote jobs, runId `01MAJKSXECC3J3T9WBME03TXB7`, $0.00015
  (`01a2a53c-f43d-75ee-9363-4ea5b5e3e9db`);
  `jobs_match` 2.2 s, 3 scores sorted 58/56/34, $0.00020385
  (`01a2a53d-0b59-7274-9177-69d4d83ebff1`);
  `jobs_cover` first call (with the 1200-token default) $0.00036606
  (`01a2a53d-13d1-7219-a878-14abed366c3f`) and after the 2048-token fix $0.00004222
  (`01a2a53e-a465-756c-bd44-1d646ac4ac2e`, 1,019-char letter);
  `jobs_submit` 0.02 s, `submitted:false`, to url
  `https://jobs.ashbyhq.com/thyme-care/…`, subject
  `Application for Senior Software Engineer at thyme care — Ada Lovelace`, fields
  name/email/location/resume/cover_letter, answers incl. salary/remote, next_step opens
  the URL, cost 0 (`01a2a53d-2837-7611-9141-de9cc3faff31`);
  `jobs_salary` 10.1 s, Monid `indeed /get_salary_info`, runId
  `01MAJKTCNWGWE09CJMJ0ZXEV71`, `estimate:false`, yearly range
  $71,796–$91,438 (median $81,024, 5 points), national median $136,936, 6 related titles,
  `display_location: "Berlin, NH"`, cost $0.02 (`01a2a53d-2847-73e7-a80c-763df99cb9ab`).
  Records sum $0.02088357 (incl. the truncated-cover retry); plus exploratory Monid
  probes (LinkedIn $0.00015 + Indeed remote $0.00015 + salary shape probe $0.02) and one
  direct OpenRouter diagnosis call ($0.000255044). **Final-build re-check after the EGM
  fixes** (same router, wasm reinstalled, cheap tools only): `jobs_interview` 4.1 s,
  $0.00014768 (`01a2a549-e8a9-75be-992a-882f09bd38ec`); `jobs_search` 6.5 s, 2 jobs,
  $0.00015 (`01a2a549-f8ac-7762-bba2-81843aa4759e`); `jobs_match` 2.9 s, 2 scores 64/63,
  $0.00018647 (`01a2a54a-1202-7722-beca-f5f28c60c97e`); `jobs_submit` 0.02 s, next_step
  lists only present fields (no `fields.phone`/`fields.links`), $0
  (`01a2a54a-1d51-7141-9ede-ac2e587f75f7`); `jobs_salary source:estimate` 2.5 s,
  `estimate:true` range 60000–110000 (median 80000), $0.00012352
  (`01a2a54a-1d61-755f-ac6e-29bde2ce5137`) — re-check sum $0.00064989. **Total live
  spend $0.042130724** (budget $0.05).
- **EGM**: one fresh-context reviewer found 2×P2 + 5×P3, all fixed: (P2) the 45 s Monid
  poll budget started after the POST and sleeps were unclamped → clock now starts before
  the POST, sleep clamped to remaining; (P2) terminal-run failures dropped the run's cost
  → `MonidRun { run, cost, failure }` + `Outcome::error` (`is_error` with `measures.usd`);
  (P3) billed LLM parse/validation errors lost cost → same billed-error `Outcome`; (P3)
  singular `next_question` ignored when `next_questions` was `[]`/string → both handled;
  (P3) `next_step` named absent fields → lists only present `fields.*`; (P3) doc header
  D-range/count drift (`architecture.md`, `vision.md`, `implementation-plan.md`); (P3)
  README "slug" wording, ADR skill byte count and description length — all corrected.
  36 unit tests.

**Why.** Atomic-router's first plugin that is a whole workflow rather than a provider
connector: seven tools + a bundled skill + two upstreams (Monid job data, OpenRouter LLM)
behind one descriptor, with real prices and a truthful, consent-gated submit step. It is
the flagship example of "a plugin is a whole workflow, not just a provider".

**Cost.** `jobs_salary` Monid path is $0.02/call (the only title+location salary endpoint
found; the LLM estimate is the cheap fallback, clearly `estimate:true`). `jobs_search` is
$0.00015/call. The LLM steps are one cheap chat call each; provider routing and reasoning
tokens make the actual charge vary (~$0.00004–$0.0004 observed). `jobs_submit` cannot
submit (no Monid apply endpoint): `submitted:false` is the honest result, with the exact
next step returned for the agent or user to execute. No retries; a pending Monid search
returns `pending:true` + `run_id` instead of hanging past the tool deadline.

---

### D130. Hirebase tool provider module + the `jobs` skill (supersedes D128)

*2026-12-24*

**Decision.** Replace the D128 Jobs API plugin with a Hirebase plugin and keep the Jobs API
as a bundled `jobs` skill on top of its tools.

- **Remove `crates/provider-jobs`** (workspace member 21, package
  `atomic-router-provider-jobs`, seven `jobs_*` tools, Monid + OpenRouter, D128) and every
  workspace/docs mention of it; D128 stays in the ADR log (append-only). The old plugin's
  design (Monid job data, OpenRouter chat steps, a package-assembly `jobs_submit`) is
  superseded: the Jobs API workflow is now the `jobs` skill served with the Hirebase tools.
- **Add `crates/provider-hirebase`** (workspace member 21, package
  `atomic-router-provider-hirebase`, `cdylib`, `wasm32-wasip2`, plain cargo like D112;
  built wasm `target/wasm32-wasip2/release/atomic_router_provider_hirebase.wasm`). It
  wraps the Hirebase job-market data API at `https://api.hirebase.org` (auth header
  `x-api-key`).
- **Surfaces**: fourteen opaque `tool` entries only (kind `tool`, `surface = tool` through
  the existing opaque envelope); no models, no chat/embedding/decision/media surface
  (`invoke` on any other surface → `provider_error{400, unsupported_surface}`).
  `describe()` is static (D119): no Hirebase call at describe, install or request-setup
  time. Every entry has a real `input_schema` **and** `output_schema` (JSON objects),
  tags `["hirebase", …, "tools"]`, and the aimlapi/monid price rules
  `[{"measure":"calls","rate":0,"per":1},{"measure":"usd","rate":1,"per":1}]`
  (`sort_price` 0; real spend is `measures.usd`).

| entry | upstream call (relative to `base_url`) | `measures.usd` |
| --- | --- | --- |
| `hirebase_estimate` | `POST /v2/jobs/estimate` | 0 (free; returns `{cost}` — jobs a search would bill; `limit: 0` = total matches) |
| `hirebase_search_jobs` | `POST /v2/jobs/search` | jobs returned × 0.005 |
| `hirebase_neural_search` | `POST /v2/jobs/neural-search` (`vector` required: `query` / `job_ids` / `artifact_id` / `vectors` / `score_threshold`; `lexical` filters default `{}`) | jobs returned × 0.005 |
| `hirebase_get_job` | `GET /v2/jobs/{job_id}` (`return_markdown_description?`) | 0.005 (1 job) |
| `hirebase_lookup_jobs` | `POST /v2/jobs/lookup` (`urls` 1–100, each ≤ 2,048 chars) | jobs found (`jobs` array) × 0.005; `not_found` is free |
| `hirebase_insights` | `POST /v2/jobs/insights` (search filters + `top_companies_limit` 1–50) | 0.01 (1 insights call; uses no jobs allowance) |
| `hirebase_salary_benchmark` | `POST /v2/jobs/salary-benchmark` (`public_url` or `job_title`; `days_ago` 1–365; `wait_ms` 0–40000, default 30000, stripped from the body) then polls `GET /v2/tasks/{id}` | 0.25 (0 when the task is `failed`/`canceled` — Hirebase refunds failed benchmarks) |
| `hirebase_task_status` | `GET /v2/tasks/{task_id}` | 0 (free read; `is_error` when `state` is `failed`/`canceled`) |
| `hirebase_search_companies` | `POST /v2/hirebase/companies/search` | companies returned × 0.01 |
| `hirebase_get_company` | `GET /v2/hirebase/companies/{company_slug}` | 0.01 (1 company) |
| `hirebase_company_jobs` | `GET /v2/hirebase/companies/{company_slug}/jobs` (`page`, `limit`, `sort_by`, `sort_order`, `job_board`, `job_category`) | jobs returned × 0.005 |
| `hirebase_embed_resume` | `POST /v2/resumes/embed` (multipart `file`; args `text` or `file_base64` + `filename`/`mime_type`, 5 MB max, MIME inferred from the filename; `text` sent as `text/plain`) | 0.002 |
| `hirebase_job_categories` | `GET /v2/jobs/data/categories` | 0 |
| `hirebase_industries` | `GET /v2/jobs/data/industries`, or `GET /v2/jobs/data/subindustries?industry=…` when `industry` is given | 0 |

- **Schemas source.** Hirebase OpenAPI 2.0.0 (`https://www.hirebase.org/docs/openapi.json`)
  plus the endpoint Markdown pages under `https://www.hirebase.org/docs/api-reference/…`
  and the guides (`authentication`, `quickstart`, `guides/search-jobs`,
  `guides/choosing-the-right-api`, `billing/usage-headers`, `errors`), fetched
  2026-12-24. Tool arguments mirror the upstream JSON bodies; path/query parameters are
  surfaced as arguments (`job_id`, `task_id`, `company_slug`, …). The schemas carry the
  documented fields, enums and limits (`limit` 1–100, `top_companies_limit` 1–50,
  `days_ago` 1–365, `urls` maxItems 100, `window` limits) and the documented response
  fields (`SearchJobsResponse`, `JobDetailResponse`-shaped job object, `Task`, company
  responses, embedding result, reference lists) with `additionalProperties: true` where
  the upstream is open. Local validation returns 400 `invalid_request`; unknown filters
  still reach Hirebase and return its 422.
- **Settings / hosts**: `api_key` (secret, required, no default; sent as `x-api-key`),
  `base_url` (url, default `https://api.hirebase.org`). **Hosts**: `["api.hirebase.org"]`.
  `install()` validates present settings only: absent `api_key` tolerated with a WARN
  (D87); present empty `api_key` or non-http(s) `base_url` → `provider_error{400,
  invalid_setting}`. `invoke` with no `api_key` → 400 `missing_setting`. JSON POSTs carry
  `x-api-key`, `accept: application/json`, `content-type: application/json`; the multipart
  resume embed carries `multipart/form-data; boundary=…` (a fixed boundary, no `host-api`
  call in the builder). The key is never logged or returned.
- **Errors**: Hirebase uses FastAPI-style bodies `{detail: string}` (422: `{detail: [
  {loc, msg, …}]}`) plus response headers `X-Billing-Code` (`auth_required`,
  `feature_missing`, `limit_exceeded`, `insufficient_balance`, `spend_limit_reached`,
  `overage_cap_reached`, `free_estimate_limit`) and body `code` (`hm_addon_required`,
  `payment_failed`, `job_not_found`, …). Mapping to `provider_error{status, code,
  message}`: `status` = HTTP status; `code` = `X-Billing-Code` header (case-insensitive),
  else body `code`/`error`, else a status default (`400 bad_request`, `401 unauthorized`,
  `402 payment_required`, `403 forbidden`, `404 not_found`, `422 validation_error`,
  `429 rate_limited`, 5xx `upstream_error`); `message` = `detail` string, or a 422
  `detail` array formatted `loc: msg` joined with `; `, else body `message`, else the
  trimmed body text, else `Hirebase returned HTTP <status>` (500-char cap). A 2xx body
  that is not JSON → 502 `upstream_error`; a host `http-fetch` failure → 504 `timeout`
  when timeout-shaped, else 502 `upstream_error`. No retries. 401 with
  `X-Billing-Code: auth_required` keeps code `auth_required` (live: `limit_exceeded` and
  `not_found` were observed through MCP `isError` results).
- **Pricing / usage rule.** `measures.calls = 1` on every call and `measures.usd` from
  Hirebase's published per-unit prices (rounded to 6 decimals): jobs $0.005 each (count of
  `jobs` returned for search / neural / lookup / company jobs; 1 for `get_job`), companies $0.01 each (count of `companies` returned; 1 for
  `get_company`), insights $0.01 per request, salary benchmark $0.25 per accepted submit
  (0 when the task failed/canceled within the poll budget), resume embed $0.002, and
  exactly 0 for `estimate`, `task_status`, `job_categories`, `industries` (free
  endpoints). `measures.usd` is **list price**: the router records list-price cost even
  when the account's one-time Free allowance (1,000 jobs / 100 companies / 25 insights /
  5 salary benchmarks; 0 resume embeds) covered the call. A salary benchmark still
  pending after `wait_ms` reports 0.25 (billed on submit; a later failure is refunded
  upstream but not reflected in the recorded usage).
- **Dropped endpoints (and why).** `GET /v2/jobs/expired-jobs`: a sync feed for keeping a
  local mirror fresh; billed 0 on paid plans but 1 job per id on Free (10 ids per call by
  default) — plan-dependent, not reportable accurately in `measures.usd`, not used by the
  job-hunt skill. `POST /v2/jobs/contacts` (Hiring Manager): async task with 5 lifetime
  free lookups then paid add-on billing ($0.30/run + $0.05/email + $0.40/phone, settled
  on task finish); no accurate fixed price and the free-plan path is feature-gated.
  Resume upload/parse two-step (`POST /v2/resumes/upload/` → `POST /v2/resumes/{id}/parse`):
  replaced by the stateless one-call `hirebase_embed_resume` (parsed resume + 768-dim
  embedding). Balance/usage, exports, historical, webhooks, signals, tech-stack, company
  lists and coverage endpoints: out of scope for the job-hunt workflow. `hirebase_embed_resume`
  is implemented and unit-tested but could not be live-tested for success on the Free key
  (0 included resume embeds, $0 balance → live 429 `limit_exceeded`, no charge).
- **Bundled `jobs` skill**: one skill `jobs` (`crates/provider-hirebase/SKILL.md`, 7,970
  bytes; frontmatter `name: jobs` + description), served at
  `skill://<owner>/jobs/SKILL.md`. Flow: interview the user yourself (one question at a
  time) → `profile.md`; truthful resume (`resume.md`, never invent facts, optional
  `hirebase_embed_resume`); `hirebase_estimate` first (free) → `hirebase_search_jobs` /
  `hirebase_neural_search` with small limits → shortlist details (`hirebase_get_job`,
  `hirebase_lookup_jobs`, `hirebase_insights`); optional `hirebase_salary_benchmark` +
  `hirebase_task_status`; score/tailor per job; assemble the application package (resume
  + cover letter + answers + `application_link`) and hand off submission with explicit
  user consent — there is no submission channel yet, so the skill says so and tells the
  agent to execute the apply URL with its browser/email tool or give the user the
  package. Cost rules: estimate first; announce calls that spend the job allowance; keep
  limits small; 429 quota vs rate-limit handling; never submit without consent. The keys
  still needed for real submission are tracked in `docs/keys-needed.md`.
- **Tests / wiring**: 24 provider-crate unit tests — descriptor validity/limits (14 tool
  entries, 2 settings, hosts, skill frontmatter), entry lookup, real input/output schemas
  and required fields/limits, `calls 0` + `usd 1.0/1.0` price rules and `sort_price` 0,
  settings validation, request headers, search/estimate/insights bodies and validation,
  neural vector validation and `lexical` default, `get_job` URL encoding and Markdown
  query, lookup URL validation, salary benchmark body/`wait_ms` stripping/poll constants,
  task/company/reference requests, multipart resume body (text, base64, MIME inference),
  error mapping (detail string, 422 detail array, `X-Billing-Code`, body `code`, status
  fallbacks, non-JSON), success outcomes and `measures.usd` per endpoint, task state
  classification, opaque envelope validation, USD rounding, multipart layout, `checkout_url`
  in error messages, salary poll-error outcome, salary benchmark `anyOf`, 5 MB text limit.
  Workspace
  wiring: root `Cargo.toml` member 21; `workspace_deps.rs` allowlist + count 21;
  `AGENTS.md`, `README.md` (plugins table + Hirebase section + `docs/keys-needed.md`),
  `spec/implementation-plan.md` verification commands (build + `cargo test -p
  atomic-router-provider-hirebase --lib` + excludes); `docs/vision.md`,
  `docs/architecture.md`, `spec/provider-contract.md`, `spec/data-shapes.md`,
  `spec/L2-components.md`, `spec/L4-tech.md`, `spec/glossary.md` updated; new
  `docs/keys-needed.md`.
- **Live smoke** (temp config `/tmp/ar-hirebase-smoke`, ports 49420/49421/49422, debug
  router, local install, Free plan allowance): plugin
  `local:atomic_router_provider_hirebase` (`slug local_atomic_router_provider_hirebase`)
  `active`, contract `atomic-router:provider@0.1.0`, hosts `["api.hirebase.org"]`; admin
  `/tools` listed all 14 `tool` entries with `sort_price` 0, output schema object and
  `calls 0.0` + `usd` rules; MCP `tools/list` exposed all 14
  `local_atomic_router_provider_hirebase__hirebase_*` tools; `skills/list`, `skills/get`
  and `resources/read` served `skill://local_atomic_router_provider_hirebase/jobs/SKILL.md`
  (7,656 bytes / 7,607 chars at smoke time; the EGM-trimmed final file is 7,970 bytes /
  7,919 chars, digest `sha256:03925f82…`) containing the tool names. Through MCP `tools/call` (all `isError:false` unless noted; record ids):
  `hirebase_job_categories` 0.71 s, 39 categories, `usd 0`
  (`01a2a565-95f2-704e-b6ca-74386cb6e5ba`); `hirebase_industries` 0.51 s, 25 industries
  (`01a2a565-98b2-70ba-bdc0-5d3187d0a4d7`) and with `industry: "Tech, Software & IT
  Services"` 20 subindustries (`01a2a565-9ab5-72c1-a49d-4cd214601c89`), `usd 0`;
  `hirebase_estimate` `limit: 0` → `cost 8685` (`01a2a565-9ca2-7307-9156-ad1836d961ff`) and
  `limit: 3` → `cost 3` (`01a2a565-9f7c-756c-b4cb-1bcca14bbaf8`), `usd 0`;
  `hirebase_search_jobs` `job_titles:["Software Engineer"]`, `location_types:["Remote"]`,
  `limit: 3` 0.93 s → 3 jobs (G2i), `total_count 8685`, `usd 0.015`
  (`01a2a565-bf76-76c2-b6e2-63a30d9d4c02`); `hirebase_get_job` on the first `_id` with
  `return_markdown_description` 0.77 s → 2,208-char `description_markdown`, `usd 0.005`
  (`01a2a565-dd4e-7486-ad14-7fe892905361`); `hirebase_neural_search`
  `vector.query:"senior backend engineer … Python and Kubernetes, remote"` + Remote,
  `limit: 2` 2.14 s → 2 jobs, `usd 0.01` (`01a2a565-e051-7514-bb30-36a79cd7dea6`);
  `hirebase_lookup_jobs` with that job's `application_link` 0.60 s → 1 job, 1 match, 0
  not_found, `usd 0.005` (`01a2a565-e8b3-779f-a7ee-75895b47f7e2`); `hirebase_insights`
  Software Engineer + Remote, `top_companies_limit: 5` 1.67 s → headline total 8685,
  sample 500, median salary $165,000 USD, 100 % remote, top company Jobgether,
  `usd 0.01` (`01a2a566-0500-7073-8af6-f72982053f02`); `hirebase_salary_benchmark`
  `job_title:"Senior Software Engineer"`, US, `days_ago: 90` 17.23 s (polled to
  `finished`, task `42f19b64-2959-4495-b405-63bf1f6a728b`) → market count 646, p50
  $156,000 USD, confidence high, `usd 0.25` (`01a2a566-0b83-70c9-99bd-3b6f7e2954e0`);
  `hirebase_task_status` on that task 0.69 s → `finished` with result, `usd 0`
  (`01a2a566-6a0a-741c-94e8-1db614f70b97`); `hirebase_search_companies`
  `company_name:"G2i"`, `limit: 1` 0.75 s → 1 company (`g2i-inc`, total 3), `usd 0.01`
  (`01a2a566-6cb5-7513-a4c3-d91638ba41d7`); `hirebase_get_company` `g2i-inc` 0.84 s →
  profile, 0 jobs sample, `usd 0.01` (`01a2a566-6fa0-7454-ab30-063bba21becf`);
  `hirebase_company_jobs` `g2i-inc` `limit: 2` → 0 jobs, `usd 0`
  (`01a2a566-72ea-7255-910b-7700c13359b0`) and `g2i-ai` `limit: 2` 0.78 s → 2 jobs
  (`total_count 23`), `usd 0.01` (`01a2a566-93ed-749f-b15f-ba9d6036d754`);
  `hirebase_embed_resume` `text` 0.56 s → `isError:true` `{code:"limit_exceeded",
  message:"… included usage of 0 …"}` (Free includes 0 resume embeds; no charge)
  (`01a2a566-96f7-71c7-81cf-6cde5c2d08b1`); `hirebase_get_job` unknown `_id` 0.80 s →
  `isError:true` `{code:"not_found"}` (`01a2a566-9925-77a2-8063-fd1477b638be`).
  Records: 18 rows (16 ok, 2 error), `cost_usd` sum $0.325 = 9 jobs ($0.045) + 2
  companies ($0.02) + 1 insights ($0.01) + 1 salary benchmark ($0.25); every attempt
  usage is `{"measures":{"calls":1.0,"usd":…}}` matching the rule. Hirebase
  balance/usage after: jobs 9/1000 (991 left), companies 2/100 (98), salary benchmarks
  1/5 (4), insights 1/25 (24), resumes 0/0, balance $0 — the $0.325 is list price covered
  by the Free allowance, no balance charged. Router stopped; `/tmp/ar-hirebase-smoke`
  removed after the run. **Final-build re-check after the EGM fixes** (rebuilt wasm
  reinstalled in a fresh temp router, free calls only): `skills/list` + `resources/read`
  served the final 7,970-byte / 7,919-char `SKILL.md` (digest
  `sha256:03925f82…`), `hirebase_estimate` returned `{cost: 8688}`, and
  `hirebase_salary_benchmark` without `public_url`/`job_title` returned `invalid_request`.
- **EGM**: one fresh-context reviewer found 4×P2 + 5×P3, all fixed: (P2) the skill named
  `_id`/`id` instead of the argument names `job_id`/`task_id`; (P2) the embed output
  description and skill told the agent to pass the flat 768-number embedding as
  `vector.vectors` (which requires a list of vectors) → both now say
  `vector.vectors: [<embedding>]`; (P2) the skill claimed tool results carry
  `usage.measures.usd` (MCP returns the opaque content only) → reworded to estimate the
  spend from counts; (P2) a salary-benchmark poll failure after an accepted submit lost
  the $0.25 usage and task id → poll errors now return an `is_error` outcome with the
  last task, `task_id`, error and `usd 0.25`; (P3) the skill's skip condition named only
  `insufficient_balance` (the live Free answer was `limit_exceeded`); (P3)
  `checkout_url` was dropped from provider errors → appended to the message when present;
  (P3) the D96 supersession index gained the D128→D130 row; (P3) the 5 MB resume limit
  was not enforced for `text`; (P3) the salary benchmark input schema lacked `anyOf`
  (`public_url` | `job_title`). 24 unit tests.

**Why.** The user asked for Hirebase (live job data from employer career pages and ATSs)
instead of the Monid/OpenRouter Jobs API plugin: one provider module with real schemas,
real per-unit pricing and a bundled `jobs` skill that teaches the whole workflow —
interview → resume → estimate → search → match → salary/insights → tailor → application
package — without a second LLM upstream.

**Cost.** Prices are list price in `measures.usd` (Free allowance use is not discounted
in records); resume embed needs a paid balance (0 on Free); salary benchmark is $0.25
per call (5 included on Free) and a still-pending benchmark reports $0.25 until it is
known to have failed; expired-jobs and hiring-manager contacts are not exposed; no
submission channel — the skill hands the package off with consent (keys in
`docs/keys-needed.md`).

**Refs.** D48, D57, D62, D65, D66, D87, D90, D95, D119, D127, D128; `spec/provider-contract.md`;
`spec/data-shapes.md`; `spec/L2-components.md`; `spec/L4-tech.md`; `spec/implementation-plan.md`;
`spec/glossary.md`; `crates/provider-hirebase/src/{lib,tools}.rs`; `crates/provider-hirebase/SKILL.md`;
`docs/keys-needed.md`.

---

### D172. Live Hirebase contacts contract: `hirebase_contacts` tool (`/v2/jobs/contacts`, `/v2/contacts/reveal`) and the `hirebase` skill rename (Stream 6 of D151, risk 3)

*2026-12-24*

**Decision.** The live Hirebase API does **not** dispatch contacts through
`hirebase_insights` + `task_type`: `POST /v2/jobs/insights` rejects `task_type` with 422
`extra_forbidden` (verified live 2026-12-24), and the docs define the Hiring Manager API
at `POST /v2/jobs/contacts` with required `job_id` (plus optional `functions`,
`relationships`, `exclude`, `reveal_email`, `reveal_phone`) returning a
`contacts_extraction` task, and Reveal Contact at `POST /v2/contacts/reveal` with
required `linkedin_url` (plus `name`, `reveal_email` default true, `reveal_phone`)
returning an `enrich_contact` task. Per D151 risk 3, `provider-hirebase` gains a
sixteenth tool **`hirebase_contacts`** (input validates the union of both shapes, routes
`job_id` → `/v2/jobs/contacts` and `linkedin_url` → `/v2/contacts/reveal`; submits post
`measures.usd = 0.0` because pricing settles when the task finishes; output is the task
object with `id`/`type`/`state`). `jobs_get_contacts` calls `hirebase_contacts` and
polls `hirebase_task_status`; `enrich:true` calls `hirebase_contacts` with
`linkedin_url` + `reveal_email:true` per top contact (an `enrich_contact` task), not a
non-existent `enrich_contact` endpoint on insights. Live pricing (docs, confirmed by the
Free account's `hiring_manager_free_lookups` counter): Free accounts get **5 free
lookups**; paid plans use included Hiring Manager runs then **$0.30** per run that finds
at least one contact; work-email reveal **$0.05** each and phone reveal **$0.40** each
when found; no contact found or failed task costs nothing. The D151 "$0.01 insights call"
assumption is superseded. The same decision also renames the Hirebase bundled skill
`jobs` → `hirebase` (`crates/provider-hirebase/SKILL.md` trimmed to the sixteen tools,
meters/costs and privacy/error rules; the job-hunt workflow now lives only in the combo's
`jobs` skill) and updates the descriptor/entry/skill tests and docs to 16 tools.

**Why.** Keys and hosts stay in the Hirebase dependency (the combo has none), and the
live endpoint/task-type split matches Hirebase's published API; keeping one tool with two
documented modes avoids two near-duplicate catalog entries for the same Hiring Manager
meter.

**Refs.** D130, D151, D171; `crates/provider-hirebase/src/{lib,tools}.rs`;
`crates/provider-hirebase/SKILL.md`; `docs/keys-needed.md`; `spec/glossary.md`.

**Tests.** `cargo test -p atomic-router-provider-hirebase --lib` (29 tests, including
`contacts_request_routes_job_and_reveal_modes`: both modes, defaults, validation errors);
`cargo test -p atomic-router-provider-jobs --lib` contacts tests.
