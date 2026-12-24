# Keys needed

API keys and credentials the person must obtain for atomic-router plugins and workflows.
Values never live in the repo — set them as plugin settings (`admin_settings_set` or the
install `settings` map) or in the process environment when calling an upstream directly.

## Obtained

| Key | Why | Where to get it |
| --- | --- | --- |
| `HIREBASE_API_KEY` | Hirebase plugin (`crates/provider-hirebase`, D130): job search, neural search, salary benchmark, insights, companies, resume embed, usage summary | <https://app.hirebase.org/user/settings?section=api> — obtained (kept in the local dev vault, not in the repo); Free plan allowance in use |
| `FAL_KEY` (plugin setting `api_key`) | fal plugin (`crates/provider-fal`, D126): 8 media entries — `image_generate` $0.003, `image_edit` $0.06, `video_generate` $0.225, `video_get` free, `audio_tts` $0.004, `audio_stt` $0.004167, `upscale` $0.000575, `background_remove` $0.000575 per call (static estimates; see README "Media and creative") | <https://fal.ai/dashboard/keys> — obtained (kept privately, not in the repo); the plugin sends `Authorization: Key <api_key>` to `queue.fal.run` |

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

Free accounts can call `hirebase_estimate` 20 times per 24h (then `429`
`X-Billing-Code: free_estimate_limit`); paid plans have no daily estimate limit.
`hirebase_estimate`, `hirebase_usage`, `hirebase_task_status`, `hirebase_job_categories`
and `hirebase_industries` spend no allowance. The `jobs` skill
(`crates/provider-hirebase/SKILL.md`) and the plugin tool descriptions use these numbers;
`hirebase_usage` is the live truth for the account.

## Needed for real application submission

The `jobs` skill assembles and shows the application package; there is no in-router
submission channel yet. To actually send an application, obtain one of:

| Key / capability | Why | Where to get it |
| --- | --- | --- |
| `RESEND_API_KEY` | Send the application email (resume + cover letter + answers) from the agent or a tool | Resend dashboard <https://resend.com/api-keys>; stored in the team Vault at `dev-secrets/data/notifications/resend` (not readable by the dev user policy) |
| SMTP / Gmail credentials (`SMTP_HOST`, `SMTP_USER`, `SMTP_PASS`, or Google OAuth) | Alternative email-send channel when Resend is unavailable | Gmail app password <https://myaccount.google.com/apppasswords>, or your SMTP provider |
| Job-board apply API key — Indeed Apply partner, LinkedIn Apply, or an ATS candidate API (Lever, SmartRecruiters, Workable, Breezy, Recruitee, Ashby) | Submit the application form directly to the posting's ATS (most postings are Greenhouse/Lever/Ashby/Workable) | Respective partner/developer portal (Indeed Apply partner program; LinkedIn Talent Solutions; each ATS's API docs) |
| none — browser automation | Open the job's `application_link` and fill the form with the agent's browser tool | — |
