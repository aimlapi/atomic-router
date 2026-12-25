# Keys needed

API keys and credentials the person must obtain for atomic-router plugins and workflows.
Values never live in the repo — set them as plugin settings (`admin_settings_set`, the
admin UI Settings page, or the install `settings` map) or in the process environment when
calling an upstream directly. Setting a plugin's `api_key` on a dynamic plugin starts its
catalog sync immediately (no `admin_plugins_refresh` needed); `admin_settings_set` then
the admin UI's **Sync now** / `admin_plugins_refresh` forces a sync at any time.

## Obtained

| Key | Why | Where to get it |
| --- | --- | --- |
| `HIREBASE_API_KEY` | Hirebase plugin (`crates/provider-hirebase`, D130): job search, neural search, salary benchmark, insights, companies, resume embed, usage summary | <https://app.hirebase.org/user/settings?section=api> — obtained (kept in the local dev vault, not in the repo); Free plan allowance in use |
| `FAL_KEY` / `FALAI_API_KEY` (plugin setting `api_key`) | fal plugin (`crates/provider-fal`, D126, D147): the full ~1,500-endpoint dynamic catalog + 8 curated media entries — `image_generate` $0.003, `image_edit` $0.06, `video_generate` $0.225, `video_get` free, `audio_tts` $0.004, `audio_stt` $0.004167, `upscale` $0.000575, `background_remove` $0.000575 per call (static estimates; dynamic entries have unknown price) | <https://fal.ai/dashboard/keys> — obtained (kept privately, not in the repo); the plugin sends `Authorization: Key <api_key>` to `queue.fal.run`; listing `api.fal.ai/v1/models` works unauthenticated |
| `ATOMIC_MAIL_API_KEY` (plugin setting `api_key` on `atomic-mail`) | Atomic Mail plugin (`crates/provider-atomic-mail`, D149): the hosted MCP's 14 `mail_*` tools (`read_inbox`, `send_email`, …) at `https://mcp.atomicmail.ai/mcp`, `Authorization: Bearer <inbox-api-key>`; free inbox 100 msgs/day, 50 recipients/message, 1 MB attachment, 100 MB storage; the mailbox may be a custom-domain key. The send channel for `jobs_send_resume` | Atomic Mail dashboard/agents — obtained (kept in the local dev vault as `ATOMIC_MAIL_API_KEY`, never in the repo); verified live 2026-12-24 (`initialize` 2025-06-18, stateless JSON, `tools/list` = 14 tools) |
| `JEV_API_KEY` (plugin setting `api_key` on `jev`) | Jev / TypeSafe System One plugin (`crates/provider-jev`, D150): decision calls (`noul`/`choice`/`score`/`box`) on `https://api.typesafe.ai`; input $0.042/Mtok list ($0.021 intro through 2026-12-31), output free; 64k context/request | TypeSafe console — obtained (kept in the local dev vault as `JEV_API_KEY`, never in the repo); `GET /v1/models` returns `jev-latest`, `jev-preview`; versioned ids `jev-1.16.0`, `jev-1.14.0`, `jev-1.13.0` |
| `AIMLAPI_INFERENCE_API_KEY` (plugin setting `api_key` on `aimlapi`) | AI/ML API plugin (`crates/provider-aimlapi`, D121, D158): chat, embedding, decision, audio, realtime, tools/media; dynamic catalog (about 450 models + 980 Agent Tools; counts drift with upstream) | AI/ML API console <https://aimlapi.com/app/keys> — obtained (kept in the local dev vault as `AIMLAPI_INFERENCE_API_KEY`, never in the repo) |
| `OPENROUTER_API_KEY` (plugin setting `api_key` on `openrouter`) | OpenRouter plugin (`crates/provider-openrouter`, D125, D156): chat (streaming, tools, extensions, usage/cost) and embedding; dynamic ~530 chat + ~40 embedding models with pricing | OpenRouter dashboard <https://openrouter.ai/keys> — obtained (kept in the local dev vault as `OPENROUTER_API_KEY`, never in the repo) |
| `MONID_API_KEY` (plugin setting `api_key` on `monid`) | Monid plugin (`crates/provider-monid`, D127, D159): 8 static `monid_*` tools + the ~5,300-endpoint dynamic catalog; run cost as `measures.usd`, wallet spend capped by `max_cost_usd` | Monid console <https://monid.ai> — obtained (kept in the local dev vault as `MONID_API_KEY`, never in the repo) |

### Hirebase Free plan (single source of truth)

`hirebase_usage` (`GET /v2/billing/usage/summary`, free) returns the account's live
per-meter `used` / `included` / `remaining`; the published Free-plan included usage
(verified live 2026-12-24, lifetime) is:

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
(`crates/provider-hirebase/SKILL.md`), the `jobs` skill (`skills/jobs/SKILL.md`) and the
plugin tool descriptions use these numbers; `hirebase_usage` is the live truth for the
account.

## Application submission

The `jobs` combo plugin sends a resume with `jobs_send_resume` through the Atomic Mail
dependency (setting `api_key` on the `atomic-mail` plugin). Recipients (`to` and
`reply_to`) must be `local@domain.tld`; the dry-run preview is a normal (non-error) result
`{sent:false, needs_confirmation:true, preview, warnings, message}`, warns `no attachment`
when `preview.attachment` is null, and `confirm: true` is required after the user sees it
(the duplicate guard needs `resend: true` to repeat). The alternatives below are optional
backups:

| Key / capability | Why | Where to get it |
| --- | --- | --- |
| `RESEND_API_KEY` | Send the application email (resume + cover letter + answers) from the agent or a tool | Resend dashboard <https://resend.com/api-keys>; stored in the team Vault at `dev-secrets/data/notifications/resend` (not readable by the dev user policy) |
| SMTP / Gmail credentials (`SMTP_HOST`, `SMTP_USER`, `SMTP_PASS`, or Google OAuth) | Alternative email-send channel when Resend is unavailable | Gmail app password <https://myaccount.google.com/apppasswords>, or your SMTP provider |
| Job-board apply API key — Indeed Apply partner, LinkedIn Apply, or an ATS candidate API (Lever, SmartRecruiters, Workable, Breezy, Recruitee, Ashby) | Submit the application form directly to the posting's ATS (most postings are Greenhouse/Lever/Ashby/Workable) | Respective partner/developer portal (Indeed Apply partner program; LinkedIn Talent Solutions; each ATS's API docs) |
| none — browser automation | Open the job's `application_link` and fill the form with the agent's browser tool | — |
