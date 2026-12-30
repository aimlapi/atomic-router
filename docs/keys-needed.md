# Keys needed

API keys and credentials you need to add for atomic-router plugins and workflows. Set
them as plugin settings (`admin_settings_set`, the admin UI **Plugins → <plugin> →
Settings** page, or the install `settings` map) — never commit keys to the repo. Setting a plugin's `api_key` on a
dynamic plugin starts its catalog sync immediately (no `admin_plugins_refresh` needed);
`admin_settings_set` then the admin UI's **Sync now** / `admin_plugins_refresh` forces a
sync at any time.

## Provider keys

| Key (plugin setting `api_key`) | Plugin | What it enables | Where to get it |
| --- | --- | --- | --- |
| `AIMLAPI_INFERENCE_API_KEY` | `aimlapi` (`crates/provider-aimlapi`, D121, D158) | Chat, embedding, decision, audio, realtime, tool/media entries; dynamic catalog (448 models + 1,348 entries: 371 per-model media + 968 tools + 9 generic baseline; counts drift with upstream). Hosts: `api.aimlapi.com`, `tools.aimlapi.com`, `files.aimlapi.com` (TTS audio, D311) | AI/ML API console <https://aimlapi.com/app/keys> |
| `OPENROUTER_API_KEY` | `openrouter` (`aimlapi/atomic-router-plugins` `crates/provider-openrouter`, D125, D156, D305) | Chat, embedding, decision, TTS, STT and realtime (625 models) + 133 image/video/3D/rerank/server-tool entries; per-model pricing + actual `usd` | OpenRouter dashboard <https://openrouter.ai/keys> |
| `FAL_KEY` / `FALAI_API_KEY` | `fal` (`aimlapi/atomic-router-plugins` `crates/provider-fal`, D126, D147, D304) | 1,499 entries: 1,497 per-model entries (media + text tools; entries only, 0 Model rows) with a compacted Queue OpenAPI input schema (1,465 own schemas, 32 generic `schema_unavailable`) and listed unit price (`/v1/models/pricing`; 1,447 priced, 50 unpriced) + `usd 1/1`, plus `fal_schema` and `fal_request_get`; the old 7 curated generative entries are retired (`fal_schema` kept); sync ~17 min. The plugin sends `Authorization: Key <api_key>` to `queue.fal.run` and `api.fal.ai`; listing `api.fal.ai/v1/models` works unauthenticated | fal dashboard <https://fal.ai/dashboard/keys> |
| `MONID_API_KEY` | `monid` (`aimlapi/atomic-router-plugins` `crates/provider-monid`, D127, D159, D306) | 5,300 entries: 8 static `monid_*` control tools + 5,292 pinned entries with per-endpoint inspect schemas and listed prices; 9 `embedding` models; `monid` skill; run cost as `measures.usd`, wallet spend capped by `max_cost_usd`; first sync budget-sliced at 43 min (D325) | Monid console <https://monid.ai> |
| `HIREBASE_API_KEY` | `hirebase` (`aimlapi/atomic-router-plugins` `crates/provider-hirebase`, D130) | Job search, neural search, salary benchmark, insights, companies, resume embed, hiring contacts (`hirebase_contacts`) and usage summary | Hirebase account <https://app.hirebase.org/user/settings?section=api> |
| `EXA_API_KEY` | `exa` (`aimlapi/atomic-router-plugins` `crates/provider-exa`, D345) | Web search (`exa_search`), cited answers (`exa_answer`), page contents (`exa_contents`), similar pages (`exa_find_similar`) and deep research (`exa_agent_run`, `exa_agent_run_get`) on `https://api.exa.ai`; `x-api-key`; per-request pricing reported as `measures.usd` from `costDollars.total` | Exa dashboard <https://dashboard.exa.ai/api-keys> |
| `ANYAPI_API_KEY` | `anyapi` (`aimlapi/atomic-router-plugins` `crates/provider-anyapi`) | Full synced catalog: 622 pinned `anyapi_<sku>` entries + 6 static tools (`anyapi_catalog`, `anyapi_describe`, `anyapi_quote`, `anyapi_run`, `anyapi_result`, `anyapi_balance`); X search (`twitter.search`), LinkedIn jobs/posts, `linkedin.email`; `X-API-Key`; `measures.usd` from `costUsd`. New accounts start with about $1 free credit | AnyAPI dashboard <https://getanyapi.com/dashboard> |
| `APOLLO_API_KEY` | `apollo` (`aimlapi/atomic-router-plugins` `crates/provider-apollo`) | Full OpenAPI catalog: 87 `apollo_<operation>` entries (People Search free; People Enrichment 1 credit per person: email, linkedin_url, twitter_url; company search/enrich; job postings); `x-api-key`; billed in Apollo credits (no `measures.usd`) | Apollo API keys <https://developer.apollo.io> |
| `JEV_API_KEY` | `jev` (`aimlapi/atomic-router-plugins` `crates/provider-jev`, D150) | Decision calls (`noul`/`choice`/`score`/`box`) on `https://api.typesafe.ai`; input $0.042/Mtok list ($0.021 intro through 2026-12-31), output free; 64k context/request. `GET /v1/models` returns `jev-latest`, `jev-preview`; versioned ids `jev-1.16.0`, `jev-1.14.0`, `jev-1.13.0` | TypeSafe console |

