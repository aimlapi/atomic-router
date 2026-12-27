---
name: atomic-router-security
description: atomic-router caveats and risks — client key rule (any key unless data_tokens / [mcp] require_token), MCP equals admin, LAN bind warning, 0700/0600 state and backups, service logs, plugin sandbox and hosts allowlist, what leaves the machine per plugin, confirmation-before-send, budgets and retention, unsigned plugins.
---

# atomic-router security, caveats and risks

- **Client key rule: any key, no key, or a data token.** The data plane (`:8787`) and MCP
  plane (`:8788/mcp`) accept any key or none (D15) — clients paste the non-secret sample
  `atomic-router-local`. Setting `[auth] data_tokens` (each ≥ 8 ASCII graphic chars)
  switches the data plane to required mode: every data-plane request must carry
  `Authorization: Bearer <token>` or `x-api-key: <token>` matching one configured entry.
  `[mcp] require_token = true` (it requires non-empty `[auth] data_tokens`, else boot
  config error `mcp.require_token`) also requires one of those tokens on **every** `/mcp`
  request, `initialize` included (401 `unauthorized` otherwise); a matching token still
  grants all 39 `admin_*` tools and the same token list is the data-plane scope. Only the
  admin REST plane (`:8789/api/v1/admin`) requires the bearer token from
  `<managed_dir>/admin.token` (0600, rotate live with `atomic-router rotate-admin-token`;
  re-read per request, missing/unreadable/malformed fails closed with 401 + WARN, D222).
  The Connect page, `atomic-router connect` and `admin_connect_info`
  (`GET /api/v1/admin/connect`) report the mode, `client_key.sample`
  (`atomic-router-local` or the data-plane `<your data_token>` placeholder),
  `required_keys_count`, `mcp_requires_token` and the token path — never the admin token
  or `data_tokens` values. Data-plane and MCP key states are reported separately: if
  `require_token` is off, `/mcp` is any-key even when `data_tokens` is set (D231).
- **Anything reaching `/mcp` is admin.** All 39 `admin_*` tools (including
  `admin_connect_info`) are callable over MCP; a local process or web page that can POST
  to `/mcp` can read settings (secrets masked; plaintext `reveal=true` only with the admin
  bearer on the request or `[mcp] reveal_secrets = true`) and change configuration
  (install/remove plugins, prices, aliases). Bind loopback (default; non-loopback logs a
  WARN) or set `[mcp] require_token = true` with `[auth] data_tokens`; also use `[mcp]
  allowed_hosts` and `[system_prompt] mcp_url` (the URL agents use on a wildcard bind; the
  derived URL maps `0.0.0.0`/`::` to loopback). `[limits] rate_limit_rpm` and `[cors]
  allowed_origins` apply to both the data plane and `/mcp` (D226). **A LAN MCP bind (`0.0.0.0:8788`)
  without `require_token` exposes all 39 admin tools to the network.** `connect` and the Connect
  page fall back to configured URLs when the router is down; that is display only.
- **Private state and backups.** Secrets live in `~/.atomic-router/router.sqlite3` (+
  `-wal`/`-shm`) — no encryption at rest. The router sets `umask(0o077)`; dirs
  `managed_dir`, `plugins/`, each `plugins/<slug>/` + `data/`, `models/`, `logs/` are
  0700; files `config.toml` (can hold `[auth] data_tokens`), `admin.token`, `run.json`
  (no secrets), `router.sqlite3` + sidecars, `module.wasm`, plugin `/data` files (jobs
  profile/resume/applications) and service logs are 0600, tightened at boot (D199). The
  backup set is `router.sqlite3` (SQLite `.backup`), `admin.token`, `config.toml` and
  `plugins/` incl. `data/` — keep it 0600 in a 0700 dir, restore while stopped; a
  database-only restore self-heals missing plugin modules from their recorded source id
  (GitHub ids need network; failed heal → plugin `status = "error"`). The login service
  (`atomic-router service install`, started by `install.sh` unless
  `ATOMIC_ROUTER_NO_SERVICE=1`) runs as your user with install-time `HOME`, `Umask 0077`,
  and writes stdout/stderr to `~/.atomic-router/logs/` (0700 dir, 0600 files; admin op
  audit lines, no secret values). `curl … | sh` runs a remote script: pin
  `ATOMIC_ROUTER_VERSION` or read `install.sh` first (it verifies `SHA256SUMS`).
