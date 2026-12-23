---
name: jobs
description: Run a full job hunt through the jobs_* tools — interview the user into a profile, write a truthful resume, search Monid job listings, rank fit, check salary, tailor a cover letter, and assemble the application package.
---

# Jobs — the job-hunt workflow

Seven `jobs_*` MCP tools wrap a complete job hunt: Monid job data (`litescrape` listings,
Indeed salary stats) and one cheap OpenRouter LLM call per writing/ranking step. All state
lives in the conversation — pass the previous tool's output into the next call.

## Order of work

1. **Interview → profile.** Call `jobs_interview` with `{}` to start. It returns
   `next_questions` (2–4 at a time), a `profile_update`, and the merged `profile`.
   Ask the user those questions verbatim, then call `jobs_interview` again with
   `{"answers": "<their reply>", "profile": <the returned profile>}`. Repeat until
   `done: true` or the user asks to stop. Never invent an answer; ask again if unsure.
2. **Write `profile.md`.** Save the final `profile` to `profile.md` in the working
   directory (readable JSON or Markdown) so later steps and the user can inspect it.
3. **Resume.** Call `jobs_resume` with `{"profile": <profile>}`. Save `markdown` as
   `resume.md`. Relay `missing` to the user and fill gaps with `jobs_interview` rather
   than guessing. `[MISSING: ...]` markers in the resume are intentional.
4. **Search.** Call `jobs_search` with `{"title": ..., "keywords": ..., "location": ...,
   "remote": ..., "limit": 10}`. It calls Monid `litescrape /indeed/search` (default,
   fast, supports `limit` and `country`) or `litescrape /linkedin/jobs` (`source:
   "linkedin"`, 10 per page, supports a remote filter) at $0.00015/call. Show the user
   the shortlist; keep the `jobs` array intact.
5. **Match.** Call `jobs_match` with `{"resume": <resume.md>, "profile": <profile>,
   "jobs": <jobs>, "limit": 10}`. It scores every job 0–100 with a one-line reason and
   returns the sorted `matches`. Present the top matches with score + reason.
6. **Salary (optional).** Call `jobs_salary` with `{"title", "location"}`. It uses Monid
   `indeed /get_salary_info` ($0.02/call) when `monid_max_cost_usd >= 0.02`; otherwise
   (or with `"source": "estimate"`) it returns an LLM estimate marked `estimate: true`
   with a range. **Say the $0.02 price to the user before calling the Monid path.**
   Check `display_location` + `range`/`national`: Indeed resolves locations in its own
   markets (e.g. "Berlin" → Berlin, NH, US) and reports yearly estimates from postings.
7. **Tailor.** For the chosen job(s):
   - `jobs_resume` with `{"profile": <profile>, "job": <job>, "instructions": ...}` →
     a resume tailored to that job (still truthful).
   - `jobs_cover` with `{"resume": <resume.md>, "job": <job>, "profile": <profile>}` →
     a short cover letter plus `missing`.
8. **Submit.** Call `jobs_submit` with `{"job": <job>, "resume": <resume.md>,
   "cover_letter": <cover_letter>, "profile": <profile>}`. It returns the package
   `{to, subject, fields, resume, cover_letter, answers, submitted, next_step}`.
   **Show the whole package to the user and get explicit consent before submitting.**
   `jobs_submit` never sends anything on its own: Monid has no job-application submit
   endpoint, so `submitted` is `false`. Execute `next_step` yourself — open the URL and
   fill the form, or email the package — then report exactly what happened. Never claim
   `submitted: true` unless the user confirms it was actually sent.

## Cost rules

- Every tool reports its real cost in `usage.measures.usd` and in the result's `cost_usd`.
- `jobs_interview`, `jobs_resume`, `jobs_match` and `jobs_cover` cost one cheap LLM call
  each (default model `deepseek/deepseek-v4.1-flash-1214`, usually well under $0.001);
  `jobs_search` costs $0.00015 per call; the Monid `jobs_salary` path costs $0.02.
- **Say the price before any call over $0.01.** That means the Monid `jobs_salary`
  path — tell the user it is $0.02 and offer the free-ish `estimate` alternative.
- `monid_max_cost_usd` (default $0.05) is sent as Monid `maxCost` on `jobs_search` and
  `jobs_salary`. If Monid answers `MAX_COST_EXCEEDED` (400), the cap is below the
  endpoint price: tell the user and ask before raising it. `jobs_salary` with
  `source: "auto"` falls back to an LLM estimate when the cap is below $0.02.
- Prefer `jobs_match` on 10–20 jobs per call (`jobs_match` caps at 30) and `limit: 10`
  on `jobs_search` unless the user asks for more.

## Truthfulness rules

- The resume and cover letter may use **only** facts in the profile/resume. Never invent
  employers, titles, dates, degrees, skills, metrics or achievements.
- Missing details are flagged (`missing` array, `[MISSING: ...]` markers) — ask the user
  and re-run `jobs_interview`, do not fill them in yourself.
- In `jobs_match`, be strict: missing required experience lowers the score; 90+ is only
  for a strong, well-supported match.
- An LLM salary answer has `estimate: true`; say "estimate", never "market data".

## Errors

Monid errors arrive as `provider-error {status, code, message}` from the envelope
`{code, message, errorCode}` (e.g. `400 MAX_COST_EXCEEDED`, `402 blocked`,
`429 RATE_LIMITED`, `404 NOT_FOUND`). OpenRouter errors map `{error:{code,message}}` to
the same shape (`429`, `401`, ...). A timeout is `{504, "timeout"}`. Read the message,
do not retry blindly, and never print API keys.
