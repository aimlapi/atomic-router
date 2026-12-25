---
name: atomic-router-security
description: atomic-router caveats and risks — client key rule (any key unless data_tokens), any-key MCP equals admin, loopback defaults, secrets and 0600 state, service logs, plugin sandbox and dependencies, what data leaves the machine per plugin, confirmation-before-send, budgets, unsigned plugins.
---

# atomic-router security, caveats and risks

- **Client key rule: any key, no key.** The data plane (`:8787`) and MCP plane
  (`:8788/mcp`) accept any key or none (D15) — clients paste the non-secret sample
  `atomic-router-local`. Setting `[auth] data_tokens` (each ≥ 8 chars) switches the data
  plane to required mode: every data-plane request must carry `Authorization: Bearer
  <token>` or `x-api-key: <token>` matching one configured entry; MCP stays any-key. Only
  the admin REST plane (`:8789/api/v1/admin`) requires the bearer token from
  `<managed_dir>/admin.token` (mode 0600, rotate live with
  `atomic-router rotate-admin-token`). The Connect page, `atomic-router connect` and
  `admin_connect_info` (`GET /connect`) report the mode, the sample key and the token
  path — never the admin token or `data_tokens` values (only a count).
- **Anything reaching `/mcp` is admin.** All 20 `admin_*` tools (including
  `admin_connect_info`) are callable over MCP, so a local process or web page that can
  POST to `/mcp` can read settings (secrets masked; plaintext `reveal=true` only with the
  admin bearer on the request or `[mcp] reveal_secrets = true`) and change configuration
  (install/remove plugins, prices, aliases). Bind loopback (default; non-loopback logs a
  WARN), use `[mcp] allowed_hosts` and `[auth] data_tokens` + `[limits] rate_limit_rpm` +
  `[cors] allowed_origins` when exposing the router. `atomic-router connect` and the
  Connect page fall back to configured URLs when the router is down; that is display
  only, no auth bypass.
- **Secrets and state.** Secrets live in `~/.atomic-router/router.sqlite3` (plus `-wal`/
  `-shm`, mode 0600) — no encryption at rest; `admin.token` and the first-boot
  `config.toml` are 0600 too. Keys never appear in records, error messages or logs;
  `/metrics` carries aggregate counters only. The login service
  (`atomic-router service install`, started by `install.sh` unless
  `ATOMIC_ROUTER_NO_SERVICE=1`) runs as your user and writes stdout/stderr to
  `~/.atomic-router/logs/` — admin op audit lines land there (no secret values); rotate
  the admin token or stop the service with `atomic-router service uninstall`.
- **Plugins are unsigned.** The trust anchor is the GitHub tag you install; sha256 is
  recorded and shown by `admin_plugins_get`. A plugin runs sandboxed: default-deny WASI
  with one preopen `/data` (its own directory), no env/stdio/sockets, outbound HTTP/WS only
  to the descriptor's `hosts`, CPU budget 5 s and 256 MiB per instance, deadlines on every
  call. A combo plugin can call only its declared dependencies through `call-plugin`
  (host validates the entry/model, dependency's own sandbox and settings, depth ≤ 8) and
  inherits their trust (D148).
- **What leaves the machine** (the operator sets each key; skills state the flow):
  - `hirebase`: job queries/filters and, with consent, resume text or file
    (`hirebase_embed_resume`, $0.002; `jobs_create_resume`/`jobs_profile` `ingest` require
    `consent_upload: true`) to `api.hirebase.org`.
  - `atomic-mail`: email content and attachments (≤ 1 MB, ≤ 50 recipients) to
    `mcp.atomicmail.ai`. **Sending is an external side effect:** never call `send_email`,
    `reply_to_message` or `send_invite` without showing the user the exact recipient,
    subject, body and attachment and getting explicit confirmation. The `jobs` combo
    enforces this with `confirm: true` (exact preview, 24 h duplicate check, `resend`
    required to repeat). Free inbox: 100 messages/day, 100 MB storage.
  - `jev`: `state` (e.g. resume + job text) and optional images to `api.typesafe.ai`;
    $0.042/Mtok input (intro $0.021 through 2026-12-31), output free.
  - `fal` / `aimlapi` / `openrouter` / `monid`: prompts, inputs and images to their APIs;
    fal dynamic endpoints forward arguments to `queue.fal.run`; monid runs bill the
    per-endpoint price up to `max_cost_usd`.
  - Dynamic catalogs fetch model/tool lists from the provider (fal and openrouter listing
    endpoints are unauthenticated).
- **Costs and budgets.** Every model/tool invocation is recorded (requests +
  request_attempts; nested dependency calls are attempt rows on the same request). Set
  `[limits] budget_usd` + `budget_period` (`day`/`month`/`total`, 0 = unlimited) to cap
  spend (429 `budget_exceeded` before upstream); `admin_records_list` shows spend counts
  and remaining budget. Unknown price (`rules: []`) costs 0 unless the plugin reports
  `measures.usd`.
- **Prompt size.** Dynamic catalogs can hold thousands of entries. `[tools] merge` defaults
  to `matching` with `merge_max = 64`; `all` without `merge_max` can flood chat prompts.
- **Local scale.** One developer's machine, one SQLite file, instance pool 64
  (16 GiB memory ceiling), `max_realtime_sessions` 16, 30-day record retention.
- Full threat model: `spec/security.md` in the repository; keys: `docs/keys-needed.md`.