- **Plugins are unsigned; registry installs verify sha256 (D261, D263).** The trust anchor
  is the GitHub tag (direct install) or the registry's GitHub owner; registry entries pin
  the asset's `sha256` (and optional `size_bytes`), verified before install; the index
  is not minisign-signed in v1 (Q89), is fetched only from the `github.com` /
  `raw.githubusercontent.com` origins (≤ 1 MiB, schema 1, ≤ 256 entries), and
  `ATOMIC_ROUTER_GITHUB_TOKEN` is sent to those origins only (private registries). Direct
  installs record the sha256, shown by `admin_plugins_get`. Plugin updates (ops 26–29,
  `[update] plugin_check_interval_s` 6 h, `enabled = false` disables) are manual-apply,
  contract-gated (`0.4.0` exact + `min_router_version`), verify the same sha256 and keep
  the previous plugin on a mismatch. A plugin runs sandboxed: default-deny WASI
  with one preopen `/data` (its own directory), no env/stdio/sockets, outbound HTTP/WS only
  to the descriptor's `hosts` (a bare `host[:port]` matches any scheme and any port unless
  one is given; `http://`/`https://`/`ws://`/`wss://host[:port]` requires that scheme,
  D225; redirects re-checked, responses capped at 64 MiB while streaming; any path),
  cumulative CPU budget 120 s per invocation, 512 MiB linear memory with table/instance
  limits, 64-chunk stream channels, 64 MiB nested-stream cap, 8 KiB guest log cap,
  deadlines on every call (D223, D224). A combo plugin can call only its declared
  dependencies through `call-plugin` (host validates the entry/model, dependency's own
  sandbox and settings, depth ≤ 8) and inherits their trust (D148); key-form cross-repo
  dependencies resolve to the repository's latest release via `/releases/latest`.
- **What leaves the machine** (the operator sets each key; skills state the flow):
  - `hirebase`: job queries/filters and, with consent, resume text or file
    (`hirebase_embed_resume`, $0.002; `jobs_create_resume`/`jobs_profile` `ingest` require
    `consent_upload: true`) to `api.hirebase.org`. On a Free plan (0 resume embeds) a text
    resume parses locally (`parsed_locally: true`), a file returns `embed_failed` with the
    top-up portal.
  - `atomic-mail-agentic` (the only Atomic Mail plugin): email content and attachments (≤ 1 MB, ≤ 50
    recipients) to `mcp.atomicmail.ai` (agentic uses OAuth: the host injects the access
    token as `get_setting("oauth")`, sends it as `Authorization: Bearer` to that host
    only; tokens live in `router.sqlite3` 0600, never in settings/responses/records/logs;
    missing or `needs_reauth` → reconnect). **Sending is an external side effect:** never call `send_email`,
    `reply_to_message` or `send_invite` without showing the user the exact recipient,
    subject, body and attachment and getting explicit confirmation. The `jobs` combo
    enforces this with `confirm: true` plus the preview's `preview_hash` (content-bound,
    30-minute TTL; a bare confirm or changed content is `invalid_request`, D229) after a
    non-error preview (exact recipient/subject/body/attachment, `no attachment` warning,
    24 h duplicate check, `resend` to repeat).
    Free inbox: 100 messages/day, 100 MB storage.
  - `jev`: `state` (e.g. resume + job text) and optional images to `api.typesafe.ai`;
    $0.042/Mtok input (intro $0.021 through 2026-12-31), output free.
  - `fal` / `aimlapi` / `openrouter` / `monid`: prompts, inputs and images to their APIs;
    fal dynamic endpoints forward arguments to `queue.fal.run`; monid runs bill the
    per-endpoint price up to `max_cost_usd`.
  - Dynamic catalogs fetch model/tool lists from the provider (fal and openrouter listing
    endpoints are unauthenticated).