### Hirebase Free plan (single source of truth)

`hirebase_usage` (`GET /v2/billing/usage/summary`, free) returns the account's live
per-meter `used` / `included` / `remaining`; the published Free-plan included usage
(lifetime) is:

| meter | `event_name` | included |
| --- | --- | --- |
| jobs | `m_jobs_api_calls` | 1,000 |
| companies | `m_company_api_calls` | 100 |
| insights | `m_insights_calls` | 25 |
| salary benchmarks | `m_salary_benchmarks` | 5 |
| resume embeds | `m_resume_embeds` | 0 (needs a pay-as-you-go balance) |

**Free-plan resume ingest.** `jobs_profile ingest` still tries `hirebase_embed_resume`
first; with 0 included embeds it does not dead-end: a **text** resume is parsed locally
into profile suggestions (`parsed_locally: true`, `uploaded: false`, normal result + the
embed error and top-up URL `https://api.hirebase.org/v2/billing/portal`), while a
**file** resume returns an `embed_failed` tool error naming the plan meter, the top-up
portal and `jobs_profile set` as the alternative. `jobs_create_resume save embed:true`
still saves the resume without embedding when the quota is exhausted
(`saved: true, embedded: false`). `jobs_find_companies` with `estimate: true` accepts
`limit: 0` and returns the total in `total_matches`; `jobs_match` on a role object without
a description refetches the job with `hirebase_get_job` (`$0.005` per job, listed in
`costs` and `refetched_job_ids`) — pass a description/requirements object or `job_ids` to
skip it.

Hiring Manager API (`hirebase_contacts`, used by `jobs_get_contacts`): 5 free lookups
(`hiring_manager_free_lookups` in `hirebase_usage`), then included plan runs or $0.30
per run that finds at least one contact; work-email reveal $0.05 and phone reveal $0.40
per item found; nothing is charged when nothing is found (settled when the task finishes;
the `enrich_contact` reveal endpoint needs the Hiring Manager add-on — 403 `feature_missing`
on Free, 402 `hm_addon_required` on paid plans without it).

Free accounts can call `hirebase_estimate` 20 times per 24h (then `429`
`X-Billing-Code: free_estimate_limit`); paid plans have no daily estimate limit.
`hirebase_estimate`, `hirebase_usage`, `hirebase_task_status`, `hirebase_job_categories`
and `hirebase_industries` spend no allowance. The `hirebase` skill
(`aimlapi/atomic-router-plugins` `crates/provider-hirebase/SKILL.md`), the `jobs` skill (`aimlapi/atomic-router-plugins` `skills/jobs/SKILL.md`) and the
plugin tool descriptions use these numbers; `hirebase_usage` is the live truth for the
account.

## Application submission

The `jobs` combo plugin sends a resume with `jobs_send_resume` through the Atomic Mail
dependency (`atomic-mail-agentic`, connected with OAuth — no API key; D301). Recipients (`to` and
`reply_to`) must be `local@domain.tld`; the dry-run preview is a normal (non-error) result
`{sent:false, needs_confirmation:true, preview_hash, preview, warnings, message}`, warns
`no attachment` when `preview.attachment` is null, and `confirm: true` with the returned
`preview_hash` is required after the user sees it (content-bound, 30-minute TTL; the
duplicate guard needs `resend: true` to repeat, D229). The alternatives below are optional
backups:

| Key / capability | Why | Where to get it |
| --- | --- | --- |
| `RESEND_API_KEY` | Send the application email (resume + cover letter + answers) from the agent or a tool | Resend dashboard <https://resend.com/api-keys> |
| SMTP / Gmail credentials (`SMTP_HOST`, `SMTP_USER`, `SMTP_PASS`, or Google OAuth) | Alternative email-send channel when Resend is unavailable | Gmail app password <https://myaccount.google.com/apppasswords>, or your SMTP provider |
| Job-board apply API key — Indeed Apply partner, LinkedIn Apply, or an ATS candidate API (Lever, SmartRecruiters, Workable, Breezy, Recruitee, Ashby) | Submit the application form directly to the posting's ATS (most postings are Greenhouse/Lever/Ashby/Workable) | Respective partner/developer portal (Indeed Apply partner program; LinkedIn Talent Solutions; each ATS's API docs) |
| none — browser automation | Open the job's `application_link` and fill the form with the agent's browser tool | — |

## OAuth-capable plugins

Atomic Mail OAuth (`atomic-mail-agentic`, contract 0.4.0) needs **no API key**: connect it
with the browser sign-in (`admin_plugin_oauth_start`, admin UI → Plugins → Settings →
Connect, or `atomic-router auth <plugin>`); the router stores and refreshes the token. The
authorization server is `https://auth.atomicmail.ai`, resource `https://mcp.atomicmail.ai/mcp`,
scopes `mail.read mail.send`.