- **Costs, budgets and retention.** Every model/tool invocation is recorded (requests +
  request_attempts; nested dependency calls are attempt rows on the same request). Set
  `[limits] budget_usd` + `budget_period` (`day`/`month`/`total`, 0 = unlimited) to cap
  spend (429 `budget_exceeded` before upstream, after model validation; MCP catalog
  `tools/call` entries also enforce the cap as a `budget_exceeded` tool error, D215);
  `admin_records_list` shows spend counts and remaining budget. `budget_period = "total"` sums retained records
  only, so `[telemetry] retention_days` (default 30) bounds the total window. Unknown
  price (`rules: []`) costs 0 unless the plugin reports `measures.usd`. Rate limiting
  returns 429 `rate_limited` with `Retry-After`; an upstream error carries
  `X-Atomic-Router-Provider: <plugin_id>` and `details.provider` (D203); stored
  `error_message` text is sanitized (control characters/newlines → spaces, whitespace
  collapsed, capped at 200 chars, D227) but may still carry provider-echoed content.
- **Prompt size.** Dynamic catalogs can hold thousands of entries. `[tools] merge` defaults
  to `matching` (whole request words ≥ 3 chars, stopwords dropped) with `merge_max = 32`;
  `X-Atomic-Router-Merged-Tools` reports the count added; `all` without `merge_max` can
  flood chat prompts.
- **Local scale.** One developer's machine, one SQLite file, instance pool 64
  (16 GiB memory ceiling), `max_realtime_sessions` 16, 30-day record retention; bounded
  wasm/component LRU caches (`[limits]`), Wasmtime precompiled cache under
  `<managed_dir>/cache/wasmtime` (inside the 0700 tree, built from verified module
  sha256; backups may omit), lazy boot from descriptor snapshots (D267–D269).
- Full threat model: `spec/security.md` in the repository; keys: `docs/keys-needed.md`.

- **OAuth (D271, D272).** PKCE S256 only, single-use `state`, `iss` validation (RFC
  9207), loopback callback `GET /oauth/callback` on the admin listener (no bearer,
  state-bound, HTML only, never token material), `https` endpoints (loopback `http`
  allowed for tests), no redirects, 15 s timeout, 256 KiB body cap, single-flight refresh
  with rotation persisted, best-effort revocation on disconnect. MCP
  `admin_plugin_oauth_start` with `open_browser` may open a browser on the operator's
  machine; step-up `insufficient_scope` passes through as a provider error and Reconnect stays available (Q90).
- **Self-update trust (D247).** The binary updater verifies an Ed25519 minisign
  signature over `SHA256SUMS` with the built-in public key and the trusted comment
  `atomic-router <tag>`, then the asset SHA-256, the GitHub asset digest when present and
  the staged `--version`; fail-closed on any mismatch, the old binary keeps serving.
  `ATOMIC_ROUTER_GITHUB_TOKEN` goes only to GitHub origins and is never logged or
  returned; update state lives in `updates/` (0700/0600, binaries 0755). Do not apply an
  update from an agent without the user's consent; the Admin UI banner is the primary path.
- **Telemetry (planned, D250/D255).** **v0.5.0 sends nothing** — design-only. The plan:
  one opt-out anonymous `atomic_router.daily` snapshot per install per 24 h (version,
  OS/arch, counters; no prompts, keys, model names or file paths; random install id),
  <= 2 KiB to a first-party collector (`https://api.aimlapi.com/v1/oss/telemetry`) with
  a public write-only token; neutral payload switchable to SigNoz/PostHog by config.
  Once shipped, opt out with `atomic-router telemetry off` (planned CLI — no `telemetry`
  subcommand exists in v0.5.0), `[telemetry] enabled = false`, `DO_NOT_TRACK=1` or
  `ATOMIC_ROUTER_NO_TELEMETRY=1`. `docs/privacy.md` is the plan; the GitHub-native
  baseline is also planned, not yet shipped (no client code, no PII).
